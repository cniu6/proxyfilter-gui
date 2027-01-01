//! 接管系统 DNS（可选，默认关闭）。系统发给局域网路由器这类直连地址的查询
//! 不经过隧道，内置解析器和 FakeIP 看不到。打开后：
//!
//! - Windows：TUN 网卡的 DNS 指向内置解析器；动态 WFP 会话拦掉隧道以外的
//!   53 端口（放行本程序、本机代理核心和回环）。
//! - Linux：用 `resolvectl` 把 systemd-resolved 的全部查询交给 TUN 网卡，
//!   网卡移除后设置随之消失。没有 systemd-resolved 时不支持。
//! - macOS：用 `scutil` 登记一个临时解析器，`scutil` 退出（包括本进程崩溃）
//!   时系统自动删除。
//!
//! 做法参考 sing-tun，代码为独立实现。

#![cfg_attr(
    not(any(windows, target_os = "linux", target_os = "macos")),
    allow(dead_code)
)]

use anyhow::Result;
use proxyfilter_core::DnsServerConfig;
#[cfg(any(windows, test))]
use std::net::IpAddr;
use std::net::{Ipv4Addr, Ipv6Addr};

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

/// `resolvectl` argument lists that send every lookup to the tunnel's link.
#[cfg(any(target_os = "linux", test))]
fn resolved_commands(name: &str, v4: Ipv4Addr, v6: Option<Ipv6Addr>) -> Vec<Vec<String>> {
    let words = |list: &[&str]| list.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>();
    let mut servers = words(&["dns", name]);
    servers.push(v4.to_string());
    servers.extend(v6.map(|ip| ip.to_string()));
    // `~.` routes every name to this link.
    vec![
        words(&["domain", name, "~."]),
        words(&["default-route", name, "yes"]),
        servers,
    ]
}

/// What `scutil` is told. A temporary key goes away with the `scutil` session.
#[cfg(any(target_os = "macos", test))]
fn scutil_script(v4: Ipv4Addr, v6: Option<Ipv6Addr>) -> String {
    let servers = std::iter::once(v4.to_string())
        .chain(v6.map(|ip| ip.to_string()))
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        "d.init\nd.add ServerAddresses * {servers}\nd.add SupplementalMatchDomains * \"\"\n\
         add State:/Network/Service/ProxyFilterTUN/DNS temporary\n"
    )
}

/// `netsh` argument lists that give the adapter `resolver` as its DNS server.
#[cfg(any(windows, test))]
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
#[cfg(any(windows, test))]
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

#[cfg(target_os = "linux")]
mod imp {
    use super::*;
    use anyhow::{bail, Context};

    fn resolvectl(args: &[String]) -> Result<()> {
        let out = crate::unix_command::system_tool("resolvectl", args, &[])
            .context("接管系统 DNS 需要 systemd-resolved（无法运行 resolvectl）")?;
        if !out.status.success() {
            bail!(
                "resolvectl {} 失败：{}",
                args.join(" "),
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        Ok(())
    }

    fn flush() {
        let _ = resolvectl(&["flush-caches".to_owned()]);
    }

    pub(crate) struct SystemDns {
        name: String,
    }

    impl SystemDns {
        pub(crate) fn apply(
            name: &str,
            v4: Ipv4Addr,
            v6: Option<Ipv6Addr>,
            _apps: &[String],
        ) -> Result<Self> {
            // Built first, so a failure below still reverts the link.
            let this = Self {
                name: name.to_owned(),
            };
            for args in resolved_commands(name, v4, v6) {
                resolvectl(&args)?;
            }
            flush();
            Ok(this)
        }

        /// The settings live on the link and go with it.
        pub(crate) fn clear(_name: &str) {}
    }

    impl Drop for SystemDns {
        fn drop(&mut self) {
            let _ = resolvectl(&["revert".to_owned(), self.name.clone()]);
            flush();
        }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use super::*;
    use anyhow::{ensure, Context};
    use std::io::Write;
    use std::process::{Child, Command, Stdio};

    fn flush() {
        let _ = crate::unix_command::system_tool("dscacheutil", ["-flushcache"], &[]);
        let _ = crate::unix_command::system_tool("killall", ["-HUP", "mDNSResponder"], &[]);
    }

    /// The `scutil` session that owns the temporary resolver.
    pub(crate) struct SystemDns {
        scutil: Child,
    }

    impl SystemDns {
        pub(crate) fn apply(
            _name: &str,
            v4: Ipv4Addr,
            v6: Option<Ipv6Addr>,
            _apps: &[String],
        ) -> Result<Self> {
            let scutil = Command::new("/usr/sbin/scutil")
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .context("无法运行 scutil")?;
            let mut this = Self { scutil };
            let input = this.scutil.stdin.as_mut().context("scutil 没有输入管道")?;
            input.write_all(scutil_script(v4, v6).as_bytes())?;
            input.flush()?;
            std::thread::sleep(std::time::Duration::from_millis(200));
            ensure!(this.scutil.try_wait()?.is_none(), "scutil 意外退出");
            flush();
            Ok(this)
        }

        /// A temporary key cannot outlive the session that added it.
        pub(crate) fn clear(_name: &str) {}
    }

    impl Drop for SystemDns {
        fn drop(&mut self) {
            drop(self.scutil.stdin.take());
            let _ = self.scutil.wait();
            flush();
        }
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod imp {
    use super::*;

    pub(crate) struct SystemDns;

    impl SystemDns {
        pub(crate) fn apply(
            _name: &str,
            _v4: Ipv4Addr,
            _v6: Option<Ipv6Addr>,
            _apps: &[String],
        ) -> Result<Self> {
            anyhow::bail!("此平台不支持接管系统 DNS")
        }

        pub(crate) fn clear(_name: &str) {}
    }
}

pub(crate) use imp::SystemDns;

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

    #[test]
    fn linux_sends_every_name_to_the_tunnel_link() {
        let v4 = Ipv4Addr::new(198, 18, 0, 1);
        let lines: Vec<String> = resolved_commands("tun0", v4, None)
            .iter()
            .map(|c| c.join(" "))
            .collect();
        assert_eq!(
            lines,
            [
                "domain tun0 ~.",
                "default-route tun0 yes",
                "dns tun0 198.18.0.1"
            ]
        );
    }

    #[test]
    fn macos_registers_a_temporary_catch_all_resolver() {
        let script = scutil_script(Ipv4Addr::new(198, 18, 0, 1), None);
        assert!(script.contains("d.add ServerAddresses * 198.18.0.1\n"));
        assert!(script.contains("d.add SupplementalMatchDomains * \"\"\n"));
        assert!(script.ends_with("/DNS temporary\n"));
    }
}
