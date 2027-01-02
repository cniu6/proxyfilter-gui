use super::*;
use reqwest::Url;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    fs,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

const WIN: Target = Target {
    os: "windows",
    arch: "x86_64",
    kind: Kind::Portable,
    rpm: false,
    appimage: false,
};
const DATA: &[u8] = b"verified payload";

fn fixture() -> serde_json::Value {
    let name = WIN.filename("1.10.0").unwrap();
    json!({
        "tag_name": "v1.10.0", "prerelease": false, "draft": false,
        "body": "New release\r\n\u{202e}test", "assets": [{
            "name": name, "state": "uploaded", "size": DATA.len(),
            "digest": format!("sha256:{}", hex(&Sha256::digest(DATA))),
            "browser_download_url": format!("{REPO}/releases/download/v1.10.0/{name}")
        }]
    })
}

fn parse(value: serde_json::Value) -> Result<Check, Fault> {
    release::parse(&serde_json::to_vec(&value).unwrap(), "1.9.1", WIN)
}

fn asset() -> Asset {
    let Check::Available(release) = parse(fixture()).unwrap() else {
        panic!()
    };
    release.asset.unwrap()
}

#[test]
fn official_versions_use_semantic_order_and_untrusted_notes_are_plain_bounded_text() {
    let Check::Available(release) = parse(fixture()).unwrap() else {
        panic!()
    };
    assert_eq!(release.version, "1.10.0");
    assert_eq!(release.notes, "New release\ntest");
    for tag in ["v1.9.1", "1.2.0", "v1.9.1+rebuilt"] {
        let mut data = fixture();
        data["tag_name"] = json!(tag);
        assert!(matches!(parse(data), Ok(Check::Current(_))));
    }
    for key in ["prerelease", "draft"] {
        let mut data = fixture();
        data[key] = json!(true);
        assert!(parse(data).is_err());
    }
    for tag in ["1.10.0-rc.1", "v2/../test", "latest"] {
        let mut data = fixture();
        data["tag_name"] = json!(tag);
        assert!(parse(data).is_err());
    }
}

#[test]
fn short_project_tags_compare_numerically_and_keep_the_published_filename() {
    for (tag, current, newer) in [
        ("v0.01", "0.0.1", false),
        ("0.0.1", "0.01", false),
        ("v0.02", "0.01", true),
        ("0.10", "0.09", true),
        ("v0.09", "0.10", false),
        ("v0.1.0", "0.01", true),
        ("v1.10.0", "0.01", true),
    ] {
        let mut data = fixture();
        let version = tag.trim_start_matches('v');
        let file = WIN.filename(version).unwrap();
        data["tag_name"] = json!(tag);
        data["assets"][0]["name"] = json!(file);
        data["assets"][0]["browser_download_url"] =
            json!(format!("{REPO}/releases/download/{tag}/{file}"));
        match release::parse(&serde_json::to_vec(&data).unwrap(), current, WIN).unwrap() {
            Check::Available(release) => {
                assert!(newer);
                assert_eq!(release.asset.unwrap().name, file);
            }
            Check::Current(shown) => {
                assert!(!newer);
                let same_release = version == current
                    || version
                        .strip_prefix("0.")
                        .and_then(|s| s.parse::<u8>().ok())
                        .map(|n| current == format!("0.0.{n}"))
                        .unwrap_or(false)
                    || current
                        .strip_prefix("0.")
                        .and_then(|s| s.parse::<u8>().ok())
                        .map(|n| version == format!("0.0.{n}"))
                        .unwrap_or(false);
                assert_eq!(shown, if same_release { current } else { version });
            }
            _ => panic!("unexpected result"),
        }
    }
    for tag in ["0.1", "0.001", "0.+1", "0.0a", "0.01-beta", "v0.01/../"] {
        let mut data = fixture();
        data["tag_name"] = json!(tag);
        assert!(matches!(parse(data), Err(Fault::Metadata)));
    }
}

#[test]
fn exact_package_and_architecture_are_required() {
    for (os, arch, portable, installer) in [
        (
            "windows",
            "x86_64",
            "windows-x64-portable.exe",
            "2.0.0-windows-setup.exe",
        ),
        (
            "windows",
            "aarch64",
            "windows-arm64-portable.exe",
            "2.0.0-windows-setup.exe",
        ),
        (
            "linux",
            "aarch64",
            "linux-arm64-portable",
            "linux-arm64.deb",
        ),
        ("macos", "x86_64", "macos-x64-portable", "macos-x64.pkg"),
    ] {
        for (kind, suffix) in [(Kind::Portable, portable), (Kind::Installer, installer)] {
            assert!(Target {
                os,
                arch,
                kind,
                rpm: false,
                appimage: false,
            }
            .filename("2.0.0")
            .unwrap()
            .ends_with(suffix));
        }
    }
    // The Windows 7 build keeps to its own portable file, 32-bit included.
    for (arch, name) in [("x86_64", "x64"), ("x86", "x86")] {
        let portable = Target {
            os: "windows7",
            arch,
            ..WIN
        };
        assert_eq!(
            Target {
                kind: Kind::Portable,
                ..portable
            }
            .filename("2.0.0")
            .unwrap(),
            format!("ProxyFilterGUI-2.0.0-windows7-{name}-web-portable.exe")
        );
        assert_eq!(
            Target {
                kind: Kind::Installer,
                ..portable
            }
            .filename("2.0.0")
            .unwrap(),
            "ProxyFilterGUI-2.0.0-windows-setup.exe"
        );
    }
    let rpm = Target {
        os: "linux",
        arch: "x86_64",
        kind: Kind::Installer,
        rpm: true,
        appimage: false,
    };
    assert_eq!(
        rpm.filename("2.0.0").as_deref(),
        Some("ProxyFilterGUI-2.0.0-linux-x64.rpm")
    );
    // The flag only picks the Linux installer format.
    assert!(Target {
        kind: Kind::Portable,
        ..rpm
    }
    .filename("2.0.0")
    .unwrap()
    .ends_with("linux-x64-portable"));
    assert!(Target { arch: "x86", ..WIN }.filename("2.0.0").is_none());
    // A copy running from an AppImage updates from the AppImage, never the raw binary.
    let image = Target {
        os: "linux",
        arch: "aarch64",
        kind: Kind::Portable,
        rpm: false,
        appimage: true,
    };
    assert_eq!(
        image.filename("2.0.0").as_deref(),
        Some("ProxyFilterGUI-2.0.0-linux-arm64.AppImage")
    );
    assert!(Target {
        kind: Kind::Installer,
        ..image
    }
    .filename("2.0.0")
    .unwrap()
    .ends_with("linux-arm64.deb"));
    let mut data = fixture();
    data["assets"][0]["name"] = json!("other.exe");
    assert!(matches!(
        parse(data),
        Ok(Check::Available(Release { asset: None, .. }))
    ));
}

#[test]
fn missing_ambiguous_or_tampered_assets_cannot_be_installed() {
    for (field, value) in [
        ("digest", json!(null)),
        ("digest", json!("sha256:123")),
        ("size", json!(0)),
        ("size", json!(MAX_ASSET + 1)),
        (
            "browser_download_url",
            json!("https://github.com/other/repo/releases/a.exe"),
        ),
        ("state", json!("open")),
    ] {
        let mut data = fixture();
        data["assets"][0][field] = value;
        assert!(matches!(parse(data), Err(Fault::InvalidAsset)));
    }
    let mut data = fixture();
    let duplicate = data["assets"][0].clone();
    data["assets"].as_array_mut().unwrap().push(duplicate);
    assert!(parse(data).is_err());
}

#[test]
fn proxy_is_a_forward_proxy_only_and_redirects_stay_on_github() {
    for input in ["http://127.0.0.1:7890", "https://proxy.example.org:8443/"] {
        assert!(transport::client(input).is_ok());
    }
    for input in [
        "http://user:secret@example.org",
        "http://example.org/https://github.com/",
        "socks://example.org",
        "bad",
        "http://example.org?secret",
    ] {
        assert!(matches!(transport::client(input), Err(Fault::Proxy)));
    }
    for url in [
        "http://github.com/",
        "https://github.com.evil.test/",
        "https://user@github.com/",
        "https://localhost:444/",
    ] {
        assert!(!transport::allowed_redirect(&Url::parse(url).unwrap()));
    }
    assert!(transport::allowed_redirect(
        &Url::parse("https://release-assets.githubusercontent.com/x?secret=1").unwrap()
    ));
}

#[test]
fn portable_replacement_preserves_old_copy_and_refuses_changed_download() {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("candidate");
    let config = dir.path().join("config.toml");
    fs::write(&exe, b"old").unwrap();
    fs::write(&config, b"unchanged").unwrap();
    let staged = Download {
        dir: tempfile::tempdir().unwrap(),
        asset: asset(),
    };
    fs::write(staged.path(), b"invalid").unwrap();
    assert!(staged.replace(&exe).is_err());
    assert_eq!(fs::read(&exe).unwrap(), b"old");
    fs::write(staged.path(), DATA).unwrap();
    staged.replace(&exe).unwrap();
    assert_eq!(fs::read(&exe).unwrap(), DATA);
    assert_eq!(fs::read(&config).unwrap(), b"unchanged");
    let backup = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.is_dir())
        .unwrap();
    assert_eq!(fs::read(backup.join("candidate")).unwrap(), b"old");

    // The next update keeps only its own rollback copy, and leaves alone a
    // backup folder that somebody put something else into.
    let kept = dir.path().join(".proxyfilter-backup-mine");
    fs::create_dir(&kept).unwrap();
    fs::write(kept.join("candidate"), b"older").unwrap();
    fs::write(kept.join("notes.txt"), b"mine").unwrap();
    staged.replace(&exe).unwrap();
    assert!(!backup.exists());
    assert!(kept.join("notes.txt").exists() && kept.join("candidate").exists());
    let backups = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_dir())
        .count();
    assert_eq!(backups, 2);
}

#[test]
fn absence_requires_a_public_list_with_no_stable_build() {
    for body in [r#"[]"#, r#"[{"draft":false,"prerelease":true}]"#] {
        assert!(matches!(
            transport::no_latest(body.as_bytes()),
            Ok(Check::Unpublished)
        ));
    }
    for body in [
        r#"{}"#,
        r#"[{"prerelease":false,"draft":false}]"#,
        "[null]",
        "bad",
    ] {
        assert!(matches!(
            transport::no_latest(body.as_bytes()),
            Err(Fault::Metadata)
        ));
    }
}

#[tokio::test]
async fn explicit_forward_proxy_receives_only_the_github_tunnel_request() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = String::new();
        BufReader::new(&mut stream)
            .read_line(&mut request)
            .await
            .unwrap();
        stream
            .write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n")
            .await
            .unwrap();
        request
    });
    let check = transport::latest(&proxy, WIN).await;
    assert!(matches!(check, Err(Fault::Network)));
    let line = tokio::time::timeout(std::time::Duration::from_secs(2), server)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(line, "CONNECT api.github.com:443 HTTP/1.1\r\n");
}

#[tokio::test]
async fn streamed_download_reports_bytes_and_rechecks_before_applying() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    for bytes in [
        DATA,
        b"truncated",
        b"verified payload+",
        b"modified payload",
    ] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let _ = stream.read(&mut [0; 2048]).await.unwrap();
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n")
                .await
                .unwrap();
            stream.write_all(bytes).await.unwrap();
        });
        let response = reqwest::Client::builder()
            .no_proxy()
            .build()
            .unwrap()
            .get(format!("http://{addr}/"))
            .send()
            .await
            .unwrap();
        let progress = Transfer::default();
        let result = transport::receive(response, asset(), &progress, None).await;
        if bytes == DATA {
            let download = result.unwrap();
            assert_eq!(progress.received.load(Ordering::Relaxed), DATA.len() as u64);
            assert!(download.verify().is_ok());
            fs::write(download.path(), b"modified payload").unwrap();
            assert!(matches!(download.verify(), Err(Fault::InvalidAsset)));
        } else {
            assert!(matches!(result, Err(Fault::InvalidAsset)));
        }
    }
}

#[test]
fn appimage_update_targets_only_the_image_that_mounted_this_binary() {
    let dir = tempfile::tempdir().unwrap();
    let image = dir.path().join("ProxyFilterGUI.AppImage");
    fs::write(&image, DATA).unwrap();
    let mount = dir.path().join(".mount_ProxyF");
    let exe = mount.join("usr/bin/proxyfilter");
    let some = |p: &std::path::Path| Some(p.as_os_str().to_owned());
    assert_eq!(
        install::appimage_file(&exe, some(&image), some(&mount)),
        Some(image.clone())
    );
    // Missing, relative, unrelated or self-referencing values are ignored.
    for (image_var, mount_var) in [
        (None, some(&mount)),
        (some(&image), None),
        (Some("ProxyFilterGUI.AppImage".into()), some(&mount)),
        (some(&image), some(&dir.path().join("elsewhere"))),
        (some(&mount.join("inner.AppImage")), some(&mount)),
        (some(&dir.path().join("missing.AppImage")), some(&mount)),
        (some(dir.path()), some(&mount)),
    ] {
        assert_eq!(install::appimage_file(&exe, image_var, mount_var), None);
    }
}

#[test]
fn macos_installed_and_system_extension_bundles_never_update_as_raw_portable_binaries() {
    use std::path::Path;
    assert!(install::is_installed_path(
        Path::new("/Applications/ProxyFilterGUI.app/Contents/MacOS/proxyfilter"),
        "macos",
        false,
        false,
    ));
    assert!(install::is_installed_path(
        Path::new("/Applications/ProxyFilter.app/Contents/MacOS/proxyfilter"),
        "macos",
        false,
        false,
    ));
    assert!(install::is_installed_path(
        Path::new("/Users/alice/Downloads/ProxyFilter.app/Contents/MacOS/proxyfilter"),
        "macos",
        false,
        true,
    ));
    assert!(!install::is_installed_path(
        Path::new("/Users/alice/Downloads/ProxyFilterGUI.app/Contents/MacOS/proxyfilter"),
        "macos",
        false,
        false,
    ));
}

#[test]
fn digest_hex_matches_the_published_sha256_form() {
    assert_eq!(
        hex(&Sha256::digest(b"abc")),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn mirror_url_rewriting_handles_standard_mirrors_and_gitclone() {
    let api_url = format!("{}/latest", transport::API_URL_FOR_TEST);
    let asset_url = "https://github.com/cniu6/proxyfilter-gui/releases/download/v1.10.0/app.exe";

    let gh_proxy = match transport::parse_route("https://gh-proxy.com/").unwrap() {
        transport::UpdateRouteSpec::Mirrors(list) => list.into_iter().next().unwrap(),
        other => panic!("expected mirror, got {other:?}"),
    };
    assert_eq!(gh_proxy.prefix, "https://gh-proxy.com");
    assert_eq!(gh_proxy.host, "gh-proxy.com");
    assert!(!gh_proxy.gitclone);
    assert_eq!(
        transport::rewrite_mirror_url(&gh_proxy, asset_url).as_deref(),
        Some("https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v1.10.0/app.exe")
    );
    assert_eq!(
        transport::rewrite_mirror_url(&gh_proxy, &api_url),
        Some(format!("https://gh-proxy.com/{api_url}"))
    );

    let gitclone = match transport::parse_route("https://gitclone.com/").unwrap() {
        transport::UpdateRouteSpec::Mirrors(list) => list.into_iter().next().unwrap(),
        other => panic!("expected mirror, got {other:?}"),
    };
    assert!(gitclone.gitclone);
    assert_eq!(
        transport::rewrite_mirror_url(&gitclone, asset_url).as_deref(),
        Some("https://gitclone.com/github.com/cniu6/proxyfilter-gui/releases/download/v1.10.0/app.exe")
    );
    // gitclone never rewrites api.github.com metadata endpoints.
    assert!(transport::rewrite_mirror_url(&gitclone, &api_url).is_none());

    // Explicit /github.com suffix must not be doubled.
    let gitclone_prefixed =
        match transport::parse_route("https://gitclone.com/github.com/").unwrap() {
            transport::UpdateRouteSpec::Mirrors(list) => list.into_iter().next().unwrap(),
            other => panic!("expected mirror, got {other:?}"),
        };
    assert_eq!(
        transport::rewrite_mirror_url(&gitclone_prefixed, asset_url).as_deref(),
        Some("https://gitclone.com/github.com/cniu6/proxyfilter-gui/releases/download/v1.10.0/app.exe")
    );
}

#[test]
fn route_parsing_distinguishes_auto_direct_proxy_and_mirror_lists() {
    for input in ["", "   ", "auto", "Auto", "AUTO"] {
        assert_eq!(
            transport::parse_route(input).unwrap(),
            transport::UpdateRouteSpec::Auto
        );
    }
    for input in ["direct", "DIRECT", "  Direct "] {
        assert_eq!(
            transport::parse_route(input).unwrap(),
            transport::UpdateRouteSpec::Direct
        );
    }
    for input in [
        "http://127.0.0.1:7890",
        "https://127.0.0.1:7890/",
        "https://proxy.example.org:8443/",
        "https://localhost:7890/",
    ] {
        assert!(matches!(
            transport::parse_route(input),
            Ok(transport::UpdateRouteSpec::ForwardProxy(_))
        ));
    }

    let multi =
        "https://gh-proxy.com/, https://gitclone.com/\nhttps://ghproxy.net/ https://gh-proxy.com";
    let transport::UpdateRouteSpec::Mirrors(mirrors) = transport::parse_route(multi).unwrap()
    else {
        panic!("expected custom mirror list");
    };
    let hosts: Vec<_> = mirrors.iter().map(|m| m.host.as_str()).collect();
    assert_eq!(hosts, vec!["gh-proxy.com", "gitclone.com", "ghproxy.net"]);
    // client() stays forward-proxy/direct only.
    assert!(matches!(
        transport::client("https://gh-proxy.com/"),
        Err(Fault::Proxy)
    ));
}

#[test]
fn unsafe_mirrors_are_rejected_without_weakening_forward_proxy_loopback() {
    for bad in [
        "http://gh-proxy.com/, https://ghproxy.net/",
        "https://user:pass@gh-proxy.com/",
        "https://user@gh-proxy.com/",
        "https://localhost/",
        "https://sub.localhost/",
        "https://localhost./",
        "https://router.local./",
        "https://127.0.0.1/",
        "https://127.0.0.1/prefix",
        "https://127.0.0.1:7890/, https://ghproxy.net/",
        "https://10.0.0.1/",
        "https://172.16.0.1/",
        "https://192.168.1.1/",
        "https://169.254.1.1/",
        "https://100.64.0.1/",
        "https://[::1]/",
        "https://[fe80::1]/",
        "https://[fc00::1]/",
        "https://[::ffff:127.0.0.1]/",
        "https://router.local/",
        "https://service.internal/",
        "https://intranet/",
        "https://gh-proxy.com/?token=1",
        "https://gh-proxy.com/#frag",
        "https://gh-proxy.com/../evil",
    ] {
        assert!(
            matches!(transport::parse_route(bad), Err(Fault::Proxy)),
            "expected rejection for {bad}"
        );
    }
    let too_many = (0..17)
        .map(|i| format!("https://m{i}.example.org/"))
        .collect::<Vec<_>>()
        .join(",");
    assert!(matches!(
        transport::parse_route(&too_many),
        Err(Fault::Proxy)
    ));
}

#[test]
fn version_and_digest_are_never_read_from_a_mirror() {
    for input in [
        "",
        "auto",
        "direct",
        "https://gh-proxy.com/",
        "https://gh-proxy.com/, https://ghproxy.net/",
    ] {
        let spec = transport::parse_route(input).unwrap();
        assert_eq!(
            transport::metadata_candidates(&spec),
            vec![transport::Candidate::Direct],
            "{input}"
        );
    }
    let spec = transport::parse_route("http://127.0.0.1:7890").unwrap();
    let routes: Vec<_> = transport::metadata_candidates(&spec)
        .iter()
        .map(|c| c.route())
        .collect();
    assert_eq!(routes, vec![UpdateRoute::Proxy]);
}

#[test]
fn candidates_respect_mode_gitclone_filter_and_session_winning_route() {
    let api_url = format!("{}/latest", transport::API_URL_FOR_TEST);
    let asset_url = "https://github.com/cniu6/proxyfilter-gui/releases/download/v1.10.0/app.exe";

    let auto_api = transport::candidates_for(&transport::UpdateRouteSpec::Auto, &api_url, None);
    let auto_api_routes: Vec<_> = auto_api.iter().map(transport::Candidate::route).collect();
    assert_eq!(auto_api_routes.first(), Some(&UpdateRoute::Direct));
    assert!(!auto_api_routes.contains(&UpdateRoute::Mirror("gitclone.com".into())));
    assert!(auto_api_routes.contains(&UpdateRoute::Mirror("gh-proxy.com".into())));
    assert!(auto_api_routes.contains(&UpdateRoute::Mirror("gh-proxy.org".into())));
    assert!(auto_api_routes.contains(&UpdateRoute::Mirror("ghproxy.net".into())));
    assert!(auto_api_routes.contains(&UpdateRoute::Mirror("ghfast.top".into())));

    let auto_asset = transport::candidates_for(
        &transport::UpdateRouteSpec::Auto,
        asset_url,
        Some(&UpdateRoute::Mirror("ghproxy.net".into())),
    );
    let auto_asset_routes: Vec<_> = auto_asset.iter().map(transport::Candidate::route).collect();
    assert_eq!(
        auto_asset_routes.first(),
        Some(&UpdateRoute::Mirror("ghproxy.net".into()))
    );
    assert_eq!(auto_asset_routes.get(1), Some(&UpdateRoute::Direct));
    assert!(auto_asset_routes.contains(&UpdateRoute::Mirror("gitclone.com".into())));

    let direct_only =
        transport::candidates_for(&transport::UpdateRouteSpec::Direct, asset_url, None);
    assert_eq!(direct_only, vec![transport::Candidate::Direct]);

    let custom = transport::parse_route("https://gh-proxy.com/, https://ghproxy.net/").unwrap();
    let custom_candidates = transport::candidates_for(
        &custom,
        asset_url,
        Some(&UpdateRoute::Mirror("ghfast.top".into())),
    );
    let custom_routes: Vec<_> = custom_candidates
        .iter()
        .map(transport::Candidate::route)
        .collect();
    // Never silently fall back to Direct or unspecified third-party mirrors.
    assert_eq!(
        custom_routes,
        vec![
            UpdateRoute::Mirror("gh-proxy.com".into()),
            UpdateRoute::Mirror("ghproxy.net".into()),
        ]
    );
}

#[test]
fn mirror_redirects_stay_on_active_mirror_or_official_github_https() {
    for allowed in [
        "https://gh-proxy.com/next",
        "https://github.com/cniu6/proxyfilter-gui/releases/download/v1.0.0/app.exe",
        "https://release-assets.githubusercontent.com/file",
        "https://objects.githubusercontent.com/file",
    ] {
        assert!(
            transport::allowed_mirror_redirect(&Url::parse(allowed).unwrap(), "gh-proxy.com"),
            "expected allowed: {allowed}"
        );
    }
    for blocked in [
        "http://gh-proxy.com/next",
        "https://gh-proxy.com:8443/next",
        "https://user@gh-proxy.com/next",
        "https://gh-proxy.org/next",
        "https://evil.example.org/file",
        "https://github.com.evil.test/file",
        "https://evil-githubusercontent.com/file",
        "https://localhost/file",
    ] {
        assert!(
            !transport::allowed_mirror_redirect(&Url::parse(blocked).unwrap(), "gh-proxy.com"),
            "expected blocked: {blocked}"
        );
    }
}

#[tokio::test]
async fn auto_fallback_tries_next_mirror_and_records_winning_route() {
    let spec = transport::parse_route("https://gh-proxy.com/, https://ghproxy.net/").unwrap();
    let candidates = transport::candidates_for(
        &spec,
        "https://github.com/cniu6/proxyfilter-gui/releases/download/v1.10.0/app.exe",
        None,
    );
    let mut seen = Vec::new();
    let (value, route) = transport::try_candidates(candidates, false, |candidate, _| {
        let route = candidate.route();
        seen.push(route.clone());
        async move {
            match route {
                UpdateRoute::Mirror(ref host) if host == "gh-proxy.com" => Err(Fault::Network),
                UpdateRoute::Mirror(ref host) if host == "ghproxy.net" => Ok("ok"),
                _ => Err(Fault::Metadata),
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(value, "ok");
    assert_eq!(route, UpdateRoute::Mirror("ghproxy.net".into()));
    assert_eq!(
        seen,
        vec![
            UpdateRoute::Mirror("gh-proxy.com".into()),
            UpdateRoute::Mirror("ghproxy.net".into()),
        ]
    );

    // Local storage faults abort immediately instead of retrying other mirrors.
    let mut attempts = 0;
    let err = transport::try_candidates(
        transport::candidates_for(&spec, "https://github.com/a/b", None),
        true,
        |_, _| {
            attempts += 1;
            async { Err::<(), _>(Fault::Storage) }
        },
    )
    .await
    .unwrap_err();
    assert_eq!(err, Fault::Storage);
    assert_eq!(attempts, 1);

    // A tampered mirror response (InvalidAsset) falls back to the next mirror.
    let mut fallback_attempts = 0;
    let (res, winner) = transport::try_candidates(
        transport::candidates_for(&spec, "https://github.com/a/b", None),
        true,
        |candidate, _| {
            fallback_attempts += 1;
            let host = match candidate.route() {
                UpdateRoute::Mirror(h) => h,
                _ => String::new(),
            };
            async move {
                if host == "gh-proxy.com" {
                    Err(Fault::InvalidAsset)
                } else {
                    Ok("verified")
                }
            }
        },
    )
    .await
    .unwrap();
    assert_eq!(res, "verified");
    assert_eq!(winner, UpdateRoute::Mirror("ghproxy.net".into()));
    assert_eq!(fallback_attempts, 2);
}

#[test]
fn a_rate_limit_names_its_end_only_when_github_does() {
    let end = |pairs: &[(&'static str, &str)]| {
        let mut headers = reqwest::header::HeaderMap::new();
        for (name, value) in pairs {
            headers.insert(*name, value.parse().unwrap());
        }
        transport::limit_end(&headers, 1_000)
    };
    let spent = ("x-ratelimit-remaining", "0");
    assert_eq!(end(&[("retry-after", "60")]), Some(1_060));
    assert_eq!(end(&[spent, ("x-ratelimit-reset", "2800")]), Some(2_800));
    // A quota with requests left, a past time and an absurd one say nothing.
    let left = ("x-ratelimit-remaining", "12");
    assert_eq!(end(&[left, ("x-ratelimit-reset", "2800")]), None);
    assert_eq!(end(&[spent, ("x-ratelimit-reset", "999")]), None);
    assert_eq!(end(&[("retry-after", "90000")]), None);
    assert_eq!(end(&[]), None);
}

#[test]
fn ipv6_mirror_redirect_private_ranges_and_case_insensitive_windows_exe() {
    assert!(
        transport::allowed_mirror_redirect(
            &Url::parse("https://[2606:4700::1]/next").unwrap(),
            "2606:4700::1"
        ),
        "IPv6 literal mirror redirect must match bracket-stripped mirror_host"
    );
    for private_or_reserved in [
        "https://0.0.0.1/",
        "https://198.18.0.1/",
        "https://240.0.0.1/",
        "https://[64:ff9b::7f00:1]/",
        "https://[64:ff9b:1::a00:1]/",
        "https://[2002:7f00:1::]/",
        "https://[2001:db8::1]/",
        "https://[fec0::1]/",
    ] {
        assert!(
            matches!(
                transport::parse_route(private_or_reserved),
                Err(Fault::Proxy)
            ),
            "expected private/reserved IP rejection for {private_or_reserved}"
        );
    }
    assert!(install::is_installed_path(
        // Joined, so the file name also splits off on the hosts that run this test.
        &std::path::Path::new("ProxyFilterGUI").join("ProxyFilter.EXE"),
        "windows",
        true,
        false,
    ));
    // DNS rebinding guard: any private/loopback IP in a mirror DNS answer rejects the resolution.
    assert!(transport::filter_public_mirror_addrs([
        "1.1.1.1:443".parse().unwrap(),
        "127.0.0.1:443".parse().unwrap(),
    ])
    .is_err());
    assert_eq!(
        transport::filter_public_mirror_addrs(["1.1.1.1:443".parse().unwrap()])
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn a_route_that_barely_delivers_is_dropped_only_when_another_is_left() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    for fallback in [true, false] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let _ = stream.read(&mut [0; 2048]).await.unwrap();
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nv")
                .await
                .unwrap();
            // A stall longer than the window, then the rest.
            tokio::time::sleep(Duration::from_millis(2300)).await;
            let _ = stream.write_all(&DATA[1..]).await;
        });
        let response = reqwest::Client::builder()
            .no_proxy()
            .build()
            .unwrap()
            .get(format!("http://{addr}/"))
            .send()
            .await
            .unwrap();
        let tripped = AtomicBool::new(false);
        let floor = fallback.then(|| transport::SpeedFloor {
            bytes: 8,
            window: Duration::from_secs(1),
            tripped: &tripped,
        });
        let progress = Transfer::default();
        let result = transport::receive(response, asset(), &progress, floor).await;
        if fallback {
            assert!(matches!(result, Err(Fault::Network)));
        } else {
            assert!(result.is_ok());
        }
        assert_eq!(tripped.load(Ordering::Relaxed), fallback);
    }
}

#[test]
fn a_kept_package_is_reused_only_while_it_still_matches() {
    let data = tempfile::tempdir().unwrap();
    let asset = asset();
    assert!(cache::reuse(data.path(), &asset).is_none());

    let staged = Download::stage(asset.clone()).unwrap();
    fs::write(staged.path(), DATA).unwrap();
    cache::keep(data.path(), &staged).unwrap();
    drop(staged);

    let again = cache::reuse(data.path(), &asset).expect("kept");
    assert!(again.verify().is_ok());
    // It is installed from a directory of its own, not from the kept file.
    let kept = data.path().join("updates").join(&asset.name);
    assert_ne!(again.path(), kept);

    // Same size, other bytes: removed, and downloaded again.
    fs::write(&kept, b"modified payload").unwrap();
    assert!(cache::reuse(data.path(), &asset).is_none());
    assert!(!kept.exists());

    // Clearing leaves files that are not packages alone.
    fs::write(&kept, DATA).unwrap();
    let other = data.path().join("updates").join("notes.txt");
    fs::write(&other, b"mine").unwrap();
    cache::clear(data.path());
    assert!(!kept.exists() && other.exists());
}

#[test]
fn the_next_copy_is_told_what_was_running() {
    let restart = Restart {
        engine_running: true,
        data_dir: Some("C:\\My Data".into()),
    };
    assert_eq!(
        restart.installer_flags(42, true),
        "/UPDATE /WAITPID=42 /ADMIN /ENGINE /DATADIR=\"C:\\My Data\""
    );
    let args: Vec<_> = restart.arguments(42);
    assert_eq!(
        args,
        [
            "--after-update",
            "42",
            "--auto-activate",
            "engine:start",
            "--data-dir",
            "C:\\My Data"
        ]
    );
    let quiet = Restart::default();
    assert_eq!(quiet.installer_flags(7, false), "/UPDATE /WAITPID=7");
    assert_eq!(quiet.arguments(7), ["--after-update", "7"]);
}
