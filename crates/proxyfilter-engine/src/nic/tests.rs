use super::*;

#[tokio::test]
async fn missing_adapter_never_returns_a_socket() {
    let target = "127.0.0.1:9".parse().unwrap();
    for id in ["", "nic-eth0", "if-1", "missing-adapter"] {
        let tcp = TcpSocket::new_v4().unwrap();
        assert!(bind_tcp_interface(&tcp, target, id).await.is_err());
        assert!(bind_udp_interface(target, id).await.is_err());
    }
}

#[tokio::test]
async fn missing_adapter_respects_block_vs_fallback_direct_policy() {
    let target = "127.0.0.1:9".parse().unwrap();
    let tcp_block = TcpSocket::new_v4().unwrap();
    assert!(bind_tcp_interface_or_fallback(
        &tcp_block,
        target,
        "missing-nic",
        NicMissingPolicy::Block
    )
    .await
    .is_err());
    assert!(
        bind_udp_interface_or_fallback(target, "missing-nic", NicMissingPolicy::Block)
            .await
            .is_err()
    );

    let tcp_fallback = TcpSocket::new_v4().unwrap();
    assert!(!bind_tcp_interface_or_fallback(
        &tcp_fallback,
        target,
        "missing-nic",
        NicMissingPolicy::FallbackDirect
    )
    .await
    .unwrap());
    let (_udp_sock, bound) =
        bind_udp_interface_or_fallback(target, "missing-nic", NicMissingPolicy::FallbackDirect)
            .await
            .unwrap();
    assert!(!bound);
}

#[cfg(not(any(windows, unix)))]
#[test]
fn unavailable_is_distinct_from_success() {
    assert!(try_list_system_interfaces().is_err());
    assert!(list_system_interfaces().is_empty());
}

#[cfg(unix)]
#[test]
fn unix_lists_real_adapters_including_loopback() {
    let adapters = try_list_system_interfaces().unwrap();
    assert!(adapters
        .iter()
        .any(|adapter| adapter.ipv4.iter().any(|ip| ip == "127.0.0.1")));
    assert_eq!(list_system_interfaces().len(), adapters.len());
}

#[cfg(windows)]
async fn local_exchange(bind: &str) {
    use std::time::Duration;
    use tokio::net::TcpListener;
    use tokio::time::timeout;

    let listen = bind.parse::<SocketAddr>().unwrap();
    let adapters = try_list_system_interfaces().unwrap();
    let id = &adapters
        .iter()
        .find(|adapter| {
            adapter.is_up
                && adapter
                    .ipv4
                    .iter()
                    .chain(&adapter.ipv6)
                    .any(|s| s == &listen.ip().to_string())
        })
        .expect("Windows loopback adapter")
        .id;
    timeout(Duration::from_secs(5), async {
        let listener = TcpListener::bind(listen).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let tcp = if addr.is_ipv4() {
            TcpSocket::new_v4()
        } else {
            TcpSocket::new_v6()
        }
        .unwrap();
        bind_tcp_interface(&tcp, addr, id).await.unwrap();
        assert_eq!(tcp.local_addr().unwrap().ip(), listen.ip());
        let stream = tcp.connect(addr).await.unwrap();
        let (_server, peer) = listener.accept().await.unwrap();
        assert_eq!(peer, stream.local_addr().unwrap());

        let receiver = UdpSocket::bind(listen).await.unwrap();
        let target = receiver.local_addr().unwrap();
        let udp = bind_udp_interface(target, id).await.unwrap();
        assert_eq!(udp.local_addr().unwrap().ip(), listen.ip());
        udp.send_to(b"pin", target).await.unwrap();
        let mut payload = [0; 3];
        let (_, peer) = receiver.recv_from(&mut payload).await.unwrap();
        assert_eq!(&payload, b"pin");
        assert_eq!(udp.local_addr().unwrap(), peer);
        // Selection must reject an incompatible source without sending a packet.
        assert!(bind_udp_interface("192.0.2.1:9".parse().unwrap(), id)
            .await
            .is_err());
        // Even with FallbackDirect, an UP adapter with no matching source scope/family
        // must return NicFamilyMismatch instead of silently failing open to default egress.
        let mismatch_err = bind_udp_interface_or_fallback(
            "192.0.2.1:9".parse().unwrap(),
            id,
            NicMissingPolicy::FallbackDirect,
        )
        .await
        .expect_err("UP adapter scope/family mismatch must not fail open");
        assert!(mismatch_err.is::<NicFamilyMismatch>());
    })
    .await
    .expect("loopback timeout");
}

#[cfg(windows)]
#[tokio::test]
async fn bind_real_tcp_and_udp_v4() {
    local_exchange("127.0.0.1:0").await;
}

#[cfg(windows)]
#[tokio::test]
async fn bind_real_tcp_and_udp_v6_when_available() {
    if std::net::TcpListener::bind("[::1]:0").is_ok() {
        local_exchange("[::1]:0").await;
    }
}

#[tokio::test]
async fn windows_adapter_ids_fall_back_off_windows_even_when_fail_closed() {
    let guid = "{FFF4C3DC-7FD4-4931-AAEB-83B8107F9054}";
    assert_eq!(is_foreign_adapter_id(guid), !cfg!(windows));
    assert!(!is_foreign_adapter_id("wlan0"));
    assert!(!is_foreign_adapter_id("{not-a-guid}"));
    let target = "127.0.0.1:9".parse().unwrap();
    let tcp = TcpSocket::new_v4().unwrap();
    let fell_back = bind_tcp_interface_or_fallback(&tcp, target, guid, NicMissingPolicy::Block)
        .await
        .map(|pinned| !pinned);
    let udp = bind_udp_interface_or_fallback(target, guid, NicMissingPolicy::Block)
        .await
        .map(|(_, pinned)| !pinned);
    if cfg!(windows) {
        assert!(fell_back.is_err() && udp.is_err());
    } else {
        assert!(fell_back.unwrap() && udp.unwrap());
    }
}

#[tokio::test]
async fn empty_nic_sets_are_not_foreign_and_fail_closed_under_block_policy() {
    for empty in [
        "",
        "   ",
        "failover/",
        "balance/",
        "random/",
        "failover/ / ",
    ] {
        assert!(
            !is_foreign_adapter_id(empty),
            "empty NIC spec {empty:?} must never be classified as a foreign Windows GUID"
        );
        let target = "127.0.0.1:9".parse().unwrap();
        let tcp = TcpSocket::new_v4().unwrap();
        assert!(
            bind_tcp_interface_or_fallback(&tcp, target, empty, NicMissingPolicy::Block)
                .await
                .is_err(),
            "TCP bind must fail closed for {empty:?} under Block policy"
        );
        assert!(
            bind_udp_interface_or_fallback(target, empty, NicMissingPolicy::Block)
                .await
                .is_err(),
            "UDP bind must fail closed for {empty:?} under Block policy"
        );
        assert!(
            connect_tcp_interface(
                target,
                empty,
                NicMissingPolicy::Block,
                MEMBER_TIMEOUT,
                |_, _| Ok(()),
            )
            .await
            .is_err(),
            "connect_tcp_interface must fail closed for {empty:?} under Block policy"
        );
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_set_uses_the_member_that_exists() {
    let target = "127.0.0.1:9".parse().unwrap();
    for set in ["failover/missing-nic/lo", "balance/missing-nic/lo"] {
        assert_eq!(resolve_interface(target, set).await, "lo");
        let udp = bind_udp_interface(target, set).await.unwrap();
        assert!(udp.local_addr().unwrap().ip().is_loopback());
        let tcp = TcpSocket::new_v4().unwrap();
        bind_tcp_interface(&tcp, target, set).await.unwrap();
    }
    // With no member present the value is kept and the rule's policy applies.
    let gone = "failover/missing-a/missing-b";
    assert_eq!(resolve_interface(target, gone).await, gone);
    let (_udp, bound) =
        bind_udp_interface_or_fallback(target, gone, NicMissingPolicy::FallbackDirect)
            .await
            .unwrap();
    assert!(!bound);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_set_connects_by_the_adapter_that_gets_through() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = listener.local_addr().unwrap();
    // An outside adapter cannot reach loopback, so the connection has to move on.
    let outside = try_list_system_interfaces()
        .unwrap()
        .into_iter()
        .find(|a| a.is_up && a.name != "lo" && !a.ipv4.is_empty())
        .map_or_else(|| "missing-nic".to_owned(), |a| a.id);
    let set = format!("failover/{outside}/lo");
    let stream = connect_tcp_interface(
        target,
        &set,
        NicMissingPolicy::Block,
        MEMBER_TIMEOUT,
        |_, _| Ok(()),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(stream.local_addr().unwrap().ip().is_loopback());
    let gone = "failover/missing-a/missing-b";
    assert!(connect_tcp_interface(
        target,
        gone,
        NicMissingPolicy::Block,
        MEMBER_TIMEOUT,
        |_, _| Ok(())
    )
    .await
    .is_err());
    let fallback = connect_tcp_interface(
        target,
        gone,
        NicMissingPolicy::FallbackDirect,
        MEMBER_TIMEOUT,
        |_, bound| {
            anyhow::ensure!(!bound);
            Ok(())
        },
    );
    assert!(fallback.await.unwrap().is_ok());
}

#[test]
fn link_local_only_adapter_is_offline_while_other_family_stays_mismatch() {
    assert!(!has_non_link_local_addr(&[], &[]));
    assert!(!has_non_link_local_addr(
        &["169.254.12.34".into()],
        &["fe80::1".into()]
    ));
    assert!(has_non_link_local_addr(&["127.0.0.1".into()], &[]));
    assert!(has_non_link_local_addr(&[], &["2001:db8::1".into()]));

    let dropped_ip = missing_source_error(false);
    assert!(dropped_ip.is::<NicMissingOrOffline>());
    assert!(may_fall_back(
        "nic-a",
        NicMissingPolicy::FallbackDirect,
        &dropped_ip
    ));
    assert!(!may_fall_back(
        "nic-a",
        NicMissingPolicy::Block,
        &dropped_ip
    ));

    let v6_only = missing_source_error(true);
    assert!(v6_only.is::<NicFamilyMismatch>());
    assert!(!may_fall_back(
        "nic-a",
        NicMissingPolicy::FallbackDirect,
        &v6_only
    ));
}
