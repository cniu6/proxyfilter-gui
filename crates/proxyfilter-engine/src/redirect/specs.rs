//! The five redirect backends as registry entries. Each is a real data plane
//! on its own OS and an inert, honestly labelled slot elsewhere.

use super::{Active, Spec};
use crate::{EngineCapabilities, EngineContext};
use anyhow::{bail, Result};
use proxyfilter_core::{EngineMode, ImplementationStage};
use std::sync::Arc;

#[allow(dead_code)]
fn not_here(ctx: Arc<EngineContext>, os: &str) -> Result<Box<dyn Active>> {
    drop(ctx);
    bail!("此引擎只在 {os} 上可用")
}

fn caps(tcp: bool, udp: bool, driver: bool, _notes: &str) -> EngineCapabilities {
    EngineCapabilities {
        tcp,
        udp,
        process_attribution: true,
        requires_admin: true,
        requires_driver: driver,
    }
}

pub(crate) static NFT: Spec = Spec {
    mode: EngineMode::NftRedirect,
    name: "nftables 按程序重定向",
    available: cfg!(target_os = "linux"),
    stage: ImplementationStage::Real,
    capabilities: || {
        caps(
            true,
            true,
            false,
            "Linux 内核 nftables 把本机发出的 TCP 重定向、UDP 用 TPROXY 交给本程序的回环监听，按 /proc 找到所属程序后执行规则。不建虚拟网卡、不改默认路由、不向程序注入任何东西；停止时删除整张 inet proxyfilter 表和策略路由。需要 root 或 CAP_NET_ADMIN，以及 nft 命令。",
        )
    },
    #[cfg(target_os = "linux")]
    start: super::nft::start,
    #[cfg(not(target_os = "linux"))]
    start: |ctx| not_here(ctx, "Linux"),
};

pub(crate) static GATEWAY: Spec = Spec {
    mode: EngineMode::Gateway,
    name: "局域网网关",
    available: cfg!(target_os = "linux"),
    stage: ImplementationStage::Experimental,
    capabilities: || {
        let mut caps = caps(
            true,
            true,
            false,
            "把本机当网关的其他设备，它们的 TCP 和 UDP 由 nftables TPROXY 交给本程序按规则处理。只接管从内网地址进来、目的地不是本机的流量，本机自己的程序不受影响，也不向局域网开监听端口。不改系统设置；ICMP 不处理。停止时删除整张 inet proxyfilter_gw 表和策略路由。需要 root 或 CAP_NET_ADMIN，以及 nft 命令。",
        );
        // The client is another device; there is no app to name.
        caps.process_attribution = false;
        caps
    },
    #[cfg(target_os = "linux")]
    start: super::gateway::start,
    #[cfg(not(target_os = "linux"))]
    start: |ctx| not_here(ctx, "Linux"),
};

pub(crate) static EBPF: Spec = Spec {
    mode: EngineMode::EbpfRedirect,
    name: "eBPF 连接钩子",
    available: cfg!(target_os = "linux"),
    stage: ImplementationStage::Real,
    capabilities: || {
        caps(
            true,
            true,
            false,
            "Linux 内核在程序调用 connect/sendmsg 时把目的地址换成本程序的回环端口，并直接记下是哪个进程发起的，所以归属比查 /proc 更准，也不经过防火墙和路由表。钩子挂在 cgroup v2 根上、只作用于本机网络命名空间，用 bpf link 持有，程序退出或崩溃时内核自动摘除。需要 root（或 CAP_BPF 加 CAP_NET_ADMIN）、Linux 5.14 或更新。设置了 IPV6_V6ONLY 的纯 IPv6 套接字连不出去，而不是绕过规则。",
        )
    },
    #[cfg(target_os = "linux")]
    start: super::ebpf::start,
    #[cfg(not(target_os = "linux"))]
    start: |ctx| not_here(ctx, "Linux"),
};

pub(crate) static PF: Spec = Spec {
    mode: EngineMode::PfRedirect,
    name: "pf 重定向",
    available: cfg!(target_os = "macos"),
    stage: ImplementationStage::Experimental,
    capabilities: || {
        caps(
            true,
            false,
            false,
            "macOS 自带的 pf 防火墙把普通用户程序发出的 TCP 转到本程序的回环监听，再按 libproc 找到所属程序执行规则。规则只放在 com.apple/proxyfilter 锚点里，不改 /etc/pf.conf；停止时清空锚点并只释放自己那份启用。不建虚拟网卡、不改系统代理、不注入程序。只管 TCP，UDP（含 QUIC、DNS）照常直连；以 root 运行的进程也不经过它。需要以 root 运行。",
        )
    },
    #[cfg(target_os = "macos")]
    start: super::pf::start,
    #[cfg(not(target_os = "macos"))]
    start: |ctx| not_here(ctx, "macOS"),
};

pub(crate) static NE: Spec = Spec {
    mode: EngineMode::NetworkExtension,
    name: "Network Extension 透明代理",
    available: cfg!(target_os = "macos"),
    stage: ImplementationStage::Experimental,
    capabilities: || {
        let mut caps = caps(
            true,
            true,
            true,
            "苹果官方的 NETransparentProxyProvider 系统扩展接管各程序的 TCP 和 UDP 连接，并由系统直接告诉我们是哪个程序发起的，再转给本程序按规则处理。不改防火墙、路由和系统代理，不注入程序。需要打包签名后的 ProxyFilterGUI.app（含系统扩展、开发者证书和苹果批准的 Network Extension 权限），第一次使用要在“系统设置 → 隐私与安全性”里允许扩展。本程序本身不需要 root。",
        );
        caps.requires_admin = false;
        caps
    },
    #[cfg(target_os = "macos")]
    start: super::ne::start,
    #[cfg(not(target_os = "macos"))]
    start: |ctx| not_here(ctx, "macOS"),
};

pub(crate) static INJECT: Spec = Spec {
    mode: EngineMode::ProcessHook,
    name: "进程注入",
    available: cfg!(any(
        target_os = "linux",
        all(windows, not(target_arch = "aarch64"))
    )),
    stage: ImplementationStage::Experimental,
    capabilities: || {
        let mut caps = caps(
            true,
            false,
            false,
            if cfg!(target_os = "linux") {
                "用 proxyfilter run <程序> 启动的程序会预加载一个小库（LD_PRELOAD），改写它和它子进程的 TCP 连接，和 proxychains 一类。不需要 root，不改系统设置。只管 TCP；UDP、不是用这条命令启动的程序、静态链接和带 setuid 的程序都不经过它。"
            } else {
                "把一个小 DLL 装进规则里点名的程序，改写它们的 TCP 连接，和 proxychains、Proxifier 的做法一类。不需要驱动和管理员权限。只管 TCP；UDP、没被规则点名的程序、装入前已经打开的连接和应用商店应用都不经过它；以管理员运行的程序要本程序也以管理员运行才能装入。安全软件可能会拦。"
            },
        );
        caps.requires_admin = false;
        caps
    },
    #[cfg(any(target_os = "linux", all(windows, not(target_arch = "aarch64"))))]
    start: super::inject::start,
    #[cfg(not(any(target_os = "linux", all(windows, not(target_arch = "aarch64")))))]
    start: |ctx| not_here(ctx, "Windows x64/x86 或 Linux"),
};

pub(crate) static WFP: Spec = Spec {
    mode: EngineMode::WfpCalloutRedirect,
    name: "WFP 内核重定向",
    available: cfg!(windows),
    stage: ImplementationStage::Experimental,
    capabilities: || {
        caps(
            true,
            false,
            true,
            "Windows 过滤平台的内核驱动在程序发起 TCP 连接时，把目的地址改成本程序的回环端口，并附上原目的地和发起它的进程号，再由本程序按规则处理。不注入程序、不建虚拟网卡、不改路由和系统代理；本程序退出或崩溃时驱动立即停止重定向。只管 TCP，UDP 照常直连。需要管理员权限，以及经过微软签名的 proxyfilter_redirect.sys（见 windows/wfp-redirect/README.md）。",
        )
    },
    #[cfg(windows)]
    start: super::wfp_redirect::start,
    #[cfg(not(windows))]
    start: |ctx| not_here(ctx, "Windows"),
};
