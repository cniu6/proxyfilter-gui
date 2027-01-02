//! macOS keeps proxy settings per network service, and services come and go (a
//! cable, a VPN, a tethered phone). Ownership is therefore judged service by
//! service: a changed list alone must not strand our proxy on the others.

use super::ownership::Plan;
use super::unix::macos::ServiceProxySnapshot as Service;

fn find<'a>(list: &'a [Service], name: &str) -> Option<&'a Service> {
    list.iter().find(|service| service.service == name)
}

/// Whether a service that is still there no longer shows what we wrote.
pub(super) fn changed(written: &[Service], current: &[Service]) -> bool {
    written
        .iter()
        .any(|w| find(current, &w.service).is_some_and(|c| c != w))
}

/// Add services that appeared after the first write to the backup.
pub(super) fn adopt(original: &mut Vec<Service>, before: &[Service]) {
    for service in before {
        if find(original, &service.service).is_none() {
            original.push(service.clone());
        }
    }
    original.sort_by(|a, b| a.service.cmp(&b.service));
}

/// Restore only services that are still there and still show our write.
pub(super) fn plan(
    original: &[Service],
    written: Option<&[Service]>,
    current: &[Service],
) -> Plan<Vec<Service>> {
    let pending: Vec<&Service> = original
        .iter()
        .filter(|o| find(current, &o.service).is_some_and(|c| c != *o))
        .collect();
    if pending.is_empty() {
        return Plan::Nothing;
    }
    let Some(written) = written else {
        return Plan::Unknown;
    };
    let ours: Vec<Service> = pending
        .into_iter()
        .filter(|o| find(written, &o.service).is_some_and(|w| find(current, &o.service) == Some(w)))
        .cloned()
        .collect();
    if ours.is_empty() {
        Plan::Foreign
    } else {
        Plan::Restore(ours)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service(name: &str, server: &str) -> Service {
        Service {
            service: name.into(),
            web_server: server.into(),
            ..Default::default()
        }
    }

    fn list(items: &[(&str, &str)]) -> Vec<Service> {
        items.iter().map(|(n, s)| service(n, s)).collect()
    }

    #[test]
    fn a_new_or_removed_service_does_not_give_up_the_others() {
        let original = list(&[("USB", "old"), ("Wi-Fi", "old")]);
        let written = list(&[("USB", "ours"), ("Wi-Fi", "ours")]);
        for current in [
            list(&[("USB", "ours"), ("VPN", ""), ("Wi-Fi", "ours")]),
            list(&[("Wi-Fi", "ours")]),
        ] {
            assert!(!changed(&written, &current));
            let Plan::Restore(ours) = plan(&original, Some(&written), &current) else {
                panic!("our proxy was left behind: {current:?}");
            };
            assert!(ours.iter().any(|s| s == &service("Wi-Fi", "old")));
            assert!(ours.iter().all(|s| find(&current, &s.service).is_some()));
        }
    }

    #[test]
    fn a_service_changed_by_others_is_left_alone() {
        let original = list(&[("USB", "old"), ("Wi-Fi", "old")]);
        let written = list(&[("USB", "ours"), ("Wi-Fi", "ours")]);
        let current = list(&[("USB", "ours"), ("Wi-Fi", "theirs")]);
        assert!(changed(&written, &current));
        let Plan::Restore(ours) = plan(&original, Some(&written), &current) else {
            panic!("nothing restored");
        };
        assert_eq!(ours, list(&[("USB", "old")]));
        let theirs = list(&[("Wi-Fi", "theirs")]);
        assert!(matches!(
            plan(&original, Some(&written), &theirs),
            Plan::Foreign
        ));
        assert!(matches!(plan(&original, None, &theirs), Plan::Unknown));
        assert!(matches!(
            plan(&original, Some(&written), &original),
            Plan::Nothing
        ));
    }

    #[test]
    fn services_found_later_join_the_backup_once() {
        let mut original = list(&[("Wi-Fi", "old")]);
        adopt(
            &mut original,
            &list(&[("VPN", "theirs"), ("Wi-Fi", "ours")]),
        );
        assert_eq!(original, list(&[("VPN", "theirs"), ("Wi-Fi", "old")]));
    }
}
