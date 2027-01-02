//! The capture handle over the WinpkFilter driver: every physical TCP/IP
//! adapter is put in tunnel mode for frames this machine sends, and only those.
//! Inbound traffic never passes through us. Virtual TUN/loopback/0-MTU adapters
//! are skipped so switching from TUN or running alongside virtual adapters never
//! loops or stalls. NdisWan stays captured: PPPoE dial-up and the system's own
//! VPN connections send their IP packets there.

use super::frame::{self, Link};
use super::DRIVER_NAME;
use crate::windivert_engine::io::{Outbox, PacketAddr, PacketIo, PacketStop};
use anyhow::{anyhow, ensure, Context, Result};
use ndisapi::{
    DirectionFlags, EthMRequest, EthMRequestMut, EthRequest, FilterFlags, IntermediateBuffer,
    Ndisapi,
};
use parking_lot::Mutex;
use proxyfilter_core::EngineMode;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use windows_54::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows_54::Win32::System::Threading::{
    CreateEventW, ResetEvent, SetEvent, WaitForMultipleObjects,
};

/// How often new adapters (Wi-Fi joined, VPN up) are picked up when no list
/// change event arrived.
const RESCAN: Duration = Duration::from_secs(3);
const WAIT_MS: u32 = 500;
/// `WaitForMultipleObjects` accepts 64 handles: 1 for `stop`, 1 for
/// `adapter_change`, and up to 62 adapters.
const MAX_ADAPTERS: usize = 62;
const NDIS_BATCH_MAX: usize = 64;
const OPEN_RESCAN_ATTEMPTS: usize = 5;
const OPEN_RESCAN_DELAY: Duration = Duration::from_millis(300);

pub(crate) fn installed() -> bool {
    Ndisapi::new(DRIVER_NAME).is_ok_and(|driver| driver.get_version().is_ok())
}

/// Filter out adapters that should never enter WinpkFilter tunnel mode
/// (zero-MTU, the network monitor's NdisWan tap, our own/Wintun TUN adapters,
/// and software loopbacks).
pub(crate) fn should_capture_adapter(name: &str, friendly: &str, _medium: u32, mtu: u16) -> bool {
    if mtu == 0 {
        return false;
    }
    let name_l = name.to_ascii_lowercase();
    let friendly_l = friendly.to_ascii_lowercase();
    const SKIP_SUBSTRS: &[&str] = &[
        "wintun",
        "proxyfilter-tun",
        "proxyfiter-tun",
        "loopback",
        "msloop",
        "km-test",
    ];
    !SKIP_SUBSTRS
        .iter()
        .any(|needle| name_l.contains(needle) || friendly_l.contains(needle))
}

/// Group contiguous packets sharing the same `(adapter, outbound)` tuple into
/// batches of at most `max_batch` items: `(start_idx, count, adapter, outbound)`.
pub(crate) fn batch_runs(
    parts: &[(usize, bool)],
    addrs: &[Link],
    max_batch: usize,
) -> Vec<(usize, usize, usize, bool)> {
    let total = parts.len().min(addrs.len());
    if total == 0 || max_batch == 0 {
        return Vec::new();
    }
    let mut runs = Vec::new();
    let mut start = 0usize;
    while start < total {
        let adapter = addrs[start].adapter;
        let outbound = addrs[start].outbound;
        let mut end = start + 1;
        while end < total
            && end - start < max_batch
            && addrs[end].adapter == adapter
            && addrs[end].outbound == outbound
        {
            end += 1;
        }
        runs.push((start, end - start, adapter, outbound));
        start = end;
    }
    runs
}

impl PacketAddr for Link {
    fn set_outbound(&mut self, outbound: bool) {
        self.outbound = outbound;
    }

    // Frames handed to the IP stack do not come back through send capture.
    fn set_impostor(&mut self, _impostor: bool) {}

    fn mark_checksums_valid(&mut self) {}

    fn max_ip_mtu(&self) -> usize {
        self.max_ip_mtu()
    }
}

/// An adapter in tunnel mode and the event the driver signals for it.
struct Adapter {
    handle: HANDLE,
    event: HANDLE,
}

pub(crate) struct NdisHandle {
    /// Read by the packet thread alone.
    reader: Mutex<Reader>,
    /// Dedicated overlapped send handle with a heap-allocated batch pool.
    sender: Mutex<(Ndisapi, Box<[IntermediateBuffer]>)>,
    stop: HANDLE,
    stopped: AtomicBool,
    next: AtomicUsize,
}

struct Reader {
    driver: Ndisapi,
    adapters: Vec<Adapter>,
    events: Vec<HANDLE>,
    buffers: Box<[IntermediateBuffer]>,
    scanned: Instant,
    adapter_change: HANDLE,
    /// Valid IP frames that did not fit in the previous `recv_batch` buffer.
    pending: VecDeque<(Link, Vec<u8>)>,
}

impl Drop for Reader {
    /// Always restore every tracked adapter and unregister `adapter_change`
    /// before closing any event handle, even if `NdisHandle::open` fails
    /// partway through startup.
    fn drop(&mut self) {
        for adapter in self.adapters.drain(..) {
            let _ = self
                .driver
                .set_adapter_mode(adapter.handle, FilterFlags::default());
            let _ = self.driver.flush_adapter_packet_queue(adapter.handle);
            // SAFETY: the driver no longer signals it.
            let _ = unsafe { CloseHandle(adapter.event) };
        }
        if self.adapter_change.0 != 0 {
            let _ = self.driver.set_adapter_list_change_event(HANDLE::default());
            // SAFETY: unregistered from the driver above and no thread waits on it.
            let _ = unsafe { CloseHandle(self.adapter_change) };
            self.adapter_change = HANDLE::default();
        }
    }
}

// SAFETY: the raw handles are used only through calls that are safe from any
// thread, and each `Ndisapi` sits behind its own lock.
unsafe impl Send for NdisHandle {}
unsafe impl Sync for NdisHandle {}

fn event() -> Result<HANDLE> {
    // SAFETY: an unnamed manual-reset event, closed by its owner.
    Ok(unsafe { CreateEventW(None, true, false, None) }?)
}

fn batch_buffers() -> Box<[IntermediateBuffer]> {
    let mut list = Vec::with_capacity(NDIS_BATCH_MAX);
    list.resize_with(NDIS_BATCH_MAX, IntermediateBuffer::default);
    list.into_boxed_slice()
}

impl Reader {
    /// Sync tracked adapters with currently bound TCP/IP adapters: drop dead
    /// handles (e.g. a stopped TUN adapter) and put newly arrived physical
    /// adapters into tunnel mode.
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
                let _ = self
                    .driver
                    .set_adapter_mode(adapter.handle, FilterFlags::default());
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
            let name = info.get_name();
            if Ndisapi::is_ndiswan_bh(name) {
                continue;
            }
            let friendly = Ndisapi::get_friendly_adapter_name(name).unwrap_or_default();
            if !should_capture_adapter(name, &friendly, info.get_medium(), info.get_mtu()) {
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

    fn read_adapter_batch(
        &mut self,
        index: usize,
        out_buf: &mut [u8],
        out_pos: &mut usize,
        out_addrs: &mut Vec<Link>,
        passthrough: &mut Vec<usize>,
    ) -> Option<(HANDLE, usize)> {
        let adapter_handle = self.adapters.get(index)?.handle;
        let mut req =
            EthMRequestMut::<NDIS_BATCH_MAX>::from_iter(adapter_handle, self.buffers.iter_mut());
        if self.driver.read_packets(&mut req).is_err() {
            return None;
        }
        let mut count = 0usize;
        passthrough.clear();
        let mut slot = 0usize;
        for packet_buf in req.drain_success() {
            let data = packet_buf.get_data();
            if let Some((parsed_link, ip_pkt)) = frame::split_link(adapter_handle.0 as usize, data)
            {
                if self.pending.is_empty() {
                    if let Some(dst) = out_buf.get_mut(*out_pos..*out_pos + ip_pkt.len()) {
                        dst.copy_from_slice(ip_pkt);
                        *out_pos += ip_pkt.len();
                        out_addrs.push(parsed_link);
                        count += 1;
                        slot += 1;
                        continue;
                    }
                }
                // Buffer full for this valid IP frame: queue it for the next
                // `recv_batch` instead of passing it straight through.
                self.pending.push_back((parsed_link, ip_pkt.to_vec()));
                slot += 1;
                continue;
            }
            // Non-IP (ARP and the like): record slot for immediate passthrough.
            passthrough.push(slot);
            slot += 1;
        }
        Some((adapter_handle, count))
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
            events: Vec::with_capacity(MAX_ADAPTERS + 2),
            buffers: batch_buffers(),
            scanned: Instant::now(),
            adapter_change: HANDLE::default(),
            pending: VecDeque::new(),
        };
        let sender = open()?;
        let stop = event()?;
        let adapter_change = match event() {
            Ok(ev) => ev,
            Err(err) => {
                // SAFETY: `stop` is owned locally and no thread has seen it.
                let _ = unsafe { CloseHandle(stop) };
                return Err(err);
            }
        };
        reader.adapter_change = adapter_change;
        let _ = reader.driver.set_adapter_list_change_event(adapter_change);
        let mut last_err = None;
        for attempt in 0..OPEN_RESCAN_ATTEMPTS {
            match reader.rescan() {
                Ok(()) => {
                    last_err = None;
                    break;
                }
                Err(err) => {
                    last_err = Some(err);
                    if attempt + 1 < OPEN_RESCAN_ATTEMPTS {
                        std::thread::sleep(OPEN_RESCAN_DELAY);
                    }
                }
            }
        }
        if let Some(err) = last_err {
            // `Reader::drop` restores adapters, unregisters `adapter_change`, and closes it.
            // SAFETY: local handle never shared.
            let _ = unsafe { CloseHandle(stop) };
            return Err(err).context("无法接管网卡");
        }
        Ok(Self {
            reader: Mutex::new(reader),
            sender: Mutex::new((sender, batch_buffers())),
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
        let (driver, buffers) = &mut *sender;
        let buffer = &mut buffers[0];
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

    fn passthrough_batch(&self, adapter: HANDLE, frames: &[IntermediateBuffer], indices: &[usize]) {
        if indices.is_empty() {
            return;
        }
        let sender = self.sender.lock();
        let req = EthMRequest::<NDIS_BATCH_MAX>::from_iter(
            adapter,
            indices.iter().filter_map(|&idx| frames.get(idx)),
        );
        if sender.0.send_packets_to_adapter(&req).is_err() {
            for &idx in indices {
                if let Some(buf) = frames.get(idx) {
                    let mut single = EthRequest::new(adapter);
                    single.set_packet(buf);
                    let _ = sender.0.send_packet_to_adapter(&single);
                }
            }
        }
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
        let mut addrs = Vec::with_capacity(1);
        let len = self.recv_batch(out, &mut addrs)?;
        if let Some(first) = addrs.first().copied() {
            *link = first;
        }
        Ok(len)
    }

    fn recv_batch(&self, out: &mut [u8], addrs: &mut Vec<Link>) -> Result<usize> {
        let mut reader = self.reader.lock();
        let mut passthrough = Vec::with_capacity(NDIS_BATCH_MAX);
        loop {
            ensure!(!self.stopped.load(Ordering::Acquire), "capture stopped");
            if reader.scanned.elapsed() >= RESCAN {
                if let Err(err) = reader.rescan() {
                    tracing::warn!(%err, "Cannot rescan adapters");
                }
            }
            addrs.clear();
            let mut written = 0usize;
            while let Some((_link, pkt)) = reader.pending.front() {
                if written > 0 && out.len().saturating_sub(written) < pkt.len() {
                    break;
                }
                let Some((link, pkt)) = reader.pending.pop_front() else {
                    break;
                };
                if let Some(dst) = out.get_mut(written..written + pkt.len()) {
                    dst.copy_from_slice(&pkt);
                    written += pkt.len();
                    addrs.push(link);
                } else {
                    tracing::warn!(
                        pkt_len = pkt.len(),
                        buf_len = out.len(),
                        "WinpkFilter buffered IP packet exceeds receive buffer"
                    );
                }
            }
            if written > 0 {
                return Ok(written);
            }
            // Reset before reading: a frame that lands in between signals again.
            let stop = self.stop;
            let adapter_change = reader.adapter_change;
            {
                let Reader {
                    adapters, events, ..
                } = &mut *reader;
                events.clear();
                events.push(stop);
                events.push(adapter_change);
                for adapter in adapters.iter() {
                    // SAFETY: the events live as long as the reader.
                    let _ = unsafe { ResetEvent(adapter.event) };
                    events.push(adapter.event);
                }
            }
            let mut passed = false;
            let count = reader.adapters.len();
            let first = self.next.fetch_add(1, Ordering::Relaxed);
            for step in 0..count {
                let index = (first + step) % count;
                if out.len().saturating_sub(written) < 1514 {
                    break;
                }
                if let Some((adapter_handle, _got)) =
                    reader.read_adapter_batch(index, out, &mut written, addrs, &mut passthrough)
                {
                    if !passthrough.is_empty() {
                        self.passthrough_batch(adapter_handle, &reader.buffers, &passthrough);
                    }
                    if written > 0 {
                        return Ok(written);
                    }
                    passed |= !passthrough.is_empty();
                }
            }
            // More may be queued behind a batch that held nothing for us, and
            // its event will not fire again for those.
            if passed {
                continue;
            }
            // SAFETY: the handles are live for the whole wait.
            let waited = unsafe { WaitForMultipleObjects(&reader.events, false, WAIT_MS) };
            if waited == windows_54::Win32::Foundation::WAIT_EVENT(WAIT_OBJECT_0.0 + 1) {
                // SAFETY: `adapter_change` lives as long as `self`.
                let _ = unsafe { ResetEvent(adapter_change) };
                if let Err(err) = reader.rescan() {
                    tracing::warn!(%err, "Cannot rescan adapters after change notification");
                }
            }
        }
    }

    fn send(&self, packet: &mut [u8], link: &mut Link, recalc: bool) -> Result<()> {
        // Outgoing frames were taken before the adapter's checksum offload.
        if recalc || link.outbound {
            frame::complete_checksums(packet);
        }
        self.deliver(link, packet)
    }

    fn flush(&self, out: &mut Outbox<Link>) {
        if out.parts.is_empty() {
            return;
        }
        let mut offsets = Vec::with_capacity(out.parts.len());
        let mut at = 0usize;
        for &(len, recalc) in &out.parts {
            offsets.push((at, len, recalc));
            at += len;
        }
        let runs = batch_runs(&out.parts, &out.addrs, NDIS_BATCH_MAX);
        for (start, count, adapter, outbound) in runs {
            if adapter == 0 {
                continue;
            }
            let ok = {
                let mut sender = self.sender.lock();
                let (driver, buffers) = &mut *sender;
                let mut built = 0usize;
                for i in start..start + count {
                    let (off, len, recalc) = offsets[i];
                    let link = &out.addrs[i];
                    let pkt = &mut out.bytes[off..off + len];
                    if recalc || link.outbound {
                        frame::complete_checksums(pkt);
                    }
                    let buf = &mut buffers[built];
                    let Some(frame_len) = frame::join(link, pkt, &mut buf.buffer.0) else {
                        continue;
                    };
                    buf.set_length(frame_len as u32);
                    buf.device_flags = if outbound {
                        DirectionFlags::PACKET_FLAG_ON_SEND
                    } else {
                        DirectionFlags::PACKET_FLAG_ON_RECEIVE
                    };
                    built += 1;
                }
                if built == 0 {
                    true
                } else {
                    let req = EthMRequest::<NDIS_BATCH_MAX>::from_iter(
                        HANDLE(adapter as isize),
                        buffers[..built].iter(),
                    );
                    if outbound {
                        driver.send_packets_to_adapter(&req).is_ok()
                    } else {
                        driver.send_packets_to_mstcp(&req).is_ok()
                    }
                }
            };
            if !ok {
                for i in start..start + count {
                    let (off, len, _) = offsets[i];
                    let _ = self.deliver(&out.addrs[i], &out.bytes[off..off + len]);
                }
            }
        }
        out.clear();
    }
}

impl Drop for NdisHandle {
    fn drop(&mut self) {
        // `Reader::drop` handles restoring adapter modes, unregistering
        // `adapter_change`, and closing adapter/change events.
        // SAFETY: no thread waits on this handle any more.
        let _ = unsafe { CloseHandle(self.stop) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_loopback_and_zero_mtu_adapters_are_skipped() {
        assert!(should_capture_adapter(
            "\\DEVICE\\{1234}",
            "Ethernet",
            0,
            1500
        ));
        assert!(!should_capture_adapter(
            "\\DEVICE\\{1234}",
            "Ethernet",
            0,
            0
        ));
        assert!(!should_capture_adapter(
            "\\DEVICE\\{1234}",
            "ProxyFiter-TUN",
            0,
            9000
        ));
        assert!(!should_capture_adapter(
            "\\DEVICE\\{1234}",
            "Wintun Userspace Tunnel",
            0,
            1500
        ));
        assert!(!should_capture_adapter(
            "\\DEVICE\\MSLOOP",
            "Loopback",
            0,
            1500
        ));
        // A PPPoE connection's packets only show up here.
        assert!(should_capture_adapter(
            "\\DEVICE\\NDISWANIP",
            "WAN Miniport (IP)",
            0,
            1500
        ));
    }

    #[test]
    fn batch_runs_groups_contiguous_adapter_and_direction() {
        let link = |adapter: usize, outbound: bool| Link {
            adapter,
            outbound,
            ..Link::default()
        };
        let parts = [
            (60, false),
            (60, false),
            (60, false),
            (60, false),
            (60, false),
        ];
        let addrs = [
            link(1, true),
            link(1, true),
            link(1, false),
            link(2, false),
            link(2, false),
        ];
        assert_eq!(
            batch_runs(&parts, &addrs, 64),
            vec![(0, 2, 1, true), (2, 1, 1, false), (3, 2, 2, false)]
        );
        // Respects max_batch cap.
        assert_eq!(
            batch_runs(&parts[..3], &[link(7, true); 3], 2),
            vec![(0, 2, 7, true), (2, 1, 7, true)]
        );
    }
}
