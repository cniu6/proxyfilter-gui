//! `recvmsg`/`sendmsg` with the control messages a TPROXY UDP socket needs.

use super::{from_sockaddr, to_sockaddr, IPV6_RECVORIGDSTADDR, IP_RECVORIGDSTADDR};
use std::io;
use std::mem::{size_of, zeroed};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::os::fd::RawFd;

/// One datagram with the addresses its control messages carried.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Received {
    pub len: usize,
    pub src: SocketAddr,
    /// Destination before TPROXY (`IP_ORIGDSTADDR`).
    pub orig_dst: Option<SocketAddr>,
    /// Local address the datagram was sent to (`IP_PKTINFO` / `IPV6_PKTINFO`).
    pub local_ip: Option<IpAddr>,
}

/// Receive one datagram without blocking.
pub(crate) fn recv(fd: RawFd, buf: &mut [u8]) -> io::Result<Received> {
    // SAFETY: all buffers below live for the duration of recvmsg and their
    // lengths are passed alongside; control messages are walked with the libc
    // macros, which bound every access by msg_controllen.
    unsafe {
        let mut name: libc::sockaddr_storage = zeroed();
        let mut control = [0u64; 32];
        let mut iov = libc::iovec {
            iov_base: buf.as_mut_ptr().cast(),
            iov_len: buf.len(),
        };
        let mut msg: libc::msghdr = zeroed();
        msg.msg_name = (&mut name as *mut libc::sockaddr_storage).cast();
        msg.msg_namelen = size_of::<libc::sockaddr_storage>() as libc::socklen_t;
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = control.as_mut_ptr().cast();
        msg.msg_controllen = size_of::<[u64; 32]>() as _;
        let n = libc::recvmsg(fd, &mut msg, libc::MSG_DONTWAIT);
        if n < 0 {
            return Err(io::Error::last_os_error());
        }
        let src = from_sockaddr(msg.msg_name.cast(), msg.msg_namelen as usize)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "datagram source"))?;
        let mut out = Received {
            len: n as usize,
            src,
            orig_dst: None,
            local_ip: None,
        };
        let mut cmsg = libc::CMSG_FIRSTHDR(&msg);
        while !cmsg.is_null() {
            let level = (*cmsg).cmsg_level;
            let kind = (*cmsg).cmsg_type;
            let data = libc::CMSG_DATA(cmsg);
            let data_len = ((*cmsg).cmsg_len as usize).saturating_sub(libc::CMSG_LEN(0) as usize);
            if (level == libc::SOL_IP && kind == IP_RECVORIGDSTADDR)
                || (level == libc::SOL_IPV6 && kind == IPV6_RECVORIGDSTADDR)
            {
                out.orig_dst = from_sockaddr(data.cast(), data_len);
            } else if level == libc::SOL_IP
                && kind == libc::IP_PKTINFO
                && data_len >= size_of::<libc::in_pktinfo>()
            {
                let info: libc::in_pktinfo = std::ptr::read_unaligned(data.cast());
                out.local_ip = Some(Ipv4Addr::from(info.ipi_addr.s_addr.to_ne_bytes()).into());
            } else if level == libc::SOL_IPV6
                && kind == libc::IPV6_PKTINFO
                && data_len >= size_of::<libc::in6_pktinfo>()
            {
                let info: libc::in6_pktinfo = std::ptr::read_unaligned(data.cast());
                out.local_ip = Some(Ipv6Addr::from(info.ipi6_addr.s6_addr).into());
            }
            cmsg = libc::CMSG_NXTHDR(&msg, cmsg);
        }
        Ok(out)
    }
}

/// Send one datagram to `to`, choosing the source address `from_ip`
/// through `IP_PKTINFO` / `IPV6_PKTINFO` on a wildcard-bound socket.
pub(crate) fn send_from(
    fd: RawFd,
    payload: &[u8],
    to: SocketAddr,
    from_ip: IpAddr,
) -> io::Result<usize> {
    // SAFETY: as in `recv`; the control buffer holds exactly one pktinfo.
    unsafe {
        let (mut name, name_len) = to_sockaddr(to);
        let mut control = [0u64; 8];
        let mut iov = libc::iovec {
            iov_base: payload.as_ptr() as *mut libc::c_void,
            iov_len: payload.len(),
        };
        let mut msg: libc::msghdr = zeroed();
        msg.msg_name = (&mut name as *mut libc::sockaddr_storage).cast();
        msg.msg_namelen = name_len;
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = control.as_mut_ptr().cast();
        match from_ip {
            IpAddr::V4(from) => {
                msg.msg_controllen = libc::CMSG_SPACE(size_of::<libc::in_pktinfo>() as u32) as _;
                let cmsg = libc::CMSG_FIRSTHDR(&msg);
                (*cmsg).cmsg_level = libc::SOL_IP;
                (*cmsg).cmsg_type = libc::IP_PKTINFO;
                (*cmsg).cmsg_len = libc::CMSG_LEN(size_of::<libc::in_pktinfo>() as u32) as _;
                let info = libc::in_pktinfo {
                    ipi_ifindex: 0,
                    ipi_spec_dst: libc::in_addr {
                        s_addr: u32::from_ne_bytes(from.octets()),
                    },
                    ipi_addr: libc::in_addr { s_addr: 0 },
                };
                std::ptr::write_unaligned(libc::CMSG_DATA(cmsg).cast(), info);
            }
            IpAddr::V6(from) => {
                msg.msg_controllen = libc::CMSG_SPACE(size_of::<libc::in6_pktinfo>() as u32) as _;
                let cmsg = libc::CMSG_FIRSTHDR(&msg);
                (*cmsg).cmsg_level = libc::SOL_IPV6;
                (*cmsg).cmsg_type = libc::IPV6_PKTINFO;
                (*cmsg).cmsg_len = libc::CMSG_LEN(size_of::<libc::in6_pktinfo>() as u32) as _;
                let info = libc::in6_pktinfo {
                    ipi6_addr: libc::in6_addr {
                        s6_addr: from.octets(),
                    },
                    ipi6_ifindex: 0,
                };
                std::ptr::write_unaligned(libc::CMSG_DATA(cmsg).cast(), info);
            }
        }
        let n = libc::sendmsg(fd, &msg, libc::MSG_DONTWAIT);
        if n < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(n as usize)
        }
    }
}
