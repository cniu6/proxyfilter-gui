//! The hooks, as bytecode. Connect and sendmsg hooks swap an app's
//! destination for a loopback "slot" address 127.a.b.c on our port and record
//! the original in the slot map; recvmsg and getpeername hooks swap it back, so
//! the app never sees the detour. See the module docs of `ebpf` for the map.

use super::asm::*;

const HELPER_LOOKUP: i32 = 1;
const HELPER_UPDATE: i32 = 2;
const HELPER_PID_TGID: i32 = 14;
const HELPER_SOCKET_COOKIE: i32 = 46;
const HELPER_NS_PID_TGID: i32 = 120;
const HELPER_NETNS_COOKIE: i32 = 122;
const NOEXIST: i32 = 1;
const TCP: i32 = 6;
const UDP: i32 = 17;
/// The IPv4-mapped prefix word `00 00 ff ff`, as a little-endian load sees it.
const MAPPED: u32 = u32::from_ne_bytes([0, 0, 0xff, 0xff]);
/// Final 32-bit word of `::1` in memory order.
const V6_LOOPBACK_LAST: u32 = u32::from_ne_bytes([0, 0, 0, 1]);
/// First 12 bytes of every IPv6 slot address `fd70:6672:6f78::7fab:cdef`;
/// byte 12 is `0x7f` and the last three bytes hold the 24-bit slot index.
pub(crate) const SLOT6_PREFIX: [u8; 12] = [0xfd, 0x70, 0x66, 0x72, 0x6f, 0x78, 0, 0, 0, 0, 0, 0];
/// Probes before a connect fails closed for want of a free slot.
const PROBES: usize = 4;
/// Native IPv6 UDP listener stripe count so one unconnected UDPv6 socket can
/// talk to multiple distinct IPv6 destinations concurrently on `[::1]`.
pub(crate) const UDP6_PORTS: usize = 16;

// `struct bpf_sock_addr` offsets.
const USER_IP4: i16 = 4;
const USER_IP6: i16 = 8;
const USER_PORT: i16 = 24;
const PROTOCOL: i16 = 36;

// Stack layout: the 32-byte slot value at fp-32, the v4 key at fp-36, the 8-byte aligned v6 key at fp-40,
// the 8-byte `struct bpf_pidns_info { u32 pid; u32 tgid; }` scratch buffer at fp-48,
// the 8-byte saved IPv6 socket cookie at fp-56, and the 4-byte UDPv6 stripe cursor at fp-60.
const VALUE: i16 = -32;
const KEY: i16 = -36;
const KEY6: i16 = -40;
const NSINFO: i16 = -48;
const COOKIE6: i16 = -56;
const STRIPE6: i16 = -60;
const RESTORE_KEY6: i16 = -8;

/// Facts baked into every program.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Params {
    pub map_fd: i32,
    pub map6_fd: i32,
    /// Kernel `(dev_t, ino)` of `/proc/self/ns/pid` (`pidns_ino == 0` falls back to root PID ns).
    pub pidns_dev: u64,
    pub pidns_ino: u64,
    /// Our own process in our PID namespace; its sockets are never redirected.
    pub own_tgid: u32,
    /// Only sockets in our network namespace are redirected.
    pub netns: u64,
    pub tcp_port: u16,
    pub udp_port: u16,
    pub tcp6_port: u16,
    pub udp6_ports: [u16; UDP6_PORTS],
    /// Use `fd70:6672:6f78::7fab:cdef` slot addresses backed by a local `/104`
    /// route (`src ::1`) on `lo` instead of the 16-stripe `::1` cookie fallback.
    pub v6_slots: bool,
}

/// [`SLOT6_PREFIX`] as three words in memory order, as a `W` load sees them.
fn slot6_words() -> [u32; 3] {
    let w = |i: usize| u32::from_ne_bytes(SLOT6_PREFIX[i..i + 4].try_into().unwrap());
    [w(0), w(4), w(8)]
}

/// Jump to `other` unless `ctx + USER_IP6` is in `SLOT6_PREFIX` + `0x7f`.
fn require_slot6(a: &mut Asm, other: Label) {
    for (i, word) in slot6_words().into_iter().enumerate() {
        a.load(Size::W, R3, R6, USER_IP6 + 4 * i as i16)
            .mov32(R4, word);
        a.jump_reg(Cond::Ne, R3, R4, other);
    }
    a.load(Size::W, R3, R6, USER_IP6 + 12)
        .alu64(Op::And, R3, 0xff)
        .jump(Cond::Ne, R3, 0x7f, other);
}

/// Jump to `allow` if `ctx + USER_IP6` is already an IPv6 slot address.
/// Preserves `R7`.
fn skip_slot6(a: &mut Asm, allow: Label) {
    let not_slot = a.label();
    for (i, word) in slot6_words().into_iter().enumerate() {
        a.load(Size::W, R3, R6, USER_IP6 + 4 * i as i16)
            .mov32(R4, word);
        a.jump_reg(Cond::Ne, R3, R4, not_slot);
    }
    a.load(Size::W, R3, R6, USER_IP6 + 12)
        .alu64(Op::And, R3, 0xff)
        .jump(Cond::Eq, R3, 0x7f, allow);
    a.bind(not_slot);
}

/// A port as `user_port` holds it: network order in the low 16 bits.
fn net_port(port: u16) -> i32 {
    i32::from(port.to_be())
}

fn skip_other_netns(a: &mut Asm, p: &Params, allow: Label) {
    a.mov_reg(R1, R6).call(HELPER_NETNS_COOKIE);
    a.load_imm64(R2, p.netns).jump_reg(Cond::Ne, R0, R2, allow);
}

/// `R7` holds an IPv4 address in memory order; leave for loopback, "this
/// network", link-local, multicast and broadcast destinations.
fn skip_local_v4(a: &mut Asm, allow: Label) {
    a.mov_reg(R3, R7).alu64(Op::And, R3, 0xff);
    a.jump(Cond::Eq, R3, 127, allow)
        .jump(Cond::Eq, R3, 0, allow)
        .jump(Cond::Ge, R3, 224, allow);
    a.mov_reg(R3, R7).alu64(Op::And, R3, 0xffff);
    a.jump(Cond::Eq, R3, 0xfea9, allow);
}

/// Jump to `not_mapped` unless the IPv6 address at `ctx + USER_IP6` is IPv4-mapped.
fn require_mapped(a: &mut Asm, not_mapped: Label) {
    a.load(Size::W, R3, R6, USER_IP6)
        .jump(Cond::Ne, R3, 0, not_mapped);
    a.load(Size::W, R3, R6, USER_IP6 + 4)
        .jump(Cond::Ne, R3, 0, not_mapped);
    a.load(Size::W, R3, R6, USER_IP6 + 8).mov32(R4, MAPPED);
    a.jump_reg(Cond::Ne, R3, R4, not_mapped);
}

/// `R2` = the 127.a.b.c address of the slot in `R7`, in memory order.
fn slot_to_ip(a: &mut Asm) {
    a.mov_reg(R2, R7)
        .alu32(Op::Rsh, R2, 16)
        .alu32(Op::And, R2, 0xff);
    a.alu32(Op::Lsh, R2, 8);
    a.mov_reg(R3, R7)
        .alu32(Op::Rsh, R3, 8)
        .alu32(Op::And, R3, 0xff);
    a.alu32(Op::Lsh, R3, 16).alu32_reg(Op::Or, R2, R3);
    a.mov_reg(R3, R7)
        .alu32(Op::And, R3, 0xff)
        .alu32(Op::Lsh, R3, 24);
    a.alu32_reg(Op::Or, R2, R3).alu32(Op::Or, R2, 127);
}

/// `R2` = the slot of the 127.a.b.c address in `R7`.
fn ip_to_slot(a: &mut Asm) {
    a.mov_reg(R2, R7)
        .alu32(Op::Rsh, R2, 8)
        .alu32(Op::And, R2, 0xff);
    a.alu32(Op::Lsh, R2, 16);
    a.mov_reg(R3, R7)
        .alu32(Op::Rsh, R3, 16)
        .alu32(Op::And, R3, 0xff);
    a.alu32(Op::Lsh, R3, 8).alu32_reg(Op::Or, R2, R3);
    a.mov_reg(R3, R7)
        .alu32(Op::Rsh, R3, 24)
        .alu32_reg(Op::Or, R2, R3);
}

/// `R3` = our port for the protocol in `R9`, as `user_port` holds it.
fn our_port(a: &mut Asm, p: &Params) {
    let tcp = a.label();
    a.mov(R3, net_port(p.udp_port)).jump(Cond::Ne, R9, TCP, tcp);
    a.mov(R3, net_port(p.tcp_port)).bind(tcp);
}

/// Map stripe index `0..UDP6_PORTS` in `R7` to its `[::1]` port (`user_port` order).
fn udp6_stripe_port_into_r7(a: &mut Asm, p: &Params) {
    let done = a.label();
    for (idx, &port) in p.udp6_ports.iter().enumerate() {
        let next = a.label();
        if idx + 1 < UDP6_PORTS {
            a.jump(Cond::Ne, R7, idx as i32, next);
        }
        a.mov(R7, net_port(port)).goto(done);
        if idx + 1 < UDP6_PORTS {
            a.bind(next);
        }
    }
    a.bind(done);
}

/// Jump to `allow` unless `R7` (`user_port`) is one of our active `[::1]` ports
/// for protocol `R9`.
fn check_our_port6(a: &mut Asm, p: &Params, allow: Label) {
    let udp = a.label();
    let matched = a.label();
    a.jump(Cond::Eq, R7, 0, allow);
    a.jump(Cond::Ne, R9, TCP, udp);
    if p.tcp6_port == 0 {
        a.goto(allow);
    } else {
        a.jump(Cond::Eq, R7, net_port(p.tcp6_port), matched)
            .goto(allow);
    }
    a.bind(udp);
    a.jump(Cond::Ne, R9, UDP, allow);
    for &port in &p.udp6_ports {
        if port != 0 {
            a.jump(Cond::Eq, R7, net_port(port), matched);
        }
    }
    a.goto(allow);
    a.bind(matched);
}

/// connect4/6 (TCP and connected UDP) or sendmsg4/6 (UDP) hook.
pub(crate) fn rewrite(p: &Params, v6: bool, udp_only: bool) -> Vec<Insn> {
    let mut a = Asm::default();
    let allow = a.label();
    let found = a.label();
    let v4dst = a.label();
    let hashed = a.label();
    a.mov_reg(R6, R1);
    a.load(Size::W, R9, R6, PROTOCOL);
    if udp_only {
        a.jump(Cond::Ne, R9, UDP, allow);
    } else {
        let known = a.label();
        a.jump(Cond::Eq, R9, TCP, known)
            .jump(Cond::Ne, R9, UDP, allow)
            .bind(known);
    }
    skip_other_netns(&mut a, p, allow);
    if p.pidns_ino != 0 {
        // Resolve the caller's TGID in our own PID namespace so self-exclusion
        // (`own_tgid == std::process::id()`) and `/proc/<pid>` attribution work
        // inside WSL2, containers and child PID namespaces. Tasks outside our
        // PID namespace get `slot.pid = 0` so they can never collide with an
        // unrelated local PID.
        let outside_pidns = a.label();
        a.store_imm(Size::DW, FP, NSINFO, 0);
        a.load_imm64(R1, p.pidns_dev);
        a.load_imm64(R2, p.pidns_ino);
        a.mov_reg(R3, FP).alu64(Op::Add, R3, NSINFO.into());
        a.mov(R4, 8);
        a.call(HELPER_NS_PID_TGID);
        a.mov(R8, 0).jump(Cond::Ne, R0, 0, outside_pidns);
        a.load(Size::W, R8, FP, NSINFO + 4);
        a.mov32(R3, p.own_tgid).jump_reg(Cond::Eq, R8, R3, allow);
        a.bind(outside_pidns);
    } else {
        a.call(HELPER_PID_TGID).alu64(Op::Rsh, R0, 32);
        a.mov32(R3, p.own_tgid)
            .jump_reg(Cond::Eq, R0, R3, allow)
            .mov_reg(R8, R0);
    }

    // The value: ip[16], port (net order), family, pid, protocol, padding.
    for off in [0, 8, 16, 24] {
        a.store_imm(Size::DW, FP, VALUE + off, 0);
    }
    a.load(Size::W, R2, R6, USER_PORT)
        .jump(Cond::Eq, R2, 0, allow);
    a.store(Size::H, FP, VALUE + 16, R2)
        .store(Size::W, FP, VALUE + 20, R8)
        .store(Size::W, FP, VALUE + 24, R9);
    if v6 {
        let native = a.label();
        let global = a.label();
        require_mapped(&mut a, native);
        a.load(Size::W, R7, R6, USER_IP6 + 12).goto(v4dst);
        a.bind(native);
        a.load(Size::W, R7, R6, USER_IP6);
        a.mov_reg(R3, R7)
            .alu64(Op::And, R3, 0xff)
            .jump(Cond::Eq, R3, 0xff, allow);
        a.mov_reg(R3, R7)
            .alu64(Op::And, R3, 0xc0ff)
            .jump(Cond::Eq, R3, 0x80fe, allow);
        a.load(Size::W, R4, R6, USER_IP6 + 4);
        a.mov_reg(R3, R7).alu64_reg(Op::Or, R3, R4);
        a.load(Size::W, R4, R6, USER_IP6 + 8)
            .alu64_reg(Op::Or, R3, R4);
        a.jump(Cond::Ne, R3, 0, global);
        a.load(Size::W, R3, R6, USER_IP6 + 12)
            .jump(Cond::Eq, R3, 0, allow);
        a.mov32(R4, V6_LOOPBACK_LAST)
            .jump_reg(Cond::Eq, R3, R4, allow);
        a.bind(global);
        if p.v6_slots {
            skip_slot6(&mut a, allow);
        }
        for word in 0..4 {
            a.load(Size::W, R3, R6, USER_IP6 + 4 * word);
            a.store(Size::W, FP, VALUE + 4 * word, R3);
            if word > 0 {
                a.alu32_reg(Op::Xor, R7, R3);
            }
        }
        a.store_imm(Size::H, FP, VALUE + 18, libc::AF_INET6);
        if p.v6_slots {
            a.goto(hashed);
        } else {
            // Fallback when no `/104` local slot route is installed: native IPv6
            // destinations stay in AF_INET6 (`::1`) keyed by `(socket_cookie, our_port6)`
            // so `IPV6_V6ONLY` and source-bound IPv6 sockets never hit the kernel's
            // IPv4-mapped address rejection. Entries are inserted with `NOEXIST` and
            // verified on hit so colliding UDP/TCP flows fail closed.
            a.load(Size::H, R3, FP, VALUE + 16)
                .alu32_reg(Op::Xor, R7, R3);
            let udp6_path = a.label();
            let updated6 = a.label();
            let refuse6 = a.label();
            a.jump(Cond::Ne, R9, TCP, udp6_path);
            if p.tcp6_port == 0 {
                a.goto(allow);
            } else {
                let insert_tcp6 = a.label();
                a.mov(R7, net_port(p.tcp6_port));
                a.mov_reg(R1, R6).call(HELPER_SOCKET_COOKIE);
                a.jump(Cond::Eq, R0, 0, allow);
                a.mov_reg(R3, R7)
                    .alu64(Op::Lsh, R3, 48)
                    .alu64_reg(Op::Xor, R0, R3);
                a.store(Size::DW, FP, KEY6, R0);
                a.load_map(R1, p.map6_fd)
                    .mov_reg(R2, FP)
                    .alu64(Op::Add, R2, KEY6.into());
                a.call(HELPER_LOOKUP).jump(Cond::Eq, R0, 0, insert_tcp6);
                for off in [0, 8, 16, 24] {
                    a.load(Size::DW, R3, R0, off)
                        .load(Size::DW, R4, FP, VALUE + off);
                    a.jump_reg(Cond::Ne, R3, R4, refuse6);
                }
                a.goto(updated6);
                a.bind(insert_tcp6);
                a.load_map(R1, p.map6_fd)
                    .mov_reg(R2, FP)
                    .alu64(Op::Add, R2, KEY6.into());
                a.mov_reg(R3, FP)
                    .alu64(Op::Add, R3, VALUE.into())
                    .mov(R4, NOEXIST);
                a.call(HELPER_UPDATE)
                    .jump(Cond::Eq, R0, 0, updated6)
                    .goto(refuse6);
            }
            a.bind(udp6_path);
            if p.udp6_ports.contains(&0) {
                a.goto(allow);
            } else {
                a.mov_reg(R3, R7)
                    .alu32(Op::Rsh, R3, 4)
                    .alu32_reg(Op::Xor, R7, R3)
                    .alu32(Op::And, R7, (UDP6_PORTS - 1) as i32);
                a.store(Size::W, FP, STRIPE6, R7);
                a.mov_reg(R1, R6).call(HELPER_SOCKET_COOKIE);
                a.jump(Cond::Eq, R0, 0, allow);
                a.store(Size::DW, FP, COOKIE6, R0);
                for attempt in 0..UDP6_PORTS {
                    let compare = a.label();
                    let next = a.label();
                    a.load(Size::W, R7, FP, STRIPE6);
                    udp6_stripe_port_into_r7(&mut a, p);
                    a.load(Size::DW, R0, FP, COOKIE6);
                    a.mov_reg(R3, R7)
                        .alu64(Op::Lsh, R3, 48)
                        .alu64_reg(Op::Xor, R0, R3);
                    a.store(Size::DW, FP, KEY6, R0);
                    a.load_map(R1, p.map6_fd)
                        .mov_reg(R2, FP)
                        .alu64(Op::Add, R2, KEY6.into());
                    a.call(HELPER_LOOKUP).jump(Cond::Ne, R0, 0, compare);
                    a.load_map(R1, p.map6_fd)
                        .mov_reg(R2, FP)
                        .alu64(Op::Add, R2, KEY6.into());
                    a.mov_reg(R3, FP)
                        .alu64(Op::Add, R3, VALUE.into())
                        .mov(R4, NOEXIST);
                    a.call(HELPER_UPDATE)
                        .jump(Cond::Eq, R0, 0, updated6)
                        .goto(next);
                    a.bind(compare);
                    for off in [0, 8, 16, 24] {
                        a.load(Size::DW, R3, R0, off)
                            .load(Size::DW, R4, FP, VALUE + off);
                        a.jump_reg(Cond::Ne, R3, R4, next);
                    }
                    a.goto(updated6);
                    a.bind(next);
                    if attempt + 1 < UDP6_PORTS {
                        a.load(Size::W, R3, FP, STRIPE6)
                            .alu32(Op::Add, R3, 1)
                            .alu32(Op::And, R3, (UDP6_PORTS - 1) as i32);
                        a.store(Size::W, FP, STRIPE6, R3);
                    }
                }
            }
            a.bind(refuse6).ret(0);
            a.bind(updated6);
            a.mov(R4, 0)
                .store(Size::W, R6, USER_IP6, R4)
                .store(Size::W, R6, USER_IP6 + 4, R4)
                .store(Size::W, R6, USER_IP6 + 8, R4);
            a.mov32(R4, V6_LOOPBACK_LAST)
                .store(Size::W, R6, USER_IP6 + 12, R4);
            a.store(Size::W, R6, USER_PORT, R7).ret(1);
        }
    } else {
        a.load(Size::W, R7, R6, USER_IP4);
    }
    a.bind(v4dst);
    skip_local_v4(&mut a, allow);
    a.store(Size::W, FP, VALUE, R7)
        .store_imm(Size::H, FP, VALUE + 18, libc::AF_INET);

    // Slot = hash(ip, port, family, protocol, pid) in 24 bits.
    a.bind(hashed);
    a.load(Size::W, R3, FP, VALUE + 16)
        .alu32_reg(Op::Xor, R7, R3);
    a.alu32_reg(Op::Xor, R7, R9);
    a.mov_reg(R3, R8).alu32(Op::Mul, R3, 0x9e37_79b1_u32 as i32);
    a.alu32_reg(Op::Xor, R7, R3);
    a.mov_reg(R3, R7)
        .alu32(Op::Rsh, R3, 15)
        .alu32_reg(Op::Xor, R7, R3);
    a.alu32(Op::Mul, R7, 0x2c1b_3c6d);
    a.mov_reg(R3, R7)
        .alu32(Op::Rsh, R3, 12)
        .alu32_reg(Op::Xor, R7, R3);
    a.alu32(Op::And, R7, 0x00ff_ffff);

    for _ in 0..PROBES {
        let next = a.label();
        let compare = a.label();
        let nonzero = a.label();
        let usable = a.label();
        // Slots 0 and 0xffffff are 127.0.0.0 and the loopback broadcast address.
        a.jump(Cond::Ne, R7, 0, nonzero).mov(R7, 1).bind(nonzero);
        a.mov32(R3, 0x00ff_ffff).jump_reg(Cond::Ne, R7, R3, usable);
        a.mov(R7, 1).bind(usable);
        a.store(Size::W, FP, KEY, R7);
        a.load_map(R1, p.map_fd)
            .mov_reg(R2, FP)
            .alu64(Op::Add, R2, KEY.into());
        a.call(HELPER_LOOKUP).jump(Cond::Ne, R0, 0, compare);
        a.load_map(R1, p.map_fd)
            .mov_reg(R2, FP)
            .alu64(Op::Add, R2, KEY.into());
        a.mov_reg(R3, FP)
            .alu64(Op::Add, R3, VALUE.into())
            .mov(R4, NOEXIST);
        a.call(HELPER_UPDATE)
            .jump(Cond::Eq, R0, 0, found)
            .goto(next);
        a.bind(compare);
        for off in [0, 8, 16, 24] {
            a.load(Size::DW, R3, R0, off)
                .load(Size::DW, R4, FP, VALUE + off);
            a.jump_reg(Cond::Ne, R3, R4, next);
        }
        a.goto(found);
        a.bind(next);
        a.load(Size::W, R7, FP, KEY).alu32(Op::Add, R7, 1);
        a.alu32(Op::And, R7, 0x00ff_ffff);
    }
    // Every probed slot holds another flow: refuse rather than leak around the proxy.
    a.ret(0);

    a.bind(found);
    a.load(Size::W, R7, FP, KEY);
    slot_to_ip(&mut a);
    our_port(&mut a, p);
    if v6 {
        let mapped = a.label();
        let written = a.label();
        if p.v6_slots {
            a.load(Size::H, R4, FP, VALUE + 18)
                .jump(Cond::Ne, R4, libc::AF_INET6, mapped);
            for (i, word) in slot6_words().into_iter().enumerate() {
                a.mov32(R4, word)
                    .store(Size::W, R6, USER_IP6 + 4 * i as i16, R4);
            }
            a.store(Size::W, R6, USER_IP6 + 12, R2).goto(written);
        }
        a.bind(mapped);
        a.mov(R4, 0)
            .store(Size::W, R6, USER_IP6, R4)
            .store(Size::W, R6, USER_IP6 + 4, R4);
        a.mov32(R4, MAPPED).store(Size::W, R6, USER_IP6 + 8, R4);
        a.store(Size::W, R6, USER_IP6 + 12, R2);
        a.bind(written);
    } else {
        a.store(Size::W, R6, USER_IP4, R2);
    }
    a.store(Size::W, R6, USER_PORT, R3).ret(1);
    a.bind(allow).ret(1);
    a.finish()
}

/// recvmsg4/6 or getpeername4/6 hook: show the original address again.
pub(crate) fn restore(p: &Params, v6: bool) -> Vec<Insn> {
    let mut a = Asm::default();
    let allow = a.label();
    a.mov_reg(R6, R1);
    a.load(Size::W, R9, R6, PROTOCOL);
    if v6 && p.v6_slots {
        let slot6 = a.label();
        let lookup = a.label();
        let restore_mapped = a.label();
        let restore_port = a.label();
        our_port(&mut a, p);
        a.load(Size::W, R2, R6, USER_PORT)
            .jump_reg(Cond::Ne, R2, R3, allow);
        require_mapped(&mut a, slot6);
        a.load(Size::W, R7, R6, USER_IP6 + 12);
        a.mov_reg(R3, R7)
            .alu64(Op::And, R3, 0xff)
            .jump(Cond::Ne, R3, 127, allow)
            .goto(lookup);
        a.bind(slot6);
        require_slot6(&mut a, allow);
        a.load(Size::W, R7, R6, USER_IP6 + 12);
        a.bind(lookup);
        skip_other_netns(&mut a, p, allow);
        ip_to_slot(&mut a);
        a.store(Size::W, FP, -4, R2);
        a.load_map(R1, p.map_fd)
            .mov_reg(R2, FP)
            .alu64(Op::Add, R2, -4);
        a.call(HELPER_LOOKUP).jump(Cond::Eq, R0, 0, allow);
        a.load(Size::W, R3, R0, 24)
            .jump_reg(Cond::Ne, R3, R9, allow);
        a.load(Size::H, R3, R0, 18);
        a.jump(Cond::Eq, R3, libc::AF_INET, restore_mapped);
        a.jump(Cond::Ne, R3, libc::AF_INET6, allow);
        for word in 0..4 {
            a.load(Size::W, R2, R0, 4 * word);
            a.store(Size::W, R6, USER_IP6 + 4 * word, R2);
        }
        a.goto(restore_port);
        a.bind(restore_mapped);
        a.mov(R2, 0)
            .store(Size::W, R6, USER_IP6, R2)
            .store(Size::W, R6, USER_IP6 + 4, R2);
        a.mov32(R2, MAPPED).store(Size::W, R6, USER_IP6 + 8, R2);
        a.load(Size::W, R2, R0, 0)
            .store(Size::W, R6, USER_IP6 + 12, R2);
        a.bind(restore_port);
        a.load(Size::H, R2, R0, 16)
            .store(Size::W, R6, USER_PORT, R2)
            .ret(1);
    } else if v6 {
        let try_native = a.label();
        require_mapped(&mut a, try_native);
        our_port(&mut a, p);
        a.load(Size::W, R2, R6, USER_PORT)
            .jump_reg(Cond::Ne, R2, R3, allow);
        a.load(Size::W, R7, R6, USER_IP6 + 12);
        a.mov_reg(R3, R7)
            .alu64(Op::And, R3, 0xff)
            .jump(Cond::Ne, R3, 127, allow);
        skip_other_netns(&mut a, p, allow);
        ip_to_slot(&mut a);
        a.store(Size::W, FP, -4, R2);
        a.load_map(R1, p.map_fd)
            .mov_reg(R2, FP)
            .alu64(Op::Add, R2, -4);
        a.call(HELPER_LOOKUP).jump(Cond::Eq, R0, 0, allow);
        a.load(Size::W, R3, R0, 24)
            .jump_reg(Cond::Ne, R3, R9, allow);
        a.load(Size::H, R3, R0, 18)
            .jump(Cond::Ne, R3, libc::AF_INET, allow);
        a.mov(R2, 0)
            .store(Size::W, R6, USER_IP6, R2)
            .store(Size::W, R6, USER_IP6 + 4, R2);
        a.mov32(R2, MAPPED).store(Size::W, R6, USER_IP6 + 8, R2);
        a.load(Size::W, R2, R0, 0)
            .store(Size::W, R6, USER_IP6 + 12, R2);
        a.load(Size::H, R2, R0, 16)
            .store(Size::W, R6, USER_PORT, R2)
            .ret(1);

        // Native IPv6 path (`[::1]:our_port6` -> original IPv6 address & port).
        a.bind(try_native);
        a.load(Size::W, R3, R6, USER_IP6)
            .jump(Cond::Ne, R3, 0, allow);
        a.load(Size::W, R3, R6, USER_IP6 + 4)
            .jump(Cond::Ne, R3, 0, allow);
        a.load(Size::W, R3, R6, USER_IP6 + 8)
            .jump(Cond::Ne, R3, 0, allow);
        a.load(Size::W, R3, R6, USER_IP6 + 12)
            .mov32(R4, V6_LOOPBACK_LAST)
            .jump_reg(Cond::Ne, R3, R4, allow);
        a.load(Size::W, R7, R6, USER_PORT);
        check_our_port6(&mut a, p, allow);
        skip_other_netns(&mut a, p, allow);
        a.mov_reg(R1, R6).call(HELPER_SOCKET_COOKIE);
        a.jump(Cond::Eq, R0, 0, allow);
        a.mov_reg(R3, R7)
            .alu64(Op::Lsh, R3, 48)
            .alu64_reg(Op::Xor, R0, R3);
        a.store(Size::DW, FP, RESTORE_KEY6, R0);
        a.load_map(R1, p.map6_fd)
            .mov_reg(R2, FP)
            .alu64(Op::Add, R2, RESTORE_KEY6.into());
        a.call(HELPER_LOOKUP).jump(Cond::Eq, R0, 0, allow);
        a.load(Size::W, R3, R0, 24)
            .jump_reg(Cond::Ne, R3, R9, allow);
        a.load(Size::H, R3, R0, 18)
            .jump(Cond::Ne, R3, libc::AF_INET6, allow);
        for word in 0..4 {
            a.load(Size::W, R2, R0, 4 * word);
            a.store(Size::W, R6, USER_IP6 + 4 * word, R2);
        }
        a.load(Size::H, R2, R0, 16)
            .store(Size::W, R6, USER_PORT, R2)
            .ret(1);
    } else {
        our_port(&mut a, p);
        a.load(Size::W, R2, R6, USER_PORT)
            .jump_reg(Cond::Ne, R2, R3, allow);
        a.load(Size::W, R7, R6, USER_IP4);
        a.mov_reg(R3, R7)
            .alu64(Op::And, R3, 0xff)
            .jump(Cond::Ne, R3, 127, allow);
        skip_other_netns(&mut a, p, allow);
        ip_to_slot(&mut a);
        a.store(Size::W, FP, -4, R2);
        a.load_map(R1, p.map_fd)
            .mov_reg(R2, FP)
            .alu64(Op::Add, R2, -4);
        a.call(HELPER_LOOKUP).jump(Cond::Eq, R0, 0, allow);
        a.load(Size::W, R3, R0, 24)
            .jump_reg(Cond::Ne, R3, R9, allow);
        a.load(Size::H, R3, R0, 18)
            .jump(Cond::Ne, R3, libc::AF_INET, allow);
        a.load(Size::W, R2, R0, 0).store(Size::W, R6, USER_IP4, R2);
        a.load(Size::H, R2, R0, 16)
            .store(Size::W, R6, USER_PORT, R2);
    }
    a.bind(allow).ret(1);
    a.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn udp6_stripes_expand_to_16_and_keep_bytecode_compact() {
        assert_eq!(UDP6_PORTS, 16);
        assert!(UDP6_PORTS.is_power_of_two());
        for v6_slots in [false, true] {
            let p = Params {
                map_fd: 3,
                map6_fd: if v6_slots { -1 } else { 4 },
                pidns_dev: 0,
                pidns_ino: 0,
                own_tgid: 1234,
                netns: 1,
                tcp_port: 40_000,
                udp_port: 40_001,
                tcp6_port: 40_002,
                udp6_ports: std::array::from_fn(|i| 40_003 + i as u16),
                v6_slots,
            };
            for insns in [
                rewrite(&p, false, false),
                rewrite(&p, true, false),
                rewrite(&p, false, true),
                rewrite(&p, true, true),
                restore(&p, false),
                restore(&p, true),
            ] {
                assert!(
                    insns.len() < 4096,
                    "v6_slots={v6_slots}: {} insns exceeded 4096 limit",
                    insns.len()
                );
            }
        }
    }
}
