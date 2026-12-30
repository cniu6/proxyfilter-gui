//! The capture handle over the WinpkFilter driver: every TCP/IP adapter is put
//! in tunnel mode for frames this machine sends, and only those. Inbound
//! traffic never passes through us.

use super::frame::{self, Link};
use super::DRIVER_NAME;
use crate::windivert_engine::io::{PacketAddr, PacketIo, PacketStop};
use anyhow::{anyhow, ensure, Context, Result};
use ndisapi::{
    DirectionFlags, EthRequest, EthRequestMut, FilterFlags, IntermediateBuffer, Ndisapi,
};
use parking_lot::Mutex;
use proxyfilter_core::EngineMode;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use windows_54::Win32::Foundation::{CloseHandle, HANDLE};
use windows_54::Win32::System::Threading::{
    CreateEventW, ResetEvent, SetEvent, WaitForMultipleObjects,
};

/// How often new adapters (Wi-Fi joined, VPN up) are picked up.
const RESCAN: Duration = Duration::from_secs(3);
const WAIT_MS: u32 = 500;
/// `WaitForMultipleObjects` takes 64 handles; one is ours to stop with.
const MAX_ADAPTERS: usize = 63;

pub(crate) fn installed() -> bool {
    Ndisapi::new(DRIVER_NAME).is_ok_and(|driver| driver.get_version().is_ok())
}

impl PacketAddr for Link {
    fn set_outbound(&mut self, outbound: bool) {
        self.outbound = outbound;
    }

    // Frames handed to the IP stack do not come back through send capture.
    fn set_impostor(&mut self, _impostor: bool) {}

    fn mark_checksums_valid(&mut self) {}
}

/// An adapter in tunnel mode and the event the driver signals for it.
struct Adapter {
    handle: HANDLE,
    event: HANDLE,
}

pub(crate) struct NdisHandle {
    /// Read by the packet thread alone.
    reader: Mutex<Reader>,
    /// The device is opened for overlapped use, so senders take turns on their
    /// own handle and never share one with the reader. Holds a reusable buffer
    /// so outgoing frames avoid per-packet heap allocation.
    sender: Mutex<(Ndisapi, Box<IntermediateBuffer>)>,
    stop: HANDLE,
    stopped: AtomicBool,
    next: AtomicUsize,
}

struct Reader {
    driver: Ndisapi,
    adapters: Vec<Adapter>,
    events: Vec<HANDLE>,
    buffer: Box<IntermediateBuffer>,
    scanned: Instant,
}

// SAFETY: the raw handles are used only through calls that are safe from any
// thread, and each `Ndisapi` sits behind its own lock.
unsafe impl Send for NdisHandle {}
unsafe impl Sync for NdisHandle {}

fn event() -> Result<HANDLE> {
    // SAFETY: an unnamed manual-reset event, closed by its owner.
    Ok(unsafe { CreateEventW(None, true, false, None) }?)
}

impl Reader {
    /// Sync tracked adapters with currently bound TCP/IP adapters: drop dead
    /// handles (e.g. a stopped TUN adapter) and put newly arrived ones into
    /// tunnel mode.
    fn rescan(&mut self) -> Result<()> {
        self.scanned = Instant::now();
        let found = self
            .driver
            .get_tcpip_bound_adapters_info()
            .map_err(|e| anyhow!("无法列出网卡：{e}"))?;
        let live: Vec<isize> = found.iter().map(|info| info.get_handle().0).collect();
        self.adapters.retain(|adapter| {
            if live.contains(&adapter.handle.0) {
                true
            } else {
                // SAFETY: removed from tracking and no longer waited on.
                let _ = unsafe { CloseHandle(adapter.event) };
                false
            }
        });
        for info in found {
            let handle = info.get_handle();
            if self.adapters.iter().any(|a| a.handle.0 == handle.0)
                || self.adapters.len() >= MAX_ADAPTERS
            {
                continue;
            }
            let event = event()?;
            let ready = self.driver.set_packet_event(handle, event).and_then(|()| {
                self.driver
                    .set_adapter_mode(handle, FilterFlags::MSTCP_FLAG_SENT_TUNNEL)
            });
            if let Err(err) = ready {
                // SAFETY: created above and not kept.
                let _ = unsafe { CloseHandle(event) };
                tracing::warn!(%err, "WinpkFilter refused an adapter");
                continue;
            }
            self.adapters.push(Adapter { handle, event });
        }
        ensure!(!self.adapters.is_empty(), "WinpkFilter 没有可接管的网卡");
        Ok(())
    }

    fn take(&mut self, index: usize) -> bool {
        let Some(adapter) = self.adapters.get(index) else {
            return false;
        };
        let mut request = EthRequestMut::new(adapter.handle);
        request.set_packet(&mut self.buffer);
        self.driver.read_packet(&mut request).is_ok()
    }
}

impl NdisHandle {
    pub(crate) fn open() -> Result<Self> {
        let open = || {
            Ndisapi::new(DRIVER_NAME)
                .map_err(|e| anyhow!("无法打开 WinpkFilter 驱动（是否已安装？）：{e}"))
        };
        let mut reader = Reader {
            driver: open()?,
            adapters: Vec::new(),
            events: Vec::with_capacity(MAX_ADAPTERS + 1),
            buffer: Box::default(),
            scanned: Instant::now(),
        };
        let sender = open()?;
        let stop = event()?;
        reader.rescan().context("无法接管网卡")?;
        Ok(Self {
            reader: Mutex::new(reader),
            sender: Mutex::new((sender, Box::default())),
            stop,
            stopped: AtomicBool::new(false),
            next: AtomicUsize::new(0),
        })
    }

    fn deliver(&self, link: &Link, packet: &[u8]) -> Result<()> {
        ensure!(link.adapter != 0, "数据包没有来源网卡");
        // A link names its adapter by the driver's handle value.
        let adapter = HANDLE(link.adapter as isize);
        let mut sender = self.sender.lock();
        let (driver, buffer) = &mut *sender;
        let length =
            frame::join(link, packet, &mut buffer.buffer.0).context("数据包超过以太网帧")?;
        buffer.set_length(length as u32);
        buffer.device_flags = if link.outbound {
            DirectionFlags::PACKET_FLAG_ON_SEND
        } else {
            DirectionFlags::PACKET_FLAG_ON_RECEIVE
        };
        let mut request = EthRequest::new(adapter);
        request.set_packet(buffer);
        if link.outbound {
            driver.send_packet_to_adapter(&request)
        } else {
            driver.send_packet_to_mstcp(&request)
        }
        .map_err(|e| anyhow!("WinpkFilter 发送失败：{e}"))
    }
}

impl PacketStop for NdisHandle {
    fn shutdown(&self) {
        self.stopped.store(true, Ordering::Release);
        // SAFETY: the event lives as long as `self`.
        let _ = unsafe { SetEvent(self.stop) };
    }
}

impl PacketIo for NdisHandle {
    type Addr = Link;
    const MODE: EngineMode = EngineMode::NdisFilter;
    const NAME: &'static str = "ndis";
    const REFLECTS: bool = true;

    fn recv(&self, out: &mut [u8], link: &mut Link) -> Result<usize> {
        let mut reader = self.reader.lock();
        loop {
            ensure!(!self.stopped.load(Ordering::Acquire), "capture stopped");
            if reader.scanned.elapsed() >= RESCAN {
                if let Err(err) = reader.rescan() {
                    tracing::warn!(%err, "Cannot rescan adapters");
                }
            }
            // Reset before reading: a frame that lands in between signals again.
            let stop = self.stop;
            {
                let Reader {
                    adapters, events, ..
                } = &mut *reader;
                events.clear();
                events.push(stop);
                for adapter in adapters.iter() {
                    // SAFETY: the events live as long as the reader.
                    let _ = unsafe { ResetEvent(adapter.event) };
                    events.push(adapter.event);
                }
            }
            let count = reader.adapters.len();
            let first = self.next.fetch_add(1, Ordering::Relaxed);
            for step in 0..count {
                let index = (first + step) % count;
                while reader.take(index) {
                    let adapter = reader.adapters[index].handle;
                    let data = reader.buffer.get_data();
                    if let Some((header, packet)) = frame::split(data) {
                        if let Some(out) = out.get_mut(..packet.len()) {
                            out.copy_from_slice(packet);
                            *link = Link {
                                adapter: adapter.0 as usize,
                                header,
                                outbound: true,
                            };
                            return Ok(packet.len());
                        }
                    }
                    // Not IP (ARP and the like): send it on as it came.
                    let mut request = EthRequest::new(adapter);
                    request.set_packet(&reader.buffer);
                    let _ = self.sender.lock().0.send_packet_to_adapter(&request);
                }
            }
            // SAFETY: the handles are live for the whole wait.
            unsafe { WaitForMultipleObjects(&reader.events, false, WAIT_MS) };
        }
    }

    fn send(&self, packet: &mut [u8], link: &mut Link, recalc: bool) -> Result<()> {
        // Outgoing frames were taken before the adapter's checksum offload.
        if recalc || link.outbound {
            frame::complete_checksums(packet);
        }
        self.deliver(link, packet)
    }
}

impl Drop for NdisHandle {
    /// Leave every adapter as it was found. The driver also does this itself
    /// when a process that held it exits.
    fn drop(&mut self) {
        let reader = self.reader.get_mut();
        for adapter in &reader.adapters {
            let _ = reader
                .driver
                .set_adapter_mode(adapter.handle, FilterFlags::default());
            let _ = reader.driver.flush_adapter_packet_queue(adapter.handle);
            // SAFETY: the driver no longer signals it.
            let _ = unsafe { CloseHandle(adapter.event) };
        }
        // SAFETY: no thread waits on it any more.
        let _ = unsafe { CloseHandle(self.stop) };
    }
}
