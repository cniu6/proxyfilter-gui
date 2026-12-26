//! The one "start with the computer" setting: the background service that runs
//! before sign-in, together with the tray program started at sign-in.

use crate::service::ServiceState;
use crate::ui::views::settings::ServiceOp;

/// Which of the two parts are in place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BootStart {
    Off,
    /// The program starts at sign-in, as earlier versions set it up; nothing
    /// runs before that.
    SignInOnly,
    /// The service runs, but no tray appears at sign-in.
    ServiceOnly,
    BeforeSignIn,
}

impl BootStart {
    pub(crate) fn of(sign_in: bool, service: ServiceState) -> Self {
        match (sign_in, installed(service)) {
            (false, false) => Self::Off,
            (true, false) => Self::SignInOnly,
            (false, true) => Self::ServiceOnly,
            (true, true) => Self::BeforeSignIn,
        }
    }
}

/// A service in a state that cannot be read still counts, so that turning the
/// setting off removes it.
pub(crate) fn installed(service: ServiceState) -> bool {
    service != ServiceState::NotInstalled
}

/// What turning the setting on or off still has to do to the service.
pub(crate) fn service_step(on: bool, service: ServiceState) -> Option<ServiceOp> {
    if !on {
        return installed(service).then_some(ServiceOp::Uninstall);
    }
    match service {
        ServiceState::Running | ServiceState::Pending => None,
        _ => Some(ServiceOp::InstallAndStart),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_earlier_sign_in_entry_is_kept_and_named_for_what_it_is() {
        let state = BootStart::of(true, ServiceState::NotInstalled);
        assert_eq!(state, BootStart::SignInOnly);
        assert_eq!(
            BootStart::of(true, ServiceState::Stopped),
            BootStart::BeforeSignIn
        );
        assert_eq!(
            BootStart::of(false, ServiceState::Running),
            BootStart::ServiceOnly
        );
        assert_eq!(
            BootStart::of(false, ServiceState::NotInstalled),
            BootStart::Off
        );
    }

    #[test]
    fn turning_it_on_or_off_changes_the_service_only_when_needed() {
        use ServiceState::*;
        assert_eq!(
            service_step(true, NotInstalled),
            Some(ServiceOp::InstallAndStart)
        );
        assert_eq!(
            service_step(true, Stopped),
            Some(ServiceOp::InstallAndStart)
        );
        assert_eq!(service_step(true, Running), None);
        assert_eq!(service_step(false, NotInstalled), None);
        assert_eq!(service_step(false, Running), Some(ServiceOp::Uninstall));
        assert_eq!(service_step(false, Unknown), Some(ServiceOp::Uninstall));
    }
}
