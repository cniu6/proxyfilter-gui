//! Native Windows Filtering Platform (WFP) Base Filtering Engine (BFE) session.
//!
//! Zero kernel driver required (`fwpuclnt.dll` user-mode RPC -> Windows BFE).
//! Uses `FWPM_SESSION_FLAG_DYNAMIC` so Windows automatically deletes our sublayer
//! and every installed filter if the process exits, crashes, or is killed.

use super::compiler::{WfpAction, WfpCidr, WfpFilterSpec, WfpLayer, WfpPortMatch};
use anyhow::{ensure, Result};
use std::ffi::{c_void, OsStr};
use std::os::windows::ffi::OsStrExt;
use windows::core::{GUID, PCWSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_SUCCESS, HANDLE};
use windows::Win32::NetworkManagement::WindowsFilteringPlatform::{
    FwpmEngineClose0, FwpmEngineOpen0, FwpmFilterAdd0, FwpmFilterDeleteById0, FwpmFreeMemory0,
    FwpmGetAppIdFromFileName0, FwpmSubLayerAdd0, FwpmTransactionAbort0, FwpmTransactionBegin0,
    FwpmTransactionCommit0, FWPM_ACTION0, FWPM_CONDITION_ALE_APP_ID, FWPM_CONDITION_IP_PROTOCOL,
    FWPM_CONDITION_IP_REMOTE_ADDRESS, FWPM_CONDITION_IP_REMOTE_PORT, FWPM_DISPLAY_DATA0,
    FWPM_FILTER0, FWPM_FILTER_CONDITION0, FWPM_LAYER_ALE_AUTH_CONNECT_V4,
    FWPM_LAYER_ALE_AUTH_CONNECT_V6, FWPM_SESSION0, FWPM_SESSION_FLAG_DYNAMIC, FWPM_SUBLAYER0,
    FWP_ACTION_BLOCK, FWP_ACTION_PERMIT, FWP_BYTE_BLOB, FWP_CONDITION_VALUE0, FWP_MATCH_EQUAL,
    FWP_MATCH_RANGE, FWP_RANGE0, FWP_RANGE_TYPE, FWP_UINT16, FWP_UINT64, FWP_UINT8,
    FWP_V4_ADDR_AND_MASK, FWP_V4_ADDR_MASK, FWP_V6_ADDR_AND_MASK, FWP_V6_ADDR_MASK, FWP_VALUE0,
};

const RPC_C_AUTHN_DEFAULT: u32 = 0xFFFF_FFFF;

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

struct AppIdBlob(*mut FWP_BYTE_BLOB);
impl Drop for AppIdBlob {
    fn drop(&mut self) {
        if !self.0.is_null() {
            let mut ptr = self.0.cast::<c_void>();
            unsafe { FwpmFreeMemory0(&mut ptr) };
        }
    }
}

pub(super) struct WfpSession {
    handle: SendHandle,
    filter_ids: Vec<u64>,
}

impl WfpSession {
    /// Open a dynamic BFE session and register ProxyFilterGUI's dedicated sublayer.
    pub fn open() -> Result<Self> {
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
            filter_ids: Vec::new(),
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
            subLayerKey: SUBLAYER_GUID,
            displayData: FWPM_DISPLAY_DATA0 {
                name: PWSTR(sublayer_name.as_mut_ptr()),
                description: PWSTR(sublayer_desc.as_mut_ptr()),
            },
            weight: 0x8000,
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
            let _ = unsafe { FwpmFilterDeleteById0(self.handle.0, id) };
        }

        let mut installed = Vec::with_capacity(specs.len());
        for spec in specs {
            match self.install_one(spec) {
                Ok(Some(id)) => installed.push(id),
                Ok(None) => {}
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
        Ok(self.filter_ids.len())
    }

    fn install_one(&self, spec: &WfpFilterSpec) -> Result<Option<u64>> {
        // Backing storage kept alive until `FwpmFilterAdd0` returns.
        let _app_blob: Option<AppIdBlob>;
        let mut v4_mask: Option<FWP_V4_ADDR_AND_MASK> = None;
        let mut v6_mask: Option<FWP_V6_ADDR_AND_MASK> = None;
        let mut port_range: Option<FWP_RANGE0> = None;
        let mut conditions: Vec<FWPM_FILTER_CONDITION0> = Vec::with_capacity(4);

        if let Some(app_path) = &spec.app_path {
            let wpath = wide(app_path);
            let mut blob_ptr: *mut FWP_BYTE_BLOB = std::ptr::null_mut();
            let rc = unsafe { FwpmGetAppIdFromFileName0(PCWSTR(wpath.as_ptr()), &mut blob_ptr) };
            if rc != ERROR_SUCCESS.0 || blob_ptr.is_null() {
                // Skip non-existent paths instead of aborting the entire rule table.
                return Ok(None);
            }
            let guard = AppIdBlob(blob_ptr);
            let mut cond = FWPM_FILTER_CONDITION0 {
                fieldKey: FWPM_CONDITION_ALE_APP_ID,
                matchType: FWP_MATCH_EQUAL,
                conditionValue: FWP_CONDITION_VALUE0 {
                    r#type: windows::Win32::NetworkManagement::WindowsFilteringPlatform::FWP_BYTE_BLOB_TYPE,
                    ..Default::default()
                },
            };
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
            subLayerKey: SUBLAYER_GUID,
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
