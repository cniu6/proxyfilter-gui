<div align="center">

<img src="../../crates/proxyfilter/resources/icons/logo-128.png" width="88" height="88" alt="ProxyFilterGUI" />

# ProxyFilterGUI

### アプリごとに通信の出口を決める

アプリ・ドメイン・IP で振り分けるデスクトッププロキシクライアント · Windows / Linux / macOS · Rust ネイティブ · 既定ではプロセス注入なし

[![Platform](https://img.shields.io/badge/Windows%20%7C%20Linux%20%7C%20macOS-0078d4)](#)
[![Rust](https://img.shields.io/badge/Rust-stable-orange?logo=rust)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-GPUI%20Kit%201.1-6f42c1)](https://gpui-kit.com/)
[![License](https://img.shields.io/badge/License-MIT-blue)](../../LICENSE)

**[できること](#できること) · [はじめに](#はじめに) · [画面](#画面) · [エンジン](#エンジン) · [コマンドライン](#コマンドライン) · [ドキュメント](#ドキュメント)**

<p><sub>
  <a href="../../README.md"><img src="https://flagcdn.com/w20/cn.png" alt="CN" /> 简体中文</a> ·
  <a href="README.en.md"><img src="https://flagcdn.com/w20/us.png" alt="US" /> English</a> ·
  <a href="README.zh-TW.md"><img src="https://flagcdn.com/w20/tw.png" alt="TW" /> 繁體中文</a> ·
  <a href="README.ja.md"><img src="https://flagcdn.com/w20/jp.png" alt="JP" /> <b>日本語</b></a> ·
  <a href="README.es.md"><img src="https://flagcdn.com/w20/es.png" alt="ES" /> Español</a> ·
  <a href="README.de.md"><img src="https://flagcdn.com/w20/de.png" alt="DE" /> Deutsch</a> ·
  <a href="README.ko.md"><img src="https://flagcdn.com/w20/kr.png" alt="KR" /> 한국어</a> ·
  <a href="README.fr.md"><img src="https://flagcdn.com/w20/fr.png" alt="FR" /> Français</a> ·
  <a href="README.ru.md"><img src="https://flagcdn.com/w20/ru.png" alt="RU" /> Русский</a> ·
  <a href="README.tr.md"><img src="https://flagcdn.com/w20/tr.png" alt="TR" /> Türkçe</a> ·
  <a href="README.pt-BR.md"><img src="https://flagcdn.com/w20/br.png" alt="BR" /> Português (Brasil)</a> ·
  <a href="README.he.md"><img src="https://flagcdn.com/w20/il.png" alt="IL" /> עברית</a> ·
  <a href="README.uk.md"><img src="https://flagcdn.com/w20/ua.png" alt="UA" /> Українська</a> ·
  <a href="README.ar.md"><img src="https://flagcdn.com/w20/sa.png" alt="SA" /> العربية</a>
</sub></p>

</div>

<a href="../screenshots/overview-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/overview-dark.png" /><img src="../screenshots/overview-light.png" alt="トラフィック概要" width="100%" /></picture></a>

ブラウザは香港ノード、音楽アプリは東京ノード、社内ネットワークは直結、広告ドメインはブロック。ルール表 1 つで指定でき、アプリごとのプロキシ設定は不要です。

| やりたいこと | ルールの書き方 |
| --- | --- |
| ブラウザを特定ノードに固定 | プロセス = `chrome.exe` → プロキシ |
| LAN はプロキシを通さない | 宛先 = `192.168.0.0/16` → 直結 |
| 広告とトラッカーを遮断 | ドメイン = `*.ads.example.com` → ブロック |
| ダウンローダーは 2 枚目の NIC | プロセス = `downloader.exe` → NIC 指定 |

## できること

| | |
| :--- | :--- |
| **振り分けルール** | プロセス、ドメイン、IP／CIDR、ポート、プロトコルで照合し、ドラッグで並べ替え。出口は直結、ノード、グループ、チェーン、NIC 指定、ブロック。UDP は別設定も可能。ヒット数とルール試算つき。 |
| **プロキシノード** | SOCKS5、SOCKS4a、HTTP、HTTPS、Shadowsocks、[L2TP / L2TP+IPsec / PPTP VPN](../VPN_NODES.md)。グループ、チェーン、遅延テスト、ノード別 DNS。 |
| **プロキシポート** | 独立した HTTP／SOCKS 入口を最大 32 個。ノード、NIC、パスワード、許可クライアントを個別に指定し、システムプロキシにも設定可能。 |
| **複数 NIC** | 複数 NIC で待ち受け。出口 NIC は併用か優先順の予備で、接続できなければ自動で切り替え。 |
| **可視化** | リアルタイム速度、アプリ・ノード別の累計、接続履歴、振り分けトポロジー。 |
| **起動時実行** | ログイン前に動くシステムサービスを登録し、起動時に独自スクリプトを実行。 |
| **後片付け** | 異常終了後、本アプリが追加した経路・ファイアウォール項目・システムプロキシを取り消し。Windows には厳格モード（既定はオフ）もあります。 |
| **移行** | ルールは TOML、JSON、Clash YAML、Proxifier PPX で入出力。設定一式をまとめて移行できます。 |
| **ツール** | ポート使用状況、Wi-Fi 自動再接続、IP 情報、名前解決、ポート疎通、起動スクリプト。 |
| **画面** | ライト／ダークはシステムに追従、トレイ常駐、14 言語。 |

## はじめに

### 1. ビルドする

**バージョン 0.04** を公開しました：[`v0.04` リリースページ](https://github.com/cniu6/proxyfilter-gui/releases/tag/v0.04)。インストーラーは未署名です。初回起動の許可方法は [ダウンロードとインストール](../INSTALL.md) を参照してください。

<!-- dl:direct:ja -->

| システム | 通常はこれ | その他の形式（ポータブルなど） |
| --- | --- | --- |
| Windows 10 / 11（x64、ARM64）。Win7–8.1 には Web 版が入ります | [windows-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) | [x64 .zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.zip) · [x64 .exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.exe) · [ARM64 .zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.zip) · [ARM64 .exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.exe) |
| Windows 7 64 ビット（インストーラーにブラウザー同梱） | [windows7-x64-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) | [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.zip) · [.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.exe) |
| Windows 7 32 ビット（インストーラーにブラウザー同梱） | [windows7-x86-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) | [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.zip) · [.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.exe) |
| macOS Apple Silicon | [macos-arm64.dmg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) | [.pkg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.pkg) · [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable.zip) · [単体バイナリ](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable) |
| macOS Intel | [macos-x64.dmg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) | [.pkg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.pkg) · [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable.zip) · [単体バイナリ](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable) |
| Linux x64 | [linux-x64.deb](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) | [.rpm](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.rpm) · [.AppImage](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.AppImage) · [.tar.gz](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable.tar.gz) · [単体バイナリ](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable) |
| Linux arm64 | [linux-arm64.deb](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) | [.rpm](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.rpm) · [.AppImage](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.AppImage) · [.tar.gz](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable.tar.gz) · [単体バイナリ](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable) |

チェックサム：[SHA256SUMS.txt](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/SHA256SUMS.txt)。全ファイルは [v0.04 リリースページ](https://github.com/cniu6/proxyfilter-gui/releases/tag/v0.04) にもあります。Windows 7 のポータブル版には Chrome か Edge が必要です。

<!-- dl:end -->

<details>
<summary><b>中国本土向け GitHub ミラーダウンロード</b></summary>

<!-- dl:mirror:ja -->

GitHub が遅い、またはつながらない場合はこの表からダウンロードしてください。リンクは `gh-proxy.com` を経由します。主なインストーラーが落とせないときは予備 2（`gh-proxy.org`）、3（`ghproxy.net`）、4（`ghfast.top`）を使い、その他の形式はリンク先頭のドメインをこれらに置き換えてください。第三者のプロキシなので、必ず GitHub の [SHA256SUMS.txt](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/SHA256SUMS.txt) で確認してください。

| システム | 通常はこれ | その他の形式（ポータブルなど） |
| --- | --- | --- |
| Windows 10 / 11（x64、ARM64）。Win7–8.1 には Web 版が入ります | [windows-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe)<br>予備 [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) | [x64 .zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.zip) · [x64 .exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.exe) · [ARM64 .zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.zip) · [ARM64 .exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.exe) |
| Windows 7 64 ビット（インストーラーにブラウザー同梱） | [windows7-x64-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe)<br>予備 [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) | [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.zip) · [.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.exe) |
| Windows 7 32 ビット（インストーラーにブラウザー同梱） | [windows7-x86-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe)<br>予備 [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) | [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.zip) · [.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.exe) |
| macOS Apple Silicon | [macos-arm64.dmg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg)<br>予備 [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) | [.pkg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.pkg) · [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable.zip) · [単体バイナリ](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable) |
| macOS Intel | [macos-x64.dmg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg)<br>予備 [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) | [.pkg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.pkg) · [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable.zip) · [単体バイナリ](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable) |
| Linux x64 | [linux-x64.deb](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb)<br>予備 [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) | [.rpm](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.rpm) · [.AppImage](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.AppImage) · [.tar.gz](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable.tar.gz) · [単体バイナリ](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable) |
| Linux arm64 | [linux-arm64.deb](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb)<br>予備 [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) | [.rpm](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.rpm) · [.AppImage](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.AppImage) · [.tar.gz](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable.tar.gz) · [単体バイナリ](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable) |

<!-- dl:end -->

</details>

ソースからもビルドできます：

最新の stable Rust を用意します（`rustup update stable`）。Windows は MSVC ビルドツール、macOS は Xcode が必要です。

```bash
git clone https://github.com/cniu6/proxyfilter-gui.git
cd proxyfilter-gui
cargo build --locked --release -p proxyfilter
./target/release/proxyfilter        # Windows: .\target\release\proxyfilter.exe
```

Windows で TUN や WinDivert を使う場合は、ドライバーを取得・検証するパッケージスクリプトを使います（通常の `cargo build` には含まれません）：

```powershell
powershell -File installer/build.ps1 -Arch x64 -PortableOnly
```

<details>
<summary>Linux で必要な開発ライブラリ（Debian / Ubuntu）</summary>

```bash
sudo apt-get install -y build-essential pkg-config libfontconfig1-dev libfreetype6-dev \
  libsqlite3-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev \
  libxcb1-dev libxcb-render0-dev libxcb-shm0-dev libvulkan-dev libasound2-dev
```

</details>

### 2. 3 ステップで使う

1. **プロキシノード**画面でノードを追加。
2. **振り分けルール**画面でルールを追加。どれにも当たらない通信は最後の既定ルール（初期値は直結）へ。
3. **エンジン**画面でモードを選び、開始。

- **全アプリを対象にする：** TUN を使います。管理者か root 権限が必要で、アプリ側の設定は不要です。
- **権限昇格なし：** ローカルプロキシポートを使い、アプリのプロキシを `127.0.0.1:8765`（HTTP / SOCKS5）に向けます。

初回起動時はエンジン停止中です。ポートは開かず、システムプロキシ・経路・DNS も変更しません。

## 画面

Linux の実ウィンドウ（簡体字中国語 UI）、デモデータ、2026-12-25 撮影。画像は GitHub の配色に追従し、クリックで 2720×1720 の原寸表示。

<table>
  <tr>
    <td width="50%" align="center"><a href="../screenshots/rules-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/rules-dark.png" /><img src="../screenshots/rules-light.png" alt="振り分けルール" width="100%" /></picture></a><br /><b>振り分けルール</b></td>
    <td width="50%" align="center"><a href="../screenshots/connections-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/connections-dark.png" /><img src="../screenshots/connections-light.png" alt="接続履歴" width="100%" /></picture></a><br /><b>接続履歴</b></td>
  </tr>
  <tr>
    <td width="50%" align="center"><a href="../screenshots/proxies-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/proxies-dark.png" /><img src="../screenshots/proxies-light.png" alt="プロキシノード" width="100%" /></picture></a><br /><b>プロキシノード</b></td>
    <td width="50%" align="center"><a href="../screenshots/ports-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/ports-dark.png" /><img src="../screenshots/ports-light.png" alt="プロキシポート" width="100%" /></picture></a><br /><b>プロキシポート</b></td>
  </tr>
</table>

<details>
<summary><b>その他の画面</b></summary>

#### エンジン

<a href="../screenshots/engines-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/engines-dark.png" /><img src="../screenshots/engines-light.png" alt="エンジン" width="100%" /></picture></a>

#### 高度な保護

<a href="../screenshots/protection-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/protection-dark.png" /><img src="../screenshots/protection-light.png" alt="高度な保護" width="100%" /></picture></a>

#### 設定

<a href="../screenshots/settings-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/settings-dark.png" /><img src="../screenshots/settings-light.png" alt="設定" width="100%" /></picture></a>

</details>

<details>
<summary><b>Windows と macOS のウィンドウとトレイ</b></summary>

<table>
  <tr>
    <td width="50%" align="center"><img src="../screenshots/platforms/macos-overview.png" alt="macOS" /><br /><sub>macOS</sub></td>
    <td width="50%" align="center"><img src="../screenshots/platforms/macos-tray.png" alt="macOS tray" /><br /><sub>macOS tray</sub></td>
  </tr>
  <tr>
    <td width="50%" align="center"><img src="../screenshots/platforms/linux-wayland-gnome.png" alt="Linux · GNOME Wayland" /><br /><sub>Linux · GNOME Wayland</sub></td>
    <td width="50%" align="center"><img src="../screenshots/platforms/linux-kde-tray.png" alt="Linux · KDE Plasma" /><br /><sub>Linux · KDE Plasma</sub></td>
  </tr>
</table>

macOS の画像は GitHub の macOS マシンで 2026-12-24 に撮影。その他の Linux 画像： [プロキシポート](../screenshots/platforms/linux-ports-select.png) · [プロキシポート (compact)](../screenshots/platforms/linux-ports-compact-dark.png) · [エンジン](../screenshots/platforms/linux-requirements.png)

</details>

## エンジン

主エンジンは 1 つ選択します。ローカルプロキシポートと Windows ファイアウォール規則は併用できます。どのモードも DLL 注入や Winsock LSP は使いません。

| モード | OS | 必要なもの |
| :--- | :--- | :--- |
| **ローカルプロキシポート** | Windows · Linux · macOS | 権限昇格不要 |
| **TUN 仮想 NIC**（推奨） | Windows · Linux · macOS | 管理者／root。Windows は `wintun.dll` |
| WinDivert | Windows | 管理者、WinDivert ドライバー |
| nftables リダイレクト | Linux | root、`nft` と `iproute2` |
| eBPF リダイレクト | Linux | root、cgroup v2、カーネル 5.14+ |
| pf リダイレクト | macOS | root、TCP のみ |
| Network Extension | macOS | システム拡張の署名とパッケージ化が必要 |
| Windows ファイアウォール規則 | Windows | 管理者。遮断と許可のみで転送は不可 |
| NDIS フィルタードライバー | Windows | 管理者。WinpkFilter ドライバーは同梱（非商用利用のみ） |
| LAN ゲートウェイ | Linux | root、`nft` と `iproute2`。このマシンをゲートウェイにする他の機器のみ。選ぶまで無効 |

各モードの制約は [エンジンと振り分け](../ENGINES_AND_ROUTING.md) を参照。

## コマンドライン

組み込みサブコマンドは JSON を出力し、パスワードは伏せられます。スクリプトや AI エージェントから直接呼び出せます。

```bash
# 状態を確認
proxyfilter status
# ノードを追加
proxyfilter proxies add --name hk --protocol socks5 --host 127.0.0.1 --port 1080
# あるアプリをそのノードへ
proxyfilter rules add --action proxy:<ID> --process chrome.exe
# ドメインがどのルールに当たるか試算
proxyfilter rules test --domain api.github.com
# ウィンドウなしで実行
proxyfilter --headless
```

詳細は [エージェント向けガイド](../../agent-readme.md)。

## データと安全性

- 設定の保存先：Windows `%LOCALAPPDATA%\ProxyFilterGUI`、Linux `~/.local/share/proxyfiltergui`、macOS `~/Library/Application Support/ProxyFilterGUI`。`--data-dir` で変更できます。
- 設定にはノードのパスワードが含まれます。設定画面で暗号化を有効にできます。移行用の書き出しファイルは平文です。
- インストーラーは未署名です。バージョン情報とチェックサムは GitHub からのみ取得します（直接または指定したプロキシ経由）。パッケージの直接ダウンロードに失敗した場合は内蔵の第三者ミラーを使いますが、ファイルは GitHub のチェックサムで検証します。ミラーを避けるには更新画面のプロキシ欄に `direct` か自分のプロキシを入力してください。

## 現在の状況

バージョン 0.04、開発中です。WinDivert の実機遮断、macOS システム拡張、複数 NIC は実機で未検証です。簡体字・繁体字中国語、英語、日本語以外の訳は機械翻訳で、母語話者の確認はしていません。

## ドキュメント

[ドキュメント索引](../INDEX.md) · [ダウンロードとインストール](../INSTALL.md) · [エンジンと振り分け](../ENGINES_AND_ROUTING.md) · [ルール画面](../RULES_PAGE.md) · [プロキシポート](../PROXY_PORTS.md) · [ツール](../QUICK_TOOLS.md) · [アーキテクチャ](../ARCHITECTURE.md) · [ビルドと検証](../TESTING.md)

プロジェクト文書は主に中国語です。

## 開発に参加

コミット前に [開発ルール](../../CLAUDE.md) を読み、次を実行してください：

```bash
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace --all-targets
```

```text
crates/proxyfilter-core     設定モデル、ルールエンジン、形式変換、統計
crates/proxyfilter-engine   待ち受けと転送、OS 別エンジン
crates/proxyfilter          デスクトップ UI、CLI、サービス
```

## 参考とライセンス

透過エンジンは [ProxyBridge](https://github.com/InterceptSuite/ProxyBridge)、画面デザインは [Argus](https://github.com/Ray-lea/Argus) を参考にしています。

[MIT](../../LICENSE) ライセンス。
