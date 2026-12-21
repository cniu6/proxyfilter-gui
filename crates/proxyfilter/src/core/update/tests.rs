use super::*;
use reqwest::Url;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{fs, sync::atomic::Ordering};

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
            "2.0.0-windows-x64-setup.exe",
        ),
        (
            "windows",
            "aarch64",
            "windows-arm64-portable.exe",
            "2.0.0-windows-arm64-setup.exe",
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
        let progress = AtomicU64::new(0);
        let result = transport::receive(response, asset(), &progress).await;
        if bytes == DATA {
            let download = result.unwrap();
            assert_eq!(progress.load(Ordering::Relaxed), DATA.len() as u64);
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
