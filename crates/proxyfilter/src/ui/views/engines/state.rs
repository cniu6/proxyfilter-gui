//! Bind a confirmation to the listener state and exact edit the user reviewed.
use crate::core::AppCommand;
use crate::i18n::engines as tr;
use crate::problem::Problem;
use crate::ui::gate::{Edit, Frame};
use anyhow::{ensure, Result};
use proxyfilter_core::{AppConfig, EngineMode};
use proxyfilter_engine::EngineStatus;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct View {
    pub frame: Frame,
    pub mode: EngineMode,
    pub status: EngineStatus,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Action {
    Start,
    Stop,
    Mixed,
    Switch(EngineMode),
    Rebind(Edit),
}

#[derive(Clone, PartialEq, Eq)]
pub(in crate::ui) struct Review {
    pub(super) source: View,
    pub(super) action: Action,
}

impl View {
    pub(super) fn control(self) -> Option<Action> {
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
        self.warning().is_some()
    }

    pub(super) fn warning(&self) -> Option<String> {
        match self {
            Self::Stop => Some(tr::stop_warning().into()),
            Self::Rebind(edit) => Some(tr::rebind_warning(edit.raw.trim())),
            Self::Switch(
                EngineMode::Tun
                | EngineMode::DirectNic
                | EngineMode::WfpFirewall
                | EngineMode::WinDivert
                | EngineMode::NftRedirect
                | EngineMode::EbpfRedirect,
            ) => Some(tr::switch_elevated_warning().into()),
            Self::Switch(EngineMode::NdisFilter) => Some(tr::switch_ndis_warning().into()),
            Self::Switch(EngineMode::ProcessHook) => {
                Some(if super::platform::HostOs::current().is_linux() {
                    tr::switch_inject_linux_warning().into()
                } else {
                    tr::switch_inject_warning().into()
                })
            }
            Self::Switch(EngineMode::Gateway) => Some(tr::switch_gateway_warning().into()),
            // Built and unit-tested, but not yet run on a real machine of that system.
            Self::Switch(
                EngineMode::PfRedirect
                | EngineMode::NetworkExtension
                | EngineMode::WfpCalloutRedirect,
            ) => Some(tr::switch_experimental_warning().into()),
            _ => None,
        }
    }

    pub(super) fn success(&self) -> &'static str {
        match self {
            Self::Start => tr::started(),
            Self::Stop => tr::stopped(),
            Self::Mixed => tr::switched(),
            Self::Switch(_) => tr::switched_engine(),
            Self::Rebind(_) => tr::saved(),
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
            Self::Switch(mode) => AppCommand::Switch(*mode),
            Self::Rebind(edit) => {
                let (current, mut cfg) = snapshot();
                ensure!(
                    current == revision,
                    Problem::new(tr::config_changed, "PF4003")
                );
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
        }
    }

    #[test]
    fn stop_confirmation_expires_before_a_same_version_replay() {
        let source = view();
        assert!(matches!(source.control(), Some(Action::Stop)));
        let mut gate = Gate::default();
        gate.invalidate();
        let check = Review {
            source,
            action: Action::Stop,
        };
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

    #[test]
    fn every_system_engine_switch_has_a_review_and_a_warning() {
        for mode in [
            EngineMode::DirectNic,
            EngineMode::Tun,
            EngineMode::NftRedirect,
            EngineMode::EbpfRedirect,
            EngineMode::PfRedirect,
            EngineMode::NetworkExtension,
            EngineMode::WinDivert,
            EngineMode::WfpFirewall,
            EngineMode::WfpCalloutRedirect,
            EngineMode::ProcessHook,
            EngineMode::NdisFilter,
            EngineMode::Gateway,
        ] {
            let action = Action::Switch(mode);
            assert!(
                action.requires_confirmation() && action.warning().is_some(),
                "{mode:?}"
            );
        }
    }

    #[test]
    fn control_reflects_engine_status_and_switch_commands() {
        let stopped = View {
            status: EngineStatus::Stopped,
            ..view()
        };
        assert!(matches!(stopped.control(), Some(Action::Start)));
        assert!(View {
            status: EngineStatus::StubReady,
            ..stopped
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
