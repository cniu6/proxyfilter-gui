//! The categories of the rail: each names itself and builds its own cards, and
//! only the one on screen is built.
use super::rail::{Row, Section};
#[cfg(not(target_arch = "wasm32"))]
use super::rule_data;
use super::{cli, diag, encryption, look, migrate, start, web, window};
use crate::i18n::{batch_io as transfer_tr, desk, encryption as lock_tr, settings as tr};
use crate::ui::ProxyFilterApp;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::Context;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(in crate::ui) enum Group {
    #[default]
    Look,
    Window,
    Start,
    Web,
    /// The web console has no download of its own yet.
    #[cfg(not(target_arch = "wasm32"))]
    RuleData,
    Security,
    Transfer,
    Cli,
    Diagnostics,
}

impl Group {
    /// In the order of the rail.
    pub(super) const ALL: &'static [Self] = &[
        Self::Look,
        Self::Window,
        Self::Start,
        Self::Web,
        #[cfg(not(target_arch = "wasm32"))]
        Self::RuleData,
        Self::Security,
        Self::Transfer,
        Self::Cli,
        Self::Diagnostics,
    ];

    pub(super) fn icon(self) -> AssetIcon {
        match self {
            Self::Look => AssetIcon::Palette,
            Self::Window => AssetIcon::Keyboard,
            Self::Start => AssetIcon::Power,
            Self::Web => AssetIcon::Globe,
            #[cfg(not(target_arch = "wasm32"))]
            Self::RuleData => AssetIcon::Layers,
            Self::Security => AssetIcon::KeyRound,
            Self::Transfer => AssetIcon::FolderOpen,
            Self::Cli => AssetIcon::SquareTerminal,
            Self::Diagnostics => AssetIcon::Shield,
        }
    }

    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Look => desk::set_look(),
            Self::Window => desk::set_keys(),
            Self::Start => desk::set_start(),
            Self::Web => crate::i18n::web::section(),
            #[cfg(not(target_arch = "wasm32"))]
            Self::RuleData => crate::i18n::rule_data::section(),
            Self::Security => desk::set_security(),
            Self::Transfer => transfer_tr::all_section(),
            Self::Cli => tr::cli_section(),
            Self::Diagnostics => desk::set_diag(),
        }
    }

    fn rows(self, app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Vec<Row> {
        match self {
            Self::Look => look::rows(app, cx),
            Self::Window => window::rows(app, cx),
            Self::Start => start::rows(app, cx),
            Self::Web => web::rows(app, cx),
            #[cfg(not(target_arch = "wasm32"))]
            Self::RuleData => rule_data::rows(app, cx),
            Self::Security => vec![Row::new(
                lock_tr::section_title(),
                "",
                encryption::row(app, cx),
            )],
            Self::Transfer => vec![Row::new(
                transfer_tr::all_title(),
                transfer_tr::all_summary(),
                migrate::row(app, cx),
            )],
            Self::Cli => vec![
                Row::new(tr::cli_title(), tr::cli_summary(), cli::row(app, cx))
                    .with_keywords(tr::cli_section()),
            ],
            Self::Diagnostics => diag::rows(app, cx),
        }
    }

    pub(super) fn section(self, app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Section {
        Section::new(self, self.rows(app, cx))
    }
}
