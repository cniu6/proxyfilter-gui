//! 接管系统 DNS（可选，默认关闭）。Windows 会向每张网卡的 DNS 发查询，局域网
//! 路由器这类直连地址不经过隧道，内置解析器和 FakeIP 看不到。打开后：
//! TUN 网卡的 DNS 指向内置解析器；动态 WFP 会话拦掉隧道以外的 53 端口
//! （放行本程序、本机代理核心和回环）。进程退出或崩溃时 Windows 自动删除
//! 过滤器，网卡随之移除。做法参考 sing-tun 的 strict route，代码为独立实现。

#![cfg_attr(not(windows), allow(dead_code))]

use anyhow::Result;
use proxyfilter_core::DnsServerConfig;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// The resolver's addresses inside the tunnel: the first host of each pool.
pub(super) fn resolver_addresses(
    cfg: &DnsServerConfig,
    ipv6: bool,
) -> Result<(Ipv4Addr, Option<Ipv6Addr>)> {
    let v4 = Ipv4Addr::from(u32::from(cfg.pool_v4()?.network()).wrapping_add(1));
    let v6 = ipv6
        .then(|| cfg.pool_v6())
        .transpose()?
        .map(|net| Ipv6Addr::from(u128::from(net.network()).wrapping_add(1)));
    Ok((v4, v6))
}

/// `netsh` argument lists that give the adapter `resolver` as its DNS server.
fn set_commands(index: u32, resolver: IpAddr) -> Vec<Vec<String>> {
    let family = if resolver.is_ipv4() { "ipv4" } else { "ipv6" };
    let words = |list: &[&str]| list.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>();
    let mut set = words(&["interface", family, "set", "dnsservers"]);
    set.push(format!("name={index}"));
    set.push("source=static".to_owned());
    set.push(format!("address={resolver}"));
    set.extend(words(&["register=none", "validate=no"]));
    let mut metric = words(&["interface", family, "set", "interface"]);
    metric.push(format!("interface={index}"));
    metric.push("metric=1".to_owned());
    vec![set, metric]
}

/// Undo a DNS server an earlier run left stored for the adapter.
fn reset_commands(index: u32) -> Vec<Vec<String>> {
    ["ipv4", "ipv6"]
        .into_iter()
        .map(|family| {
            vec![
                "interface".to_owned(),
                family.to_owned(),
                "set".to_owned(),
                "dnsservers".to_owned(),
                format!("name={index}"),
                "source=dhcp".to_owned(),
            ]
        })
        .collect()
}

#[cfg(windows)]
mod imp {
    use super::*;
    use crate::wfp::windows_wfp::WfpSession;
    use anyhow::{bail, ensure, Context};
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::NetworkManagement::IpHelper::{
        ConvertInterfaceAliasToLuid, ConvertInterfaceLuidToIndex,
    };
    use windows::Win32::NetworkManagement::Ndis::NET_LUID_LH;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    fn run(program: &str, args: &[String]) -> Result<()> {
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        let path = std::path::Path::new(&root).join("System32").join(program);
        let status = Command::new(path)
            .args(args)
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .with_context(|| format!("无法运行 {program}"))?;
        if !status.success() {
            bail!("{program} {} 失败（{status}）", args.join(" "));
        }
        Ok(())
    }

    /// Cached answers would outlive the change in both directions.
    fn flush_cache() {
        let _ = run("ipconfig.exe", &["/flushdns".to_owned()]);
    }

    fn adapter(name: &str) -> Result<(u64, u32)> {
        let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        let mut luid = NET_LUID_LH::default();
        let mut index = 0u32;
        unsafe {
            let rc = ConvertInterfaceAliasToLuid(PCWSTR(wide.as_ptr()), &mut luid);
            ensure!(rc == ERROR_SUCCESS, "找不到网卡 {name}（{}）", rc.0);
            let rc = ConvertInterfaceLuidToIndex(&luid, &mut index);
            ensure!(
                rc == ERROR_SUCCESS,
                "无法取得网卡 {name} 的序号（{}）",
                rc.0
            );
        }
        Ok((unsafe { luid.Value }, index))
    }

    /// Held while the tunnel answers the system's DNS; dropping it puts
    /// things back.
    pub(crate) struct SystemDns {
        index: u32,
        guard: Option<WfpSession>,
    }

    impl SystemDns {
        /// `apps` may also ask servers outside the tunnel.
        pub(crate) fn apply(
            name: &str,
            v4: Ipv4Addr,
            v6: Option<Ipv6Addr>,
            apps: &[String],
        ) -> Result<Self> {
            let (luid, index) = adapter(name)?;
            // Built first, so a failure below still resets the adapter.
            let mut this = Self { index, guard: None };
            for resolver in std::iter::once(IpAddr::V4(v4)).chain(v6.map(IpAddr::V6)) {
                for args in set_commands(index, resolver) {
                    run("netsh.exe", &args)?;
                }
            }
            this.guard = Some(WfpSession::block_outside_dns(luid, apps)?);
            flush_cache();
            Ok(this)
        }

        /// Forget a DNS server stored by a run that did not end cleanly.
        pub(crate) fn clear(name: &str) {
            if let Ok((_, index)) = adapter(name) {
                for args in reset_commands(index) {
                    let _ = run("netsh.exe", &args);
                }
            }
        }
    }

    impl Drop for SystemDns {
        fn drop(&mut self) {
            drop(self.guard.take());
            for args in reset_commands(self.index) {
                let _ = run("netsh.exe", &args);
            }
            flush_cache();
        }
    }
}

#[cfg(windows)]
pub(crate) use imp::SystemDns;

#[cfg(not(windows))]
pub(crate) struct SystemDns;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_resolver_sits_on_the_first_host_of_each_pool() {
        let cfg = DnsServerConfig::default();
        let (v4, v6) = resolver_addresses(&cfg, true).unwrap();
        assert_eq!(v4, Ipv4Addr::new(198, 18, 0, 1));
        assert_eq!(v6, Some("fdfe:dcba:9876::1".parse().unwrap()));
        assert_eq!(resolver_addresses(&cfg, false).unwrap().1, None);
    }

    #[test]
    fn netsh_is_told_the_adapter_by_index_and_can_be_undone() {
        let set = set_commands(7, "198.18.0.1".parse().unwrap());
        assert_eq!(
            set[0].join(" "),
            "interface ipv4 set dnsservers name=7 source=static address=198.18.0.1 \
             register=none validate=no"
        );
        assert_eq!(
            set[1].join(" "),
            "interface ipv4 set interface interface=7 metric=1"
        );
        let reset = reset_commands(7);
        assert_eq!(
            reset[1].join(" "),
            "interface ipv6 set dnsservers name=7 source=dhcp"
        );
    }
}
