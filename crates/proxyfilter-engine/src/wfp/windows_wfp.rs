//! Native Windows Filtering Platform (WFP) Base Filtering Engine (BFE) session.
//!
//! Zero kernel driver required (`fwpuclnt.dll` user-mode RPC -> Windows BFE).
//! Uses `FWPM_SESSION_FLAG_DYNAMIC` so Windows automatically deletes our sublayer
//! and every installed filter if the process exits, crashes, or is killed.

use super::compiler::{WfpAction, WfpCidr, WfpFilterSpec, WfpLayer, WfpPortMatch};
use anyhow::{ensure, Context, Result};
use std::ffi::{c_void, OsStr};
use std::os::windows::ffi::OsStrExt;
use windows::core::{GUID, PCWSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_SUCCESS, HANDLE};
use windows::Win32::NetworkManagement::WindowsFilteringPlatform::{
    FwpmEngineClose0, FwpmEngineOpen0, FwpmFilterAdd0, FwpmFilterDeleteById0, FwpmFreeMemory0,
    FwpmGetAppIdFromFileName0, FwpmSubLayerAdd0, FwpmTransactionAbort0, FwpmTransactionBegin0,
    FwpmTransactionCommit0, FWPM_ACTION0, FWPM_CONDITION_ALE_APP_ID, FWPM_CONDITION_FLAGS,
    FWPM_CONDITION_IP_LOCAL_INTERFACE, FWPM_CONDITION_IP_LOCAL_PORT, FWPM_CONDITION_IP_PROTOCOL,
    FWPM_CONDITION_IP_REMOTE_ADDRESS, FWPM_CONDITION_IP_REMOTE_PORT, FWPM_DISPLAY_DATA0,
    FWPM_FILTER0, FWPM_FILTER_CONDITION0, FWPM_FILTER_FLAG_CLEAR_ACTION_RIGHT,
    FWPM_LAYER_ALE_AUTH_CONNECT_V4, FWPM_LAYER_ALE_AUTH_CONNECT_V6,
    FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V4, FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V6, FWPM_SESSION0,
    FWPM_SESSION_FLAG_DYNAMIC, FWPM_SUBLAYER0, FWP_ACTION_BLOCK, FWP_ACTION_PERMIT,
    FWP_ACTION_TYPE, FWP_BYTE_BLOB, FWP_BYTE_BLOB_TYPE, FWP_CONDITION_FLAG_IS_LOOPBACK,
    FWP_CONDITION_VALUE0, FWP_DATA_TYPE, FWP_MATCH_EQUAL, FWP_MATCH_FLAGS_ALL_SET, FWP_MATCH_RANGE,
    FWP_RANGE0, FWP_RANGE_TYPE, FWP_UINT16, FWP_UINT32, FWP_UINT64, FWP_UINT8,
    FWP_V4_ADDR_AND_MASK, FWP_V4_ADDR_MASK, FWP_V6_ADDR_AND_MASK, FWP_V6_ADDR_MASK, FWP_VALUE0,
};
use windows_sys::Win32::Storage::FileSystem::GetLongPathNameW;

const RPC_C_AUTHN_DEFAULT: u32 = 0xFFFF_FFFF;
/// BFE error returned when deleting a filter ID that no longer exists.
const FWP_E_FILTER_NOT_FOUND: u32 = 0x8032_0003;

/// Dedicated dynamic WFP sublayer GUID owned by ProxyFilterGUI.
const SUBLAYER_GUID: GUID = GUID::from_u128(0x6c1f_fb8d_9377_47aa_ac32_9201_ca39_5275);

fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

struct SendHandle(HANDLE);
// SAFETY: `WfpSession` is owned behind a Mutex so only one thread invokes BFE RPC calls at a time.
unsafe impl Send for SendHandle {}

/// Sublayer for the relay permit; the heaviest, so it decides before Windows Firewall.
const RELAY_SUBLAYER_GUID: GUID = GUID::from_u128(0x2a0d_91c4_5be7_4f1e_9d36_c8b1_7e04_a65f);

fn unique_sublayer_guid(base: GUID) -> GUID {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64;
    let pid = u64::from(std::process::id());
    let mix_hi = (pid.rotate_left(17)) ^ seq.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    let mix_lo = nanos ^ (seq.rotate_left(31));
    GUID::from_u128(base.to_u128() ^ ((u128::from(mix_hi) << 64) | u128::from(mix_lo)))
}

/// Generate a distinct dynamic sublayer GUID per relay session so overlapping
/// engines (e.g., WinDivert, NDIS, TUN System Stack) never collide on BFE.
fn unique_relay_sublayer_guid() -> GUID {
    unique_sublayer_guid(RELAY_SUBLAYER_GUID)
}

/// An "equals" condition; the caller sets the value that goes with `kind`.
pub(crate) fn condition(field: GUID, kind: FWP_DATA_TYPE) -> FWPM_FILTER_CONDITION0 {
    FWPM_FILTER_CONDITION0 {
        fieldKey: field,
        matchType: FWP_MATCH_EQUAL,
        conditionValue: FWP_CONDITION_VALUE0 {
            r#type: kind,
            ..Default::default()
        },
    }
}

/// `path` without 8.3 short names. A program started through `C:\Users\RUNNER~1`
/// reports that path, while WFP knows it by the long one.
fn long_path(path: Vec<u16>) -> Vec<u16> {
    let mut long = vec![0u16; 32_768];
    // SAFETY: both buffers are valid for the lengths given; `path` ends in NUL.
    let len = unsafe { GetLongPathNameW(path.as_ptr(), long.as_mut_ptr(), long.len() as u32) };
    if len == 0 || len as usize >= long.len() {
        return path;
    }
    long.truncate(len as usize + 1);
    long
}

pub(crate) struct AppIdBlob(pub(crate) *mut FWP_BYTE_BLOB);

impl AppIdBlob {
    /// The id WFP gives the program at `path`; `None` when there is no such file.
    pub(crate) fn of(path: &str) -> Option<Self> {
        let path = long_path(wide(path));
        let mut blob: *mut FWP_BYTE_BLOB = std::ptr::null_mut();
        let rc = unsafe { FwpmGetAppIdFromFileName0(PCWSTR(path.as_ptr()), &mut blob) };
        (rc == ERROR_SUCCESS.0 && !blob.is_null()).then_some(Self(blob))
    }
}

/// Whether one of `paths` can be given a filter by now. Only local drives are
/// looked at: a file server that is down would hold the caller up.
pub(crate) fn any_appeared(paths: &[String]) -> bool {
    use std::path::{Component, Path, Prefix};
    paths.iter().any(|path| {
        let local = matches!(
            Path::new(path).components().next(),
            Some(Component::Prefix(p))
                if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
        );
        local && AppIdBlob::of(path).is_some()
    })
}

impl Drop for AppIdBlob {
    fn drop(&mut self) {
        if !self.0.is_null() {
            let mut ptr = self.0.cast::<c_void>();
            unsafe { FwpmFreeMemory0(&mut ptr) };
        }
    }
}

pub(crate) struct WfpSession {
    handle: SendHandle,
    sublayer: GUID,
    filter_ids: Vec<u64>,
    /// Programs the filters name that are not on this machine; see [`Self::missing`].
    missing: Vec<String>,
}

impl WfpSession {
    /// Open a dynamic BFE session and register ProxyFilterGUI's dedicated sublayer.
    pub fn open() -> Result<Self> {
        Self::open_sublayer(unique_sublayer_guid(SUBLAYER_GUID), 0x8000)
    }

    /// Let connections in to `port` of this program while the session lives,
    /// whatever Windows Firewall says. A transparent engine's relay receives
    /// diverted connections as inbound ones, which the firewall refuses by
    /// default for a program without a rule of its own.
    pub fn admit_relay(port: u16) -> Result<Self> {
        Self::admit_relay_ports(&[port])
    }

    /// Permit inbound connections to every non-zero port in `ports` as well as
    /// unprivileged inbound UDP packets (`1024..=65535`) addressed to this
    /// process (so Windows Firewall cannot degrade Full-Cone EIF direct UDP
    /// replies into Port-Restricted Cone, while privileged ports such as DNS
    /// port 53 remain unaffected), using a unique dynamic sublayer so
    /// concurrent relays never conflict and BFE removes every filter
    /// automatically on exit or crash.
    pub fn admit_relay_ports(ports: &[u16]) -> Result<Self> {
        const IPPROTO_UDP: u8 = 17;
        const UNPRIVILEGED_PORT_MIN: u16 = 1024;

        let mut unique = Vec::with_capacity(ports.len());
        for &port in ports {
            if port != 0 && !unique.contains(&port) {
                unique.push(port);
            }
        }
        let mut session = Self::open_sublayer(unique_relay_sublayer_guid(), u16::MAX)?;
        let exe = std::env::current_exe()?;
        let app = AppIdBlob::of(&exe.to_string_lossy()).context("无法取得本程序的 WFP 标识")?;

        let mut low = FWP_VALUE0 {
            r#type: FWP_UINT16,
            ..Default::default()
        };
        low.Anonymous.uint16 = UNPRIVILEGED_PORT_MIN;
        let mut high = FWP_VALUE0 {
            r#type: FWP_UINT16,
            ..Default::default()
        };
        high.Anonymous.uint16 = u16::MAX;
        let mut udp_port_range = FWP_RANGE0 {
            valueLow: low,
            valueHigh: high,
        };

        for layer in [
            FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V4,
            FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V6,
        ] {
            let mut program = condition(FWPM_CONDITION_ALE_APP_ID, FWP_BYTE_BLOB_TYPE);
            program.conditionValue.Anonymous.byteBlob = app.0;
            let mut protocol = condition(FWPM_CONDITION_IP_PROTOCOL, FWP_UINT8);
            protocol.conditionValue.Anonymous.uint8 = IPPROTO_UDP;
            let mut local_ports = FWPM_FILTER_CONDITION0 {
                fieldKey: FWPM_CONDITION_IP_LOCAL_PORT,
                matchType: FWP_MATCH_RANGE,
                conditionValue: FWP_CONDITION_VALUE0 {
                    r#type: FWP_RANGE_TYPE,
                    ..Default::default()
                },
            };
            local_ports.conditionValue.Anonymous.rangeValue = &mut udp_port_range;
            let mut conditions = [program, protocol, local_ports];
            session.permit_inbound(layer, &mut conditions, "ProxyFilterGUI relay UDP")?;
        }

        for port in unique {
            for layer in [
                FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V4,
                FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V6,
            ] {
                let mut program = condition(FWPM_CONDITION_ALE_APP_ID, FWP_BYTE_BLOB_TYPE);
                program.conditionValue.Anonymous.byteBlob = app.0;
                let mut local_port = condition(FWPM_CONDITION_IP_LOCAL_PORT, FWP_UINT16);
                local_port.conditionValue.Anonymous.uint16 = port;
                let mut conditions = [program, local_port];
                session.permit_inbound(layer, &mut conditions, "ProxyFilterGUI relay")?;
            }
        }
        Ok(session)
    }

    /// Block port 53 everywhere but on the tunnel interface `tun_luid`, on
    /// loopback, and for this program and `apps`. Lives in its own dynamic
    /// sublayer, so Windows drops it if the process dies.
    pub fn block_outside_dns(tun_luid: u64, apps: &[String]) -> Result<Self> {
        const PERMIT_WEIGHT: u8 = 12;
        const BLOCK_WEIGHT: u8 = 10;
        let mut session = Self::open_sublayer(unique_relay_sublayer_guid(), u16::MAX)?;
        let exe = std::env::current_exe()?.to_string_lossy().into_owned();
        let own = AppIdBlob::of(&exe).context("无法取得本程序的 WFP 标识")?;
        let others: Vec<AppIdBlob> = apps.iter().filter_map(|path| AppIdBlob::of(path)).collect();
        let mut luid = tun_luid;

        let port_53 = || {
            let mut port = condition(FWPM_CONDITION_IP_REMOTE_PORT, FWP_UINT16);
            port.conditionValue.Anonymous.uint16 = 53;
            port
        };
        for layer in [
            FWPM_LAYER_ALE_AUTH_CONNECT_V4,
            FWPM_LAYER_ALE_AUTH_CONNECT_V6,
        ] {
            for app in std::iter::once(&own).chain(&others) {
                let mut program = condition(FWPM_CONDITION_ALE_APP_ID, FWP_BYTE_BLOB_TYPE);
                program.conditionValue.Anonymous.byteBlob = app.0;
                session.add_dns_filter(layer, &mut [program, port_53()], None, PERMIT_WEIGHT)?;
            }

            let mut tunnel = condition(FWPM_CONDITION_IP_LOCAL_INTERFACE, FWP_UINT64);
            tunnel.conditionValue.Anonymous.uint64 = &mut luid;
            session.add_dns_filter(layer, &mut [tunnel, port_53()], None, PERMIT_WEIGHT)?;

            let mut loopback = FWPM_FILTER_CONDITION0 {
                fieldKey: FWPM_CONDITION_FLAGS,
                matchType: FWP_MATCH_FLAGS_ALL_SET,
                conditionValue: FWP_CONDITION_VALUE0 {
                    r#type: FWP_UINT32,
                    ..Default::default()
                },
            };
            loopback.conditionValue.Anonymous.uint32 = FWP_CONDITION_FLAG_IS_LOOPBACK;
            session.add_dns_filter(layer, &mut [loopback, port_53()], None, PERMIT_WEIGHT)?;

            session.add_dns_filter(
                layer,
                &mut [port_53()],
                Some(FWP_ACTION_BLOCK),
                BLOCK_WEIGHT,
            )?;
        }
        Ok(session)
    }

    fn add_dns_filter(
        &mut self,
        layer: GUID,
        conditions: &mut [FWPM_FILTER_CONDITION0],
        block: Option<FWP_ACTION_TYPE>,
        weight: u8,
    ) -> Result<()> {
        let mut name = wide("ProxyFilterGUI system DNS");
        let mut class = FWP_VALUE0 {
            r#type: FWP_UINT8,
            ..Default::default()
        };
        class.Anonymous.uint8 = weight;
        let filter = FWPM_FILTER0 {
            displayData: FWPM_DISPLAY_DATA0 {
                name: PWSTR(name.as_mut_ptr()),
                description: PWSTR::null(),
            },
            layerKey: layer,
            subLayerKey: self.sublayer,
            weight: class,
            numFilterConditions: conditions.len() as u32,
            filterCondition: conditions.as_mut_ptr(),
            action: FWPM_ACTION0 {
                r#type: block.unwrap_or(FWP_ACTION_PERMIT),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut id = 0u64;
        let rc = unsafe { FwpmFilterAdd0(self.handle.0, &filter, None, Some(&mut id)) };
        ensure!(
            rc == ERROR_SUCCESS.0,
            "添加 DNS 防泄漏筛选器失败 (code 0x{rc:08X})"
        );
        self.filter_ids.push(id);
        Ok(())
    }

    fn permit_inbound(
        &mut self,
        layer: GUID,
        conditions: &mut [FWPM_FILTER_CONDITION0],
        label: &str,
    ) -> Result<()> {
        let mut name = wide(label);
        let filter = FWPM_FILTER0 {
            displayData: FWPM_DISPLAY_DATA0 {
                name: PWSTR(name.as_mut_ptr()),
                description: PWSTR::null(),
            },
            // Without the right to override it, the permit is final.
            flags: FWPM_FILTER_FLAG_CLEAR_ACTION_RIGHT,
            layerKey: layer,
            subLayerKey: self.sublayer,
            numFilterConditions: conditions.len() as u32,
            filterCondition: conditions.as_mut_ptr(),
            action: FWPM_ACTION0 {
                r#type: FWP_ACTION_PERMIT,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut id = 0u64;
        let rc = unsafe { FwpmFilterAdd0(self.handle.0, &filter, None, Some(&mut id)) };
        ensure!(
            rc == ERROR_SUCCESS.0,
            "添加中继放行筛选器失败 (code 0x{rc:08X})"
        );
        self.filter_ids.push(id);
        Ok(())
    }

    fn open_sublayer(sublayer_key: GUID, weight: u16) -> Result<Self> {
        let mut session_name = wide("ProxyFilterGUI Dynamic WFP Session");
        let mut session_desc = wide("Auto-cleaned firewall & leak-guard session");
        let session_cfg = FWPM_SESSION0 {
            displayData: FWPM_DISPLAY_DATA0 {
                name: PWSTR(session_name.as_mut_ptr()),
                description: PWSTR(session_desc.as_mut_ptr()),
            },
            flags: FWPM_SESSION_FLAG_DYNAMIC,
            ..Default::default()
        };

        let mut handle = HANDLE::default();
        let rc = unsafe {
            FwpmEngineOpen0(
                PCWSTR::null(),
                RPC_C_AUTHN_DEFAULT,
                None,
                Some(&session_cfg),
                &mut handle,
            )
        };
        ensure!(
            rc == ERROR_SUCCESS.0 && !handle.is_invalid(),
            "打开 Windows WFP (BFE) 动态会话失败 (code 0x{rc:08X})，请确认以管理员权限运行且 Base Filtering Engine 服务已启动"
        );

        let session = Self {
            handle: SendHandle(handle),
            sublayer: sublayer_key,
            filter_ids: Vec::new(),
            missing: Vec::new(),
        };

        // Register dynamic sublayer inside a BFE transaction.
        let begin_rc = unsafe { FwpmTransactionBegin0(session.handle.0, 0) };
        ensure!(
            begin_rc == ERROR_SUCCESS.0,
            "开启 WFP 事务失败 (code 0x{begin_rc:08X})"
        );

        let mut sublayer_name = wide("ProxyFilterGUI Firewall Sublayer");
        let mut sublayer_desc = wide("Dynamic ALE connect permit/block filters");
        let sublayer = FWPM_SUBLAYER0 {
            subLayerKey: sublayer_key,
            displayData: FWPM_DISPLAY_DATA0 {
                name: PWSTR(sublayer_name.as_mut_ptr()),
                description: PWSTR(sublayer_desc.as_mut_ptr()),
            },
            weight,
            ..Default::default()
        };
        let add_rc = unsafe { FwpmSubLayerAdd0(session.handle.0, &sublayer, None) };
        if add_rc != ERROR_SUCCESS.0 {
            unsafe {
                let _ = FwpmTransactionAbort0(session.handle.0);
            }
            anyhow::bail!("注册 WFP 动态子层失败 (code 0x{add_rc:08X})");
        }

        let commit_rc = unsafe { FwpmTransactionCommit0(session.handle.0) };
        if commit_rc != ERROR_SUCCESS.0 {
            unsafe {
                let _ = FwpmTransactionAbort0(session.handle.0);
            }
            anyhow::bail!("提交 WFP 子层事务失败 (code 0x{commit_rc:08X})");
        }

        Ok(session)
    }

    /// Atomically replace all installed filters in one BFE transaction.
    pub fn apply_specs(&mut self, specs: &[WfpFilterSpec]) -> Result<usize> {
        let begin_rc = unsafe { FwpmTransactionBegin0(self.handle.0, 0) };
        ensure!(
            begin_rc == ERROR_SUCCESS.0,
            "开启 WFP 规则更新事务失败 (code 0x{begin_rc:08X})"
        );

        // Delete prior dynamic filters in this session first.
        for &id in &self.filter_ids {
            let del_rc = unsafe { FwpmFilterDeleteById0(self.handle.0, id) };
            if del_rc != ERROR_SUCCESS.0 && del_rc != FWP_E_FILTER_NOT_FOUND {
                unsafe {
                    let _ = FwpmTransactionAbort0(self.handle.0);
                }
                anyhow::bail!("删除旧 WFP 筛选器 (id {id}) 失败 (code 0x{del_rc:08X})");
            }
        }

        let mut installed = Vec::with_capacity(specs.len());
        let mut missing = Vec::new();
        for spec in specs {
            match self.install_one(spec) {
                Ok(Some(id)) => installed.push(id),
                Ok(None) => missing.extend(spec.app_path.clone()),
                Err(err) => {
                    unsafe {
                        let _ = FwpmTransactionAbort0(self.handle.0);
                    }
                    return Err(err);
                }
            }
        }

        let commit_rc = unsafe { FwpmTransactionCommit0(self.handle.0) };
        if commit_rc != ERROR_SUCCESS.0 {
            unsafe {
                let _ = FwpmTransactionAbort0(self.handle.0);
            }
            anyhow::bail!("提交 WFP 规则事务失败 (code 0x{commit_rc:08X})");
        }

        self.filter_ids = installed;
        missing.sort_unstable();
        missing.dedup();
        self.missing = missing;
        Ok(self.filter_ids.len())
    }

    /// Programs whose filters could not be installed because there is no such
    /// file: not installed yet, or being replaced by an update right now.
    pub fn missing(&self) -> &[String] {
        &self.missing
    }

    fn install_one(&self, spec: &WfpFilterSpec) -> Result<Option<u64>> {
        // Backing storage kept alive until `FwpmFilterAdd0` returns.
        let _app_blob: Option<AppIdBlob>;
        let mut v4_mask: Option<FWP_V4_ADDR_AND_MASK> = None;
        let mut v6_mask: Option<FWP_V6_ADDR_AND_MASK> = None;
        let mut port_range: Option<FWP_RANGE0> = None;
        let mut conditions: Vec<FWPM_FILTER_CONDITION0> = Vec::with_capacity(4);

        if let Some(app_path) = &spec.app_path {
            let Some(guard) = AppIdBlob::of(app_path) else {
                // Skip non-existent paths instead of aborting the entire rule table.
                return Ok(None);
            };
            let mut cond = condition(FWPM_CONDITION_ALE_APP_ID, FWP_BYTE_BLOB_TYPE);
            cond.conditionValue.Anonymous.byteBlob = guard.0;
            conditions.push(cond);
            _app_blob = Some(guard);
        } else {
            _app_blob = None;
        }

        if let Some(cidr) = spec.remote_cidr {
            match cidr {
                WfpCidr::V4 { addr, mask } => {
                    let slot = v4_mask.insert(FWP_V4_ADDR_AND_MASK { addr, mask });
                    let mut cond = FWPM_FILTER_CONDITION0 {
                        fieldKey: FWPM_CONDITION_IP_REMOTE_ADDRESS,
                        matchType: FWP_MATCH_EQUAL,
                        conditionValue: FWP_CONDITION_VALUE0 {
                            r#type: FWP_V4_ADDR_MASK,
                            ..Default::default()
                        },
                    };
                    cond.conditionValue.Anonymous.v4AddrMask = slot;
                    conditions.push(cond);
                }
                WfpCidr::V6 { addr, prefix } => {
                    let slot = v6_mask.insert(FWP_V6_ADDR_AND_MASK {
                        addr,
                        prefixLength: prefix,
                    });
                    let mut cond = FWPM_FILTER_CONDITION0 {
                        fieldKey: FWPM_CONDITION_IP_REMOTE_ADDRESS,
                        matchType: FWP_MATCH_EQUAL,
                        conditionValue: FWP_CONDITION_VALUE0 {
                            r#type: FWP_V6_ADDR_MASK,
                            ..Default::default()
                        },
                    };
                    cond.conditionValue.Anonymous.v6AddrMask = slot;
                    conditions.push(cond);
                }
            }
        }

        if let Some(port) = spec.remote_port {
            match port {
                WfpPortMatch::Exact(p) => {
                    let mut cond = FWPM_FILTER_CONDITION0 {
                        fieldKey: FWPM_CONDITION_IP_REMOTE_PORT,
                        matchType: FWP_MATCH_EQUAL,
                        conditionValue: FWP_CONDITION_VALUE0 {
                            r#type: FWP_UINT16,
                            ..Default::default()
                        },
                    };
                    cond.conditionValue.Anonymous.uint16 = p;
                    conditions.push(cond);
                }
                WfpPortMatch::Range(lo, hi) => {
                    let mut low = FWP_VALUE0 {
                        r#type: FWP_UINT16,
                        ..Default::default()
                    };
                    low.Anonymous.uint16 = lo;
                    let mut high = FWP_VALUE0 {
                        r#type: FWP_UINT16,
                        ..Default::default()
                    };
                    high.Anonymous.uint16 = hi;
                    let slot = port_range.insert(FWP_RANGE0 {
                        valueLow: low,
                        valueHigh: high,
                    });
                    let mut cond = FWPM_FILTER_CONDITION0 {
                        fieldKey: FWPM_CONDITION_IP_REMOTE_PORT,
                        matchType: FWP_MATCH_RANGE,
                        conditionValue: FWP_CONDITION_VALUE0 {
                            r#type: FWP_RANGE_TYPE,
                            ..Default::default()
                        },
                    };
                    cond.conditionValue.Anonymous.rangeValue = slot;
                    conditions.push(cond);
                }
            }
        }

        if let Some(proto) = spec.protocol {
            let mut cond = FWPM_FILTER_CONDITION0 {
                fieldKey: FWPM_CONDITION_IP_PROTOCOL,
                matchType: FWP_MATCH_EQUAL,
                conditionValue: FWP_CONDITION_VALUE0 {
                    r#type: FWP_UINT8,
                    ..Default::default()
                },
            };
            cond.conditionValue.Anonymous.uint8 = proto.ip_proto();
            conditions.push(cond);
        }

        let mut fname = wide(&spec.name);
        // Must outlive `FwpmFilterAdd0`: Windows reads the weight through it.
        let mut full_weight = spec.full_weight();
        let mut weight = FWP_VALUE0 {
            r#type: FWP_UINT64,
            ..Default::default()
        };
        weight.Anonymous.uint64 = &mut full_weight;

        let filter = FWPM_FILTER0 {
            displayData: FWPM_DISPLAY_DATA0 {
                name: PWSTR(fname.as_mut_ptr()),
                description: PWSTR::null(),
            },
            layerKey: match spec.layer {
                WfpLayer::AleAuthConnectV4 => FWPM_LAYER_ALE_AUTH_CONNECT_V4,
                WfpLayer::AleAuthConnectV6 => FWPM_LAYER_ALE_AUTH_CONNECT_V6,
            },
            subLayerKey: self.sublayer,
            weight,
            numFilterConditions: conditions.len() as u32,
            filterCondition: if conditions.is_empty() {
                std::ptr::null_mut()
            } else {
                conditions.as_mut_ptr()
            },
            action: FWPM_ACTION0 {
                r#type: match spec.action {
                    WfpAction::Permit => FWP_ACTION_PERMIT,
                    WfpAction::Block => FWP_ACTION_BLOCK,
                },
                ..Default::default()
            },
            ..Default::default()
        };

        let mut filter_id = 0u64;
        let rc = unsafe { FwpmFilterAdd0(self.handle.0, &filter, None, Some(&mut filter_id)) };
        ensure!(
            rc == ERROR_SUCCESS.0,
            "添加 WFP 筛选器「{}」失败 (code 0x{rc:08X})",
            spec.name
        );
        Ok(Some(filter_id))
    }
}

impl Drop for WfpSession {
    fn drop(&mut self) {
        if !self.handle.0.is_invalid() {
            unsafe {
                let _ = FwpmEngineClose0(self.handle.0);
            }
            self.handle.0 = HANDLE::default();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unique_relay_sublayer_guids_never_collide() {
        assert_ne!(unique_relay_sublayer_guid(), unique_relay_sublayer_guid());
    }

    #[test]
    fn admit_relay_ports_empty_installs_self_udp_v4_and_v6_when_elevated() {
        match WfpSession::admit_relay_ports(&[]) {
            Ok(session) => {
                assert_eq!(
                    session.filter_ids.len(),
                    2,
                    "empty port list must install V4+V6 self-UDP inbound permits"
                );
            }
            Err(err) => {
                eprintln!("skipped: WFP dynamic session unavailable without elevation: {err}");
            }
        }
    }
}
