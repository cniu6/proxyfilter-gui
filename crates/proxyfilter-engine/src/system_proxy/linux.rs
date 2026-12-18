use super::super::SystemProxySnapshot;
#[cfg(target_os = "linux")]
use super::*;

pub fn is_kde(current_desktop: Option<&str>, full_session: Option<&str>) -> bool {
    current_desktop.is_some_and(|desktop| {
        desktop
            .split(':')
            .any(|part| part.eq_ignore_ascii_case("KDE"))
    }) || full_session.is_some_and(|value| value.eq_ignore_ascii_case("true"))
}

pub fn read_status<R: CommandRunner>(
    runner: &R,
    desktop: Option<&str>,
    session: Option<&str>,
) -> Result<SystemProxyStatus> {
    if is_kde(desktop, session) {
        kde::read_status(runner)
    } else {
        gnome::read_status(runner)
    }
}

/// Apply only to the backend that supplied the snapshot. A desktop switch
/// between capture and write is rejected instead of restoring the wrong keys.
pub fn apply<R: CommandRunner>(
    runner: &R,
    target: &SystemProxyTarget,
    gnome: Option<&gnome::GnomeProxySnapshot>,
    kde: Option<&kde::KdeProxySnapshot>,
    desktop: Option<&str>,
    session: Option<&str>,
) -> Result<SystemProxySnapshot> {
    if is_kde(desktop, session) {
        ensure!(kde.is_some(), "桌面会话在代理备份后发生变化");
        Ok(SystemProxySnapshot {
            linux_kde: Some(kde::apply(runner, target)?),
            ..Default::default()
        })
    } else {
        ensure!(gnome.is_some(), "桌面会话在代理备份后发生变化");
        Ok(SystemProxySnapshot {
            linux_gnome: Some(gnome::apply(runner, target)?),
            ..Default::default()
        })
    }
}

/// Restore both snapshots when present; ownership is not tied to the live session.
pub fn restore<R: CommandRunner>(
    runner: &R,
    gnome: Option<&gnome::GnomeProxySnapshot>,
    kde: Option<&kde::KdeProxySnapshot>,
) -> Result<()> {
    let mut first_error = None;
    if let Some(kde) = kde {
        if let Err(err) = kde::restore(runner, kde) {
            first_error = Some(err);
        }
    }
    if let Some(gnome) = gnome {
        if let Err(err) = gnome::restore(runner, gnome) {
            if first_error.is_none() {
                first_error = Some(err);
            }
        }
    }
    first_error.map_or(Ok(()), Err)
}
