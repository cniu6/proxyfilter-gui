//! Privacy-preserving diagnostics, independent of application traffic records.
//! Only the runtime owning the data-directory lock may open the journal.

mod clock;
mod hook;
mod platform;
mod storage;

use crate::problem::Problem;
use clock::Stamp;
use parking_lot::Mutex;
use proxyfilter_core::{MemLogCategory, MemLogLevel, MemoryLogRing};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use storage::{Archive, Kind};

const DEFAULT_DAYS: u16 = 14;
const QUEUE: usize = 64;
const PER_SECOND: usize = 16;

/// One best-effort writer per live data directory. UI submissions are bounded
/// and nonblocking. Explicit maintenance and close run on the caller's worker.
pub(crate) struct Journal {
    inner: Arc<Shared>,
    worker: Mutex<Option<Worker>>,
    /// The live log in Settings, which also shows what is reported here.
    memory: Option<Arc<MemoryLogRing>>,
}

struct Shared {
    root: PathBuf,
    days: AtomicU16,
    available: AtomicBool,
    closed: AtomicBool,
    panic_write: Mutex<()>,
}

enum Event {
    Error(&'static str),
    Maintain(Option<u16>, SyncSender<io::Result<()>>),
}

struct Worker {
    send: SyncSender<Event>,
    thread: JoinHandle<()>,
    since: Instant,
    count: usize,
}

fn valid(code: &str) -> bool {
    code.len() == 6 && code.starts_with("PF") && code.as_bytes()[2..].iter().all(u8::is_ascii_digit)
}

impl Shared {
    fn append(&self, kind: Kind, code: &str) -> io::Result<()> {
        let stamp = Stamp::now();
        Archive::scan(&self.root, kind, stamp)?.append(
            stamp,
            self.days.load(Ordering::Relaxed),
            code,
        )
    }

    fn regular_event(&self, code: &'static str) -> io::Result<()> {
        self.append(Kind::Errors, code)?;
        // Expire crash files on ordinary activity, even if there are no new
        // crashes or restarts. Never compete with an in-progress fatal write.
        if let Some(_guard) = self.panic_write.try_lock() {
            let stamp = Stamp::now();
            let cutoff = stamp.cutoff(self.days.load(Ordering::Relaxed));
            Archive::scan(&self.root, Kind::Panic, stamp)?.prune(cutoff, 0)?;
        }
        Ok(())
    }

    fn maintain(&self, days: Option<u16>) -> io::Result<()> {
        let stamp = Stamp::now();
        // None = explicit clear, including records from a clock set in the future.
        let cutoff = match days {
            Some(days) => {
                self.days.store(days, Ordering::Relaxed);
                stamp.cutoff(days)
            }
            None => u32::MAX,
        };
        let _panic_guard = self.panic_write.lock();
        for kind in [Kind::Errors, Kind::Panic] {
            Archive::scan(&self.root, kind, stamp)?.prune(cutoff, 0)?;
        }
        Ok(())
    }

    fn run(&self, receive: mpsc::Receiver<Event>) {
        while let Ok(event) = receive.recv() {
            match event {
                Event::Error(code) => {
                    let result = self.regular_event(code);
                    self.available.store(result.is_ok(), Ordering::Relaxed);
                }
                Event::Maintain(days, done) => {
                    let result = self.maintain(days);
                    self.available.store(result.is_ok(), Ordering::Relaxed);
                    let _ = done.send(result);
                }
            }
        }
    }
}

impl Journal {
    /// Initialize retention in the already locked directory. A missing or unsafe
    /// journal never prevents startup; subsequent requests retry filesystem I/O.
    pub(crate) fn open(data_dir: &Path, retention_days: u16) -> Self {
        let days = if (1..=90).contains(&retention_days) {
            retention_days
        } else {
            DEFAULT_DAYS
        };
        let inner = Arc::new(Shared {
            root: data_dir.join("logs"),
            days: AtomicU16::new(days),
            available: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            panic_write: Mutex::new(()),
        });
        let ready = inner.maintain(Some(days)).is_ok();
        let (send, receive) = mpsc::sync_channel(QUEUE);
        let target = Arc::clone(&inner);
        let worker = thread::Builder::new()
            .name("proxyfilter-journal".into())
            .spawn(move || target.run(receive))
            .ok()
            .map(|thread| Worker {
                send,
                thread,
                since: Instant::now(),
                count: 0,
            });
        inner
            .available
            .store(ready && worker.is_some(), Ordering::Relaxed);
        Self {
            inner,
            worker: Mutex::new(worker),
            memory: None,
        }
    }

    /// Show reported problems in the live memory log too.
    pub(crate) fn mirror_into(mut self, memory: Arc<MemoryLogRing>) -> Self {
        self.memory = Some(memory);
        self
    }

    /// A failure: its code goes to disk, its code and fixed sentence to memory.
    pub(crate) fn report(&self, problem: Problem) {
        self.publish(MemLogLevel::Error, problem, problem.text());
    }

    /// [`Self::report`] with a fuller sentence, such as when to retry.
    #[cfg(feature = "desktop")]
    pub(crate) fn report_as(&self, problem: Problem, message: &str) {
        self.publish(MemLogLevel::Error, problem, message);
    }

    /// Like [`Self::report`], for something that was already put right.
    pub(crate) fn notice(&self, problem: Problem) {
        self.publish(MemLogLevel::Warn, problem, problem.text());
    }

    fn publish(&self, level: MemLogLevel, problem: Problem, message: &str) {
        self.record(problem.code());
        if let Some(memory) = &self.memory {
            memory.push_once(level, MemLogCategory::Error, problem.code(), message);
        }
    }

    /// Most recent storage result; no disk access from render callbacks.
    pub(crate) fn available(&self) -> bool {
        self.inner.available.load(Ordering::Relaxed)
    }

    /// Enqueue a numeric event ID only. Never accept error messages, arbitrary
    /// context or a panic code supplied by an ordinary caller.
    pub(crate) fn record(&self, code: &'static str) {
        if !valid(code) || code == "PF9000" {
            return;
        }
        let Some(mut guard) = self.worker.try_lock() else {
            return;
        };
        let Some(worker) = guard.as_mut() else { return };
        if worker.since.elapsed() >= Duration::from_secs(1) {
            worker.since = Instant::now();
            worker.count = 0;
        }
        if worker.count < PER_SECOND && worker.send.try_send(Event::Error(code)).is_ok() {
            worker.count += 1;
        }
    }

    fn maintenance(&self, days: Option<u16>) -> io::Result<()> {
        // Serialize with close, and let the writer finish all previously admitted
        // events first so clear cannot be undone by an earlier queued event.
        let guard = self.worker.lock();
        let worker = guard.as_ref().ok_or(ErrorKind::BrokenPipe)?;
        let (done, result) = mpsc::sync_channel(1);
        worker
            .send
            .send(Event::Maintain(days, done))
            .map_err(|_| ErrorKind::BrokenPipe)?;
        result.recv().map_err(|_| ErrorKind::BrokenPipe)?
    }

    /// Apply an already-saved preference and attempt cleanup immediately.
    pub(crate) fn set_retention(&self, days: u16) -> io::Result<()> {
        if !(1..=90).contains(&days) {
            return Err(ErrorKind::InvalidInput.into());
        }
        self.maintenance(Some(days))
    }

    /// Delete only recognized journal files. No recursion or wildcard removal.
    pub(crate) fn clear(&self) -> io::Result<()> {
        self.maintenance(None)
    }

    /// Drain accepted records and stop both writers before the runtime releases
    /// its directory lock. Safe if the UI still holds an Arc after shutdown.
    pub(crate) fn close(&self) {
        let mut guard = self.worker.lock();
        if let Some(worker) = guard.take() {
            drop(worker.send);
            let _ = worker.thread.join();
        }
        let _panic_guard = self.inner.panic_write.lock();
        self.inner.closed.store(true, Ordering::Release);
        self.inner.available.store(false, Ordering::Relaxed);
    }
}

impl Drop for Journal {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests;
