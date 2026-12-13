//! Bind a confirmation to the listener state and exact edit the user reviewed.
use crate::core::AppCommand;
use crate::ui::gate::{Edit, Frame};
use anyhow::{ensure, Result};
use proxyfiter_core::{AppConfig, EngineMode};
use proxyfiter_engine::EngineStatus;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct View {
    pub frame: Frame,
    pub mode: EngineMode,
    pub granted: bool,
    pub status: EngineStatus,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Action {
    Start,
    Stop,
    Mixed,
    Pac,
    Rebind(Edit),
}

#[derive(Clone, PartialEq, Eq)]
pub(in crate::ui) struct Review {
    pub(super) source: View,
    pub(super) action: Action,
}

impl View {
    pub(super) fn needs_consent(self) -> bool {
        self.mode == EngineMode::SystemProxyPac && !self.granted
    }

    pub(super) fn control(self) -> Option<Action> {
        if self.needs_consent() {
            return None;
        }
        match self.status {
            EngineStatus::Running => Some(Action::Stop),
            EngineStatus::Stopped | EngineStatus::Degraded => Some(Action::Start),
            EngineStatus::StubReady => None,
        }
    }
}

impl Review {
    /// The expiration check includes the operation epoch: Stop and Start do
    /// not advance the profile revision. Rebinding also compares the raw edit.
    pub(super) fn matches(&self, current: View, edit: Option<&Edit>) -> bool {
        self.source == current && self.action.unchanged(edit)
    }
}

impl Action {
    pub(super) fn unchanged(&self, edit: Option<&Edit>) -> bool {
        match self {
            Self::Rebind(checked) => Some(checked) == edit,
            _ => true,
        }
    }

    pub(super) fn requires_confirmation(&self) -> bool {
        matches!(self, Self::Stop | Self::Pac | Self::Rebind(_))
    }

    pub(super) fn warning(&self) -> Option<String> {
        match self {
            Self::Stop => Some("停止监听将断开当前连接。".into()),
            Self::Pac => Some("允许监听时在当前回环端口提供 PAC 地址？请手动配置支持 SOCKS5 PAC 的客户端，不会更改系统代理。".into()),
            Self::Rebind(edit) => Some(format!("切换到 {}，运行中的连接可能断开。", edit.raw.trim())),
            _ => None,
        }
    }

    pub(super) fn success(&self) -> &'static str {
        match self {
            Self::Start => "已启动监听",
            Self::Stop => "已停止监听",
            Self::Mixed => "已切换到 Mixed",
            Self::Pac => "已允许手动 PAC，监听运行时可复制地址。",
            Self::Rebind(_) => "监听配置已保存",
        }
    }

    pub(super) fn command(
        &self,
        revision: u64,
        snapshot: impl FnOnce() -> (u64, AppConfig),
    ) -> Result<AppCommand> {
        Ok(match self {
            Self::Start => AppCommand::Start,
            Self::Stop => AppCommand::Stop,
            Self::Mixed => AppCommand::Switch(EngineMode::MixedInbound),
            Self::Pac => AppCommand::Switch(EngineMode::SystemProxyPac),
            Self::Rebind(edit) => {
                let (current, mut cfg) = snapshot();
                ensure!(current == revision, "配置已变化，请重新检查地址");
                cfg.mixed_listen_addr = edit.raw.trim().to_owned();
                AppCommand::Apply(Box::new(cfg))
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, AppCommand, AppConfig, Edit, EngineMode, EngineStatus, Review, View};
    use crate::ui::gate::Gate;

    fn view() -> View {
        View {
            frame: Gate::default().frame(3),
            status: EngineStatus::Running,
            mode: EngineMode::MixedInbound,
            granted: false,
        }
    }

    #[test]
    fn stop_and_pac_confirmations_expire_before_a_same_version_replay() {
        let source = view();
        assert!(matches!(source.control(), Some(Action::Stop)));
        let mut gate = Gate::default();
        gate.invalidate();
        for action in [Action::Stop, Action::Pac] {
            let check = Review { source, action };
            assert!(check.action.requires_confirmation() && check.action.warning().is_some());
            assert!(check.matches(source, None));
            assert!(!check.matches(
                View {
                    frame: gate.frame(3),
                    ..source
                },
                None
            ));
            assert!(!check.matches(
                View {
                    status: EngineStatus::Stopped,
                    ..source
                },
                None
            ));
            assert!(!check.matches(
                View {
                    frame: Gate::default().frame(4),
                    ..source
                },
                None
            ));
        }
    }

    #[test]
    fn stopping_and_then_authorizing_pac_is_not_a_request_to_start() {
        let stopped = View {
            status: EngineStatus::Stopped,
            ..view()
        };
        let consent = View {
            mode: EngineMode::SystemProxyPac,
            ..stopped
        };
        assert!(consent.control().is_none());
        assert!(matches!(
            Action::Pac.command(3, || panic!()).unwrap(),
            AppCommand::Switch(EngineMode::SystemProxyPac)
        ));
        assert!(Action::Pac.success().contains("监听运行时"));
        let authorized = View {
            granted: true,
            ..consent
        };
        assert!(matches!(authorized.control(), Some(Action::Start)));
        assert!(View {
            status: EngineStatus::StubReady,
            ..authorized
        }
        .control()
        .is_none());
        assert!(matches!(
            Action::Mixed.command(3, || panic!()).unwrap(),
            AppCommand::Switch(EngineMode::MixedInbound)
        ));
    }

    #[test]
    fn rebind_requires_the_exact_checked_edit_and_version_and_keeps_input_on_error() {
        let edit = Edit {
            field: 1,
            generation: 7,
            raw: " 127.0.0.1:42123 ".into(),
        };
        let review = Review {
            source: view(),
            action: Action::Rebind(edit.clone()),
        };
        assert!(review.action.requires_confirmation());
        assert!(review.matches(view(), Some(&edit)));
        // None also represents uncommitted IME composition.
        assert!(!review.matches(view(), None));
        for changed in [
            Edit {
                generation: 8,
                ..edit.clone()
            },
            Edit {
                field: 2,
                ..edit.clone()
            },
            Edit {
                raw: edit.raw.trim().into(),
                ..edit.clone()
            },
        ] {
            assert!(!review.matches(view(), Some(&changed)));
        }
        assert!(review
            .action
            .command(3, || (4, AppConfig::default()))
            .is_err());
        assert!(review.matches(view(), Some(&edit)));
        let AppCommand::Apply(cfg) = review
            .action
            .command(3, || (3, AppConfig::default()))
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(cfg.mixed_listen_addr, edit.raw.trim());
        assert_eq!(edit.raw, " 127.0.0.1:42123 ");
    }
}
