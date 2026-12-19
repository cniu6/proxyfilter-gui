<div align="center">

<img src="crates/proxyfilter/resources/icons/logo-128.png" width="80" height="80" alt="ProxyFilterGUI Logo" />

# ProxyFilterGUI

**軽量・モダン・ネイティブ Rust 製のクロスプラットフォーム プロキシ振り分け / 透過キャプチャ デスクトップクライアント**

*GPUI Kit と Tokio で構築。*

<p>
  <a href="README.md"><img src="https://flagcdn.com/w20/cn.png" alt="CN" /> 简体中文</a> ·
  <a href="README.en.md"><img src="https://flagcdn.com/w20/us.png" alt="US" /> English</a> ·
  <a href="README.zh-TW.md"><img src="https://flagcdn.com/w20/tw.png" alt="TW" /> 繁體中文</a> ·
  <a href="README.ja.md"><img src="https://flagcdn.com/w20/jp.png" alt="JP" /> <b>日本語</b></a>
</p>

[![Rust](https://img.shields.io/badge/Rust-stable-orange?logo=rust)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-GPUI%20Kit%200.8-6f42c1)](https://gpui-kit.com/)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20Linux%20%7C%20macOS-0078d4)](https://github.com/cniu6/proxyfilter-gui)
[![License](https://img.shields.io/badge/License-MIT-blue)](LICENSE)

[スクリーンショット](#スクリーンショット) · [主な機能](#主な機能) · [エンジン一覧](#エンジン一覧) · [ダウンロードとパッケージ](#ダウンロードとパッケージ) · [ソースからビルド](#ソースからビルド)

</div>

---

## 概要

**ProxyFilterGUI 0.01** はネイティブのデスクトップ画面と非同期の通信振り分け機能を備えています。`proxyfilter --version` でバージョンを確認できます。ソースのバージョンは公開済みリリースを意味しません。

- デスクトップの初期設定では待受ポートを開きません。空のフォルダーでのヘッドレス起動では TUN が選択されます。検証には[ループバックの例](agent-readme.md)を使用してください。
- 一致しない通信には既定のルールが適用されます。直接接続を防ぐ場合はブロックを選択してください。
- リアルタイム通信ログは 10 MiB のメモリ内に保持します。ローカルの診断ファイルには時刻、バージョン、ビルド種別、イベントコードだけを記録します。

---

## スクリーンショット

### Windows（実機・サンプルトラフィック表示）

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/overview-dark.png" alt="概要（ダーク）" /><br />
      <sub><b>ダーク · 概要</b>（リアルタイム速度、2 本線グラフ、アプリ/ノード累計、振り分けトポロジー）</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/overview-light.png" alt="概要（ライト）" /><br />
      <sub><b>ライト · 概要</b>（昼間テーマ対応とサイドバーのミニグラフ）</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/connections-dark.png" alt="接続ログ" /><br />
      <sub><b>接続ログ</b>（コンパクトな表: プロセス・宛先・一致ルール・経路・転送量）</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/rules-dark.png" alt="振り分けルール" /><br />
      <sub><b>振り分けルール</b>（行全体ドラッグで並べ替え、削除不可の既定ルール、ヒット数）</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/proxies-dark.png" alt="プロキシとグループ" /><br />
      <sub><b>プロキシ / グループ</b>（HTTP CONNECT・SOCKS5、自動選択、フェイルオーバー、負荷分散）</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/engines-dark.png" alt="エンジン" /><br />
      <sub><b>エンジン</b>（<code>wintun.dll</code> / <code>WinDivert</code> の準備状況とキャプチャ層）</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/protection-dark.png" alt="高度な保護" /><br />
      <sub><b>高度な保護</b>（接続/DNS ループ防止、プロキシコア自動除外、UDP/QUIC ポリシー）</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/settings-dark.png" alt="設定" /><br />
      <sub><b>設定</b>（3 状態テーマと波紋切替、Mica、多言語、メモリ内ログ）</sub>
    </td>
  </tr>
</table>

### macOS 実ウィンドウ スクリーンショット（PR #2 トレイ・両テーマ概要）

> 以下の 5 枚は PR #2 で隔離ディレクトリ + ループバックポートにて撮影した macOS 実画面です。0.01 の最新変更およびシステム拡張の実機検証は未実施です。

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/acceptance/macos-tray/overview-dark.png" alt="macOS 概要（ダーク）" /><br />
      <sub><b>ダーク概要</b>（信号ボタン・適応ロゴ・サイドバー下部のミニグラフ）</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/acceptance/macos-tray/overview-light.png" alt="macOS 概要（ライト）" /><br />
      <sub><b>ライト概要</b>（ベースライン揃いのタイトル帯とライトサイドバー）</sub>
    </td>
  </tr>
</table>

<table>
  <tr>
    <td width="33%" align="center">
      <img src="docs/acceptance/macos-tray/icon-dark-menubar.png" alt="macOS ダーク メニューバー アイコン" /><br />
      <sub><b>ダーク メニューバー</b>（明色タイル適応）</sub>
    </td>
    <td width="33%" align="center">
      <img src="docs/acceptance/macos-tray/icon-light-menubar.png" alt="macOS ライト メニューバー アイコン" /><br />
      <sub><b>ライト メニューバー</b>（暗色タイル適応）</sub>
    </td>
    <td width="34%" align="center">
      <img src="docs/acceptance/macos-tray/tray-menu.png" alt="macOS トレイメニュー" /><br />
      <sub><b>トレイメニュー</b>（開く / 非表示 / 終了）</sub>
    </td>
  </tr>
</table>

### Linux デスクトップ スクリーンショット

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/acceptance/linux-kde-overview.png" alt="Linux KDE 概要" /><br />
      <sub><b>KDE Plasma 概要</b>（隔離デスクトップセッション）</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/acceptance/linux-002-wayland-gnome-mutter.png" alt="Linux Wayland GNOME（Mutter）" /><br />
      <sub><b>Wayland · GNOME（Mutter 46.2、ネスト）</b>（自前タイトルバーと 3 ボタン）</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/acceptance/linux-002-x11-xfwm4-compositor.png" alt="Linux X11 Xfwm4 コンポジタ" /><br />
      <sub><b>X11 · Xfwm4（コンポジタ有効）</b>（クライアント枠と影）</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/acceptance/linux-kde-tray.png" alt="Linux KDE StatusNotifier トレイ" /><br />
      <sub><b>KDE StatusNotifier トレイ</b>（アイコンとメニュー）</sub>
    </td>
  </tr>
</table>

その他の 0.01 隔離 X11 画面: [ポート選択](docs/acceptance/linux-001-ports.png)、[小さなウィンドウのダーク表示](docs/acceptance/linux-001-ports-compact.png)、[依存関係チェック](docs/acceptance/linux-001-requirements.png)。両 OS で `bash scripts/check-unix-desktop.sh` を実行すると、パッケージを作成せずに検証できます。

---

## 主な機能

- **3 プラットフォーム対応のネイティブ UI**：Windows 11/10（Fluent バックドロップ、システムアクセント同期、UAC 昇格と再検証、バックグラウンドサービス）、macOS（ネイティブのタイトルバー、ライト/ダーク対応トレイ）、Linux（StatusNotifier トレイ、単一インスタンス、XDG ディレクトリ、X11 HiDPI）。
- **3 状態テーマと滑らかなアニメーション**：`Auto` / `Light` / `Dark`、円形の波紋切替、ナビのスライド表示、ページ遷移（設定でオフ可能）。
- **4 言語 + 外部 JSON 言語パック**：簡体字中国語 / 繁体字中国語 / English / 日本語。初回起動時はシステム言語に追従し、外部パックはホットロード、欠落キーは英語にフォールバック。起動失敗時は失敗フィールドを明示した二言語の診断ウィンドウを表示します。
- **高密度テーブルとルールエンジン**：仮想リスト、ネイティブ `.exe` アイコン、行全体ドラッグで優先度変更、プロセススナップショット、**TOML / JSON / Clash YAML / Proxifier PPX** のインポート/エクスポート。

---

## エンジン一覧

すべての透過キャプチャは **インジェクション不要** です。

| エンジン | 対応 OS | 要件 | 説明 |
| :--- | :--- | :--- | :--- |
| **TUN アダプタ** | Win / Linux / macOS | 管理者 / root、Win は署名済み `wintun.dll` | 推奨。全アプリの TCP/UDP をデュアルスタックで取り込み |
| **WinDivert 傍受** | Windows | 管理者 + `WinDivert` | ロックフリーのポートビットマップ + NAT 中継 |
| **WFP Callout リダイレクト** | Windows | 管理者 + 署名ドライバ | カーネルでループバックへ転送、プロセス情報付き |
| **nftables アプリ別リダイレクト** | Linux | root + `nft` + `iproute2` | 専用テーブル、停止時に自動削除 |
| **eBPF 接続フック** | Linux | root + cgroup v2 + カーネル 5.14+ | カーネル内で宛先を書き換え |
| **Network Extension** | macOS | 署名済みアプリ | Apple 公式のアプリ別透過プロキシ（root 不要） |
| **pf リダイレクト** | macOS | root | 専用 pf アンカー |
| **Windows WFP ファイアウォール** | Windows | 管理者（ドライバ不要） | アプリ/CIDR/ポート単位のブロックとリーク防止 |
| **NIC 固定出口** | 3 OS | 管理者 / root | ポート不要で NIC を固定。NIC 消失時は直接接続へ切替またはブロック |
| **Mixed ローカルポート + システムプロキシ** | 全 OS | **管理者不要** | ループバック `HTTP` / `CONNECT` / `SOCKS5`、停止時にシステムプロキシを復元 |

---

## ダウンロードとパッケージ

各 OS でどのファイルを選び、どうインストールするか（macOS で未署名アプリを初回に開く方法を含む）は[ダウンロードとインストール](docs/INSTALL.md#english)を参照してください。

**設定 → バージョン情報** を開くと [GitHub Releases](https://github.com/cniu6/proxyfilter-gui/releases) の正式版を確認します。接続できない場合は、このセッション用の HTTP(S) フォワードプロキシを設定して再試行できます。ダウンロードの進捗確認とキャンセルが可能です。SHA-256 の検証後にもう一度確認すると、インストーラーを開きます。ポータブル版は旧版をバックアップして置き換え、次回起動時に反映します。

- Windows x64 は `powershell -File installer/build.ps1` で単体 EXE、ガイドとライセンス付き ZIP、NSIS 3 インストーラーを作成します。`-PortableOnly` で NSIS を省略できます。内蔵の Wintun と WinDivert は必要なときに展開します。
- Linux と macOS は[パッケージ手順](docs/UNIX_PACKAGING.md)に従って x64、arm64 ポータブル版、`.deb`、`.pkg` を作成できます。Linux では `.rpm` と `.AppImage` も作成できます。[GitHub Actions](.github/workflows/ci.yml) は手動 `build` または `v*` タグで 6 ターゲットすべてをパッケージし、タグの場合は下書き Release にアップロードします。
- Tab と Shift+Tab で移動し、Enter またはスペースで操作します。ナビゲーション、選択項目、進捗には読み上げ用の名前があります。[検証範囲](docs/R12_WINDOW_ACCEPTANCE.md)もご覧ください。
- 自動化には `proxyfilter --help` と同梱の [CLI ガイド](agent-readme.md)を使用します。MCP サーバーは不要です。`--headless` は選択されたエンジンをすぐに起動します。空のディレクトリでは既定の TUN に注意してください。


---

## ソースからビルド

```powershell
cargo fmt --all -- --check
cargo clippy --offline --locked --workspace --all-targets -- -D warnings
cargo test --offline --locked --workspace --all-targets
cargo build --offline --locked --release -p proxyfilter
```

ドキュメント：[索引](docs/INDEX.md) · [アーキテクチャ](docs/ARCHITECTURE.md) · [エンジンと振り分け](docs/ENGINES_AND_ROUTING.md) · [UI デザイン](docs/UI_DESIGN_SYSTEM.md) · [テスト](docs/TESTING.md)

## ライセンス

[MIT](LICENSE) ライセンスで公開しています。
