<div align="center">

<img src="../../crates/proxyfilter/resources/icons/logo-128.png" width="88" height="88" alt="ProxyFilterGUI" />

# ProxyFilterGUI

### 프로그램마다 트래픽이 나갈 길을 정하세요

프로그램·도메인·IP로 분기하는 데스크톱 프록시 클라이언트 · Windows / Linux / macOS · Rust 네이티브 · 기본값은 프로세스 주입 없음

[![Platform](https://img.shields.io/badge/Windows%20%7C%20Linux%20%7C%20macOS-0078d4)](#)
[![Rust](https://img.shields.io/badge/Rust-stable-orange?logo=rust)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-GPUI%20Kit%201.1-6f42c1)](https://gpui-kit.com/)
[![License](https://img.shields.io/badge/License-MIT-blue)](../../LICENSE)

**[기능](#기능) · [빠른 시작](#빠른-시작) · [화면](#화면) · [엔진](#엔진) · [명령줄](#명령줄) · [문서](#문서)**

<p><sub>
  <a href="../../README.md"><img src="https://flagcdn.com/w20/cn.png" alt="CN" /> 简体中文</a> ·
  <a href="README.en.md"><img src="https://flagcdn.com/w20/us.png" alt="US" /> English</a> ·
  <a href="README.zh-TW.md"><img src="https://flagcdn.com/w20/tw.png" alt="TW" /> 繁體中文</a> ·
  <a href="README.ja.md"><img src="https://flagcdn.com/w20/jp.png" alt="JP" /> 日本語</a> ·
  <a href="README.es.md"><img src="https://flagcdn.com/w20/es.png" alt="ES" /> Español</a> ·
  <a href="README.de.md"><img src="https://flagcdn.com/w20/de.png" alt="DE" /> Deutsch</a> ·
  <a href="README.ko.md"><img src="https://flagcdn.com/w20/kr.png" alt="KR" /> <b>한국어</b></a> ·
  <a href="README.fr.md"><img src="https://flagcdn.com/w20/fr.png" alt="FR" /> Français</a> ·
  <a href="README.ru.md"><img src="https://flagcdn.com/w20/ru.png" alt="RU" /> Русский</a> ·
  <a href="README.tr.md"><img src="https://flagcdn.com/w20/tr.png" alt="TR" /> Türkçe</a> ·
  <a href="README.pt-BR.md"><img src="https://flagcdn.com/w20/br.png" alt="BR" /> Português (Brasil)</a> ·
  <a href="README.he.md"><img src="https://flagcdn.com/w20/il.png" alt="IL" /> עברית</a> ·
  <a href="README.uk.md"><img src="https://flagcdn.com/w20/ua.png" alt="UA" /> Українська</a> ·
  <a href="README.ar.md"><img src="https://flagcdn.com/w20/sa.png" alt="SA" /> العربية</a>
</sub></p>

</div>

<a href="../screenshots/overview-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/overview-dark.png" /><img src="../screenshots/overview-light.png" alt="트래픽 개요" width="100%" /></picture></a>

브라우저는 홍콩 노드, 음악 앱은 도쿄 노드, 사내망은 직접 연결, 광고 도메인은 차단. 규칙 표 하나에 적으면 되고 프로그램마다 프록시를 설정할 필요가 없습니다.

| 하려는 일 | 규칙 작성 |
| --- | --- |
| 브라우저를 특정 노드로 고정 | 프로그램 = `chrome.exe` → 프록시 |
| LAN은 프록시 제외 | 대상 = `192.168.0.0/16` → 직접 연결 |
| 광고와 추적기 차단 | 도메인 = `*.ads.example.com` → 차단 |
| 다운로더는 두 번째 NIC 사용 | 프로그램 = `downloader.exe` → NIC 지정 |

## 기능

| | |
| :--- | :--- |
| **분기 규칙** | 프로그램, 도메인, IP/CIDR, 포트, 프로토콜로 일치시키고 끌어서 순서를 바꿉니다. 출구는 직접 연결, 노드, 그룹, 체인, NIC 지정, 차단이며 UDP는 따로 설정할 수 있습니다. 적중 횟수와 규칙 시험 제공. |
| **프록시 노드** | SOCKS5, SOCKS4a, HTTP, HTTPS, Shadowsocks, [L2TP / L2TP+IPsec / PPTP VPN](../VPN_NODES.md). 그룹, 체인, 지연 시간 측정, 노드별 DNS. |
| **프록시 포트** | 독립 HTTP/SOCKS 입구를 최대 32개. 노드, NIC, 비밀번호, 허용 클라이언트를 각각 지정하고 시스템 프록시로도 설정할 수 있습니다. |
| **다중 NIC** | 여러 NIC에서 수신하고, 출구 NIC는 묶어 쓰거나 우선순위 예비로 사용하며 연결 실패 시 자동 전환합니다. |
| **가시성** | 실시간 속도, 앱·노드별 누적량, 연결 기록, 분기 토폴로지. |
| **부팅 시 실행** | 로그인 전에 동작하는 시스템 서비스를 등록하고 시작할 때 사용자 스크립트를 실행합니다. |
| **뒷정리** | 비정상 종료 후 이 프로그램이 추가한 경로, 방화벽 항목, 시스템 프록시를 되돌립니다. Windows에는 기본으로 꺼진 엄격 모드도 있습니다. |
| **이전** | 규칙은 TOML, JSON, Clash YAML, Proxifier PPX로 가져오고 내보냅니다. 전체 설정을 묶어 옮길 수 있습니다. |
| **도구** | 포트 사용 현황, Wi-Fi 자동 재연결, IP 정보, 도메인 조회, 포트 확인, 시작 스크립트. |
| **화면** | 시스템을 따르는 밝은/어두운 테마, 트레이 실행, 14개 언어. |

## 빠른 시작

### 1. 빌드

**버전 0.04**이 나왔습니다: [`v0.04` 릴리스 페이지](https://github.com/cniu6/proxyfilter-gui/releases/tag/v0.04). 설치 파일은 서명되지 않았습니다. 처음 실행하는 방법은 [다운로드와 설치](../INSTALL.md)를 참고하세요.

<!-- dl:direct:ko -->

| 시스템 | 보통은 이 파일 | 다른 형식(포터블 등) |
| --- | --- | --- |
| Windows 10 / 11(x64, ARM64), Win7–8.1에는 웹 버전 설치 | [windows-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) | [x64 .zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.zip) · [x64 .exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.exe) · [ARM64 .zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.zip) · [ARM64 .exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.exe) |
| Windows 7 64비트(설치 파일에 브라우저 포함) | [windows7-x64-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) | [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.zip) · [.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.exe) |
| Windows 7 32비트(설치 파일에 브라우저 포함) | [windows7-x86-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) | [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.zip) · [.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.exe) |
| macOS Apple Silicon | [macos-arm64.dmg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) | [.pkg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.pkg) · [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable.zip) · [단일 실행 파일](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable) |
| macOS Intel | [macos-x64.dmg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) | [.pkg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.pkg) · [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable.zip) · [단일 실행 파일](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable) |
| Linux x64 | [linux-x64.deb](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) | [.rpm](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.rpm) · [.AppImage](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.AppImage) · [.tar.gz](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable.tar.gz) · [단일 실행 파일](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable) |
| Linux arm64 | [linux-arm64.deb](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) | [.rpm](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.rpm) · [.AppImage](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.AppImage) · [.tar.gz](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable.tar.gz) · [단일 실행 파일](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable) |

체크섬: [SHA256SUMS.txt](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/SHA256SUMS.txt). 모든 파일은 [v0.04 릴리스 페이지](https://github.com/cniu6/proxyfilter-gui/releases/tag/v0.04)에도 있습니다. Windows 7 포터블 버전은 Chrome 또는 Edge가 필요합니다.

<!-- dl:end -->

<details>
<summary><b>중국 본토용 GitHub 미러 다운로드</b></summary>

<!-- dl:mirror:ko -->

GitHub가 느리거나 접속되지 않으면 이 표에서 받으세요. 링크는 `gh-proxy.com`을 거칩니다. 주 설치 파일이 받아지지 않으면 예비 2(`gh-proxy.org`), 3(`ghproxy.net`), 4(`ghfast.top`)를 쓰고, 다른 형식은 링크 앞의 도메인을 이 중 하나로 바꾸세요. 제3자 프록시이므로 반드시 GitHub의 [SHA256SUMS.txt](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/SHA256SUMS.txt)로 확인하세요.

| 시스템 | 보통은 이 파일 | 다른 형식(포터블 등) |
| --- | --- | --- |
| Windows 10 / 11(x64, ARM64), Win7–8.1에는 웹 버전 설치 | [windows-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe)<br>예비 [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) | [x64 .zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.zip) · [x64 .exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.exe) · [ARM64 .zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.zip) · [ARM64 .exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.exe) |
| Windows 7 64비트(설치 파일에 브라우저 포함) | [windows7-x64-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe)<br>예비 [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) | [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.zip) · [.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.exe) |
| Windows 7 32비트(설치 파일에 브라우저 포함) | [windows7-x86-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe)<br>예비 [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) | [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.zip) · [.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.exe) |
| macOS Apple Silicon | [macos-arm64.dmg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg)<br>예비 [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) | [.pkg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.pkg) · [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable.zip) · [단일 실행 파일](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable) |
| macOS Intel | [macos-x64.dmg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg)<br>예비 [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) | [.pkg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.pkg) · [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable.zip) · [단일 실행 파일](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable) |
| Linux x64 | [linux-x64.deb](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb)<br>예비 [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) | [.rpm](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.rpm) · [.AppImage](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.AppImage) · [.tar.gz](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable.tar.gz) · [단일 실행 파일](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable) |
| Linux arm64 | [linux-arm64.deb](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb)<br>예비 [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) | [.rpm](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.rpm) · [.AppImage](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.AppImage) · [.tar.gz](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable.tar.gz) · [단일 실행 파일](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable) |

<!-- dl:end -->

</details>

소스에서 직접 빌드할 수도 있습니다:

최신 stable Rust가 필요합니다(`rustup update stable`). Windows는 MSVC 빌드 도구, macOS는 Xcode가 필요합니다.

```bash
git clone https://github.com/cniu6/proxyfilter-gui.git
cd proxyfilter-gui
cargo build --locked --release -p proxyfilter
./target/release/proxyfilter        # Windows: .\target\release\proxyfilter.exe
```

Windows에서 TUN이나 WinDivert를 쓰려면 드라이버를 내려받아 검증하는 패키징 스크립트를 사용하세요(일반 `cargo build`에는 드라이버가 없습니다):

```powershell
powershell -File installer/build.ps1 -Arch x64 -PortableOnly
```

<details>
<summary>Linux 개발 라이브러리(Debian / Ubuntu)</summary>

```bash
sudo apt-get install -y build-essential pkg-config libfontconfig1-dev libfreetype6-dev \
  libsqlite3-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev \
  libxcb1-dev libxcb-render0-dev libxcb-shm0-dev libvulkan-dev libasound2-dev
```

</details>

### 2. 세 단계로 사용

1. **프록시 노드** 화면에서 노드를 추가합니다.
2. **분기 규칙** 화면에서 규칙을 추가합니다. 일치하지 않는 트래픽은 마지막 기본 규칙(초기값 직접 연결)을 따릅니다.
3. **엔진** 화면에서 모드를 고르고 시작합니다.

- **모든 프로그램 대상:** TUN을 사용합니다. 관리자 또는 root 권한이 필요하며 프로그램 설정은 필요 없습니다.
- **권한 상승 없이:** 로컬 프록시 포트를 쓰고 프로그램의 프록시를 `127.0.0.1:8765`(HTTP / SOCKS5)로 지정합니다.

처음 실행하면 엔진은 꺼져 있습니다. 포트를 열지 않고 시스템 프록시, 경로, DNS도 바꾸지 않습니다.

## 화면

Linux 실제 창(중국어 간체 UI), 데모 데이터, 2026-12-25 촬영. 이미지는 GitHub 테마를 따르며 클릭하면 2720×1720 원본이 열립니다.

<table>
  <tr>
    <td width="50%" align="center"><a href="../screenshots/rules-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/rules-dark.png" /><img src="../screenshots/rules-light.png" alt="분기 규칙" width="100%" /></picture></a><br /><b>분기 규칙</b></td>
    <td width="50%" align="center"><a href="../screenshots/connections-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/connections-dark.png" /><img src="../screenshots/connections-light.png" alt="연결 기록" width="100%" /></picture></a><br /><b>연결 기록</b></td>
  </tr>
  <tr>
    <td width="50%" align="center"><a href="../screenshots/proxies-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/proxies-dark.png" /><img src="../screenshots/proxies-light.png" alt="프록시 노드" width="100%" /></picture></a><br /><b>프록시 노드</b></td>
    <td width="50%" align="center"><a href="../screenshots/ports-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/ports-dark.png" /><img src="../screenshots/ports-light.png" alt="프록시 포트" width="100%" /></picture></a><br /><b>프록시 포트</b></td>
  </tr>
</table>

<details>
<summary><b>다른 화면</b></summary>

#### 엔진

<a href="../screenshots/engines-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/engines-dark.png" /><img src="../screenshots/engines-light.png" alt="엔진" width="100%" /></picture></a>

#### 고급 보호

<a href="../screenshots/protection-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/protection-dark.png" /><img src="../screenshots/protection-light.png" alt="고급 보호" width="100%" /></picture></a>

#### 설정

<a href="../screenshots/settings-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/settings-dark.png" /><img src="../screenshots/settings-light.png" alt="설정" width="100%" /></picture></a>

</details>

<details>
<summary><b>Windows와 macOS의 창과 트레이</b></summary>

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

macOS 이미지는 GitHub의 macOS 머신에서 2026-12-24에 촬영했습니다. Linux 추가 이미지: [프록시 포트](../screenshots/platforms/linux-ports-select.png) · [프록시 포트 (compact)](../screenshots/platforms/linux-ports-compact-dark.png) · [엔진](../screenshots/platforms/linux-requirements.png)

</details>

## 엔진

주 엔진은 하나를 선택합니다. 로컬 프록시 포트와 Windows 방화벽 규칙은 함께 켤 수 있습니다. 어떤 모드도 다른 프로그램에 DLL을 넣거나 Winsock LSP를 쓰지 않습니다.

| 모드 | OS | 필요 조건 |
| :--- | :--- | :--- |
| **로컬 프록시 포트** | Windows · Linux · macOS | 권한 상승 불필요 |
| **TUN 가상 NIC**(권장) | Windows · Linux · macOS | 관리자/root. Windows는 `wintun.dll` |
| WinDivert | Windows | 관리자, WinDivert 드라이버 |
| nftables 리디렉션 | Linux | root, `nft`와 `iproute2` |
| eBPF 리디렉션 | Linux | root, cgroup v2, 커널 5.14+ |
| pf 리디렉션 | macOS | root, TCP만 |
| Network Extension | macOS | 시스템 확장을 직접 서명·패키징해야 함 |
| Windows 방화벽 규칙 | Windows | 관리자. 차단·허용만 하며 전달은 불가 |
| NDIS 필터 드라이버 | Windows | 관리자. WinpkFilter 드라이버 포함(비상업용만) |
| LAN 게이트웨이 | Linux | root, `nft`와 `iproute2`. 이 컴퓨터를 게이트웨이로 쓰는 다른 기기만. 선택해야 켜짐 |

모드별 제약은 [엔진과 분기](../ENGINES_AND_ROUTING.md)를 참고하세요.

## 명령줄

내장 하위 명령은 JSON을 출력하고 비밀번호를 가립니다. 스크립트와 AI 에이전트가 바로 호출할 수 있습니다.

```bash
# 상태 확인
proxyfilter status
# 노드 추가
proxyfilter proxies add --name hk --protocol socks5 --host 127.0.0.1 --port 1080
# 특정 프로그램을 그 노드로
proxyfilter rules add --action proxy:<ID> --process chrome.exe
# 도메인이 어떤 규칙에 걸리는지 시험
proxyfilter rules test --domain api.github.com
# 창 없이 실행
proxyfilter --headless
```

전체 설명: [에이전트 가이드](../../agent-readme.md).

## 데이터와 보안

- 설정 폴더: Windows `%LOCALAPPDATA%\ProxyFilterGUI`, Linux `~/.local/share/proxyfiltergui`, macOS `~/Library/Application Support/ProxyFilterGUI`. `--data-dir`로 바꿀 수 있습니다.
- 설정에는 노드 비밀번호가 들어 있으며 설정에서 암호화를 켤 수 있습니다. 내보낸 이전 파일은 평문입니다.
- 설치 파일은 서명되지 않았습니다. 버전 정보와 체크섬은 GitHub에서만 직접 또는 입력한 프록시를 통해 읽습니다. 패키지 직접 다운로드가 실패하면 내장된 타사 미러를 사용하며, 받은 파일은 여전히 GitHub의 체크섬으로 검증합니다. 미러를 원하지 않으면 업데이트 화면의 프록시 칸에 `direct` 또는 자신의 프록시를 입력하세요.

## 현재 상태

버전 0.04, 개발 중입니다. WinDivert 실기 차단, macOS 시스템 확장, 다중 NIC는 실기에서 검증하지 않았습니다. 중국어(간체·번체), 영어, 일본어 외 번역은 기계 번역이며 원어민 검수를 거치지 않았습니다.

## 문서

[문서 색인](../INDEX.md) · [다운로드와 설치](../INSTALL.md) · [엔진과 분기](../ENGINES_AND_ROUTING.md) · [규칙 화면](../RULES_PAGE.md) · [프록시 포트](../PROXY_PORTS.md) · [도구](../QUICK_TOOLS.md) · [아키텍처](../ARCHITECTURE.md) · [빌드와 검증](../TESTING.md)

프로젝트 문서는 주로 중국어입니다.

## 개발 참여

커밋 전에 [개발 규칙](../../CLAUDE.md)을 읽고 다음을 실행하세요:

```bash
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace --all-targets
```

```text
crates/proxyfilter-core     설정 모델, 규칙 엔진, 형식 변환, 통계
crates/proxyfilter-engine   수신과 전달, OS별 엔진
crates/proxyfilter          데스크톱 UI, CLI, 서비스
```

## 참고와 라이선스

투명 엔진은 [ProxyBridge](https://github.com/InterceptSuite/ProxyBridge), 화면 스타일은 [Argus](https://github.com/Ray-lea/Argus)를 참고했습니다.

[MIT](../../LICENSE) 라이선스.
