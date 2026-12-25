<div align="center">

<img src="crates/proxyfilter/resources/icons/logo-128.png" width="80" height="80" alt="ProxyFilterGUI Logo" />

# ProxyFilterGUI

**가볍고 현대적인 네이티브 Rust 크로스 플랫폼 데스크톱 프록시 라우터 겸 앱별 투명 트래픽 분배 도구**

*GPUI Kit와 Tokio로 제작했습니다.*

<p>
  <a href="README.md"><img src="https://flagcdn.com/w20/cn.png" alt="CN" /> 简体中文</a> ·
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
</p>

[![Rust](https://img.shields.io/badge/Rust-stable-orange?logo=rust)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-GPUI%20Kit%201.1-6f42c1)](https://gpui-kit.com/)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20Linux%20%7C%20macOS-0078d4)](https://github.com/cniu6/proxyfilter-gui)
[![License](https://img.shields.io/badge/License-MIT-blue)](LICENSE)

[스크린샷](#스크린샷) · [주요 기능](#주요-기능) · [엔진 비교표](#엔진-비교표) · [다운로드 및 패키징](#다운로드-및-패키징) · [소스에서 빌드](#소스에서-빌드)

</div>

---

*이 페이지는 기계 번역되었으며, 내용이 다를 경우 [영어판](README.en.md)이 기준입니다.*

## 소개

**ProxyFilterGUI 0.01**은 네이티브 데스크톱 창과 비동기 라우팅 엔진을 결합한 프로그램입니다. 사용 중인 버전은 `proxyfilter --version`으로 확인하세요. 소스 버전이 있다고 해서 해당 릴리스가 게시되었다는 뜻은 아닙니다.

- 새 프로필은 TUN이 선택된 채 중지 상태로 시작하므로, 데스크톱에서 처음 실행해도 포트가 열리지 않습니다. 새 프로필로 헤드리스 실행을 하면 TUN이 시작됩니다. 로컬 테스트에는 [루프백 예제](agent-readme.md)를 사용하세요.
- 엔진을 시작하면 로컬 Mixed 포트 `127.0.0.1:8765`도 함께 열립니다. 8765가 사용 중이면 이번 실행에서는 8761–8770 중 비어 있는 포트를 쓰고 앱에 그 번호를 표시합니다. 변경하지 않은 이전 기본값 `127.0.0.1:17890`은 8765로 옮겨지므로, 이전 포트를 가리키는 클라이언트는 설정을 바꿔야 합니다.
- 일치하는 규칙이 없는 요청에는 기본 규칙이 적용됩니다. 일치하지 않은 트래픽의 직접 연결을 막으려면 차단을 선택하세요.
- 실시간 트래픽 기록은 10 MiB 메모리 버퍼에만 보관됩니다. 로컬 진단 파일에는 타임스탬프, 버전, 빌드 유형, 이벤트 코드만 저장됩니다.

---

## 스크린샷

### 현재 인터페이스

중국어 간체 UI를 표시한 실제 Linux 창입니다. 페이지마다 라이트와 다크를 한 장씩 담았으며, 모두 2720×1720 원본(2배 배율)입니다. 이미지를 클릭하면 원본 크기로 볼 수 있습니다. 노드, 규칙, 트래픽은 루프백 주소를 사용한 데모 데이터입니다. 이 버전의 UI는 아직 Windows나 macOS 데스크톱에서 촬영하지 않았습니다.

#### 개요

실시간 속도, 속도 그래프, 앱별 및 노드별 합계, 라우팅 흐름도

<img src="docs/screenshots/overview-light.png" alt="개요 (라이트)" width="100%" />

<img src="docs/screenshots/overview-dark.png" alt="개요 (다크)" width="100%" />

#### 연결

프로그램, 프로토콜, 상태별로 보는 모든 연결

<img src="docs/screenshots/connections-light.png" alt="연결 (라이트)" width="100%" />

<img src="docs/screenshots/connections-dark.png" alt="연결 (다크)" width="100%" />

#### 규칙

끌어서 순서 변경, 적중 횟수, 삭제할 수 없는 기본 규칙

<img src="docs/screenshots/rules-light.png" alt="규칙 (라이트)" width="100%" />

<img src="docs/screenshots/rules-dark.png" alt="규칙 (다크)" width="100%" />

#### 프록시

노드, 그룹, 체인, 지연 시간

<img src="docs/screenshots/proxies-light.png" alt="프록시 (라이트)" width="100%" />

<img src="docs/screenshots/proxies-dark.png" alt="프록시 (다크)" width="100%" />

#### 설정

왼쪽에 분류와 검색

<img src="docs/screenshots/settings-light.png" alt="설정 (라이트)" width="100%" />

<img src="docs/screenshots/settings-dark.png" alt="설정 (다크)" width="100%" />

<details>
<summary><b>다른 페이지 보기: 프록시 포트, 프록시 엔진, 보호, 도구</b></summary>

#### 프록시 포트

독립 리스너와 시스템 프록시

<img src="docs/screenshots/ports-light.png" alt="프록시 포트 (라이트)" width="100%" />

<img src="docs/screenshots/ports-dark.png" alt="프록시 포트 (다크)" width="100%" />

#### 프록시 엔진

종속 항목 확인 및 설치, 사용 가능한 모드

<img src="docs/screenshots/engines-light.png" alt="프록시 엔진 (라이트)" width="100%" />

<img src="docs/screenshots/engines-dark.png" alt="프록시 엔진 (다크)" width="100%" />

#### 보호

루프 감지, UDP 및 연결 수 제한

<img src="docs/screenshots/protection-light.png" alt="보호 (라이트)" width="100%" />

<img src="docs/screenshots/protection-dark.png" alt="보호 (다크)" width="100%" />

#### 도구

탭마다 도구 하나

<img src="docs/screenshots/tools-light.png" alt="도구 (라이트)" width="100%" />

<img src="docs/screenshots/tools-dark.png" alt="도구 (다크)" width="100%" />

</details>

### macOS 및 Linux 미리 보기

각 플랫폼의 창 버튼과 트레이 메뉴입니다. 2026-12-24에 촬영했습니다.

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/macos-overview.png" alt="macOS 개요 (라이트)" /><br />
      <sub><b>macOS 라이트 개요</b> — 네이티브 신호등 버튼, GitHub macOS 머신의 실제 창</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/macos-tray.png" alt="macOS 트레이 메뉴" /><br />
      <sub><b>macOS 트레이 메뉴</b> — 밝기에 맞춰 바뀌는 메뉴 막대 아이콘 · 열기 / 숨기기 / 종료</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/linux-wayland-gnome.png" alt="Linux Wayland GNOME (Mutter)" /><br />
      <sub><b>Linux Wayland · GNOME</b> — 클라이언트 측 제목 표시줄을 쓰는 중첩 Mutter 46.2 창</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/linux-kde-tray.png" alt="Linux KDE StatusNotifier 트레이" /><br />
      <sub><b>Linux KDE</b> — Plasma 5.27 데스크톱, 오른쪽 아래에 트레이 아이콘과 메뉴</sub>
    </td>
  </tr>
</table>

> 0.01의 macOS 변경 사항과 Network Extension은 아직 실제 기기에서 검증하지 않았습니다.

더 많은 Linux X11 창: [포트 선택](docs/screenshots/platforms/linux-ports-select.png), [좁은 창의 다크 모드](docs/screenshots/platforms/linux-ports-compact-dark.png), [요구 사항 확인](docs/screenshots/platforms/linux-requirements.png). 두 플랫폼 모두에서 `bash scripts/check-unix-desktop.sh`를 실행하면 패키징 없이 로컬 데스크톱 빌드를 테스트할 수 있습니다.

---

## 주요 기능

- **세 플랫폼의 네이티브 데스크톱**
  - **Windows 11/10**: Fluent 배경 재질(`Auto` / `Mica` / `Mica Alt` / `Acrylic` / 단색), 시스템 강조색 동기화, UAC 권한 상승 및 재확인, 백그라운드 서비스(`ProxyFilterService`).
  - **macOS**: 네이티브 신호등 버튼이 있는 끌기 가능한 제목 표시줄, 자동 활성화, 라이트/다크 트레이 아이콘, 루프백 프로세스 식별.
  - **Linux**: StatusNotifier 트레이, 단일 인스턴스 소켓 깨우기, XDG 데이터 디렉터리, X11 HiDPI 배율 조정.
  - **세 플랫폼 공통**: 트레이 아이콘이 시스템의 라이트 또는 다크 테마를 따르며, 같은 데이터 폴더로 다시 실행하면 이미 실행 중인 창이 나타납니다.
- **3가지 테마와 부드러운 모션**: `Auto`(시스템 설정 따름) / `Light` / `Dark`, 원형 물결 전환, 미끄러지는 탐색 표시기, 페이지·설정 섹션·탭 전환 효과(끌 수 있음).
- **14개 언어 + 외부 JSON 언어 팩**: 중국어 간체 / 중국어 번체 / 영어 / 스페인어 / 독일어 / 일본어 / 한국어 / 프랑스어 / 러시아어 / 튀르키예어 / 포르투갈어(브라질) / 히브리어 / 우크라이나어 / 아랍어. 앱은 기본적으로 시스템 언어를 따릅니다. 중국어, 영어, 일본어를 제외한 번역은 기계로 생성했으며 아직 원어민의 교정을 거치지 않았습니다. 히브리어와 아랍어는 텍스트가 오른쪽에서 왼쪽으로 표시되지만 레이아웃은 좌우 반전되지 않습니다. 외부 JSON 언어 팩은 실행 중에 바로 불러오며 누락된 항목은 영어로 대체합니다. 시작에 실패하면 문제가 된 필드를 정확히 알려 주는 2개 언어 진단 창이 표시됩니다.
- **촘촘한 표와 규칙 엔진**: 가상 목록, 네이티브 `.exe` 아이콘, 행 전체를 끌어 우선순위 변경, 일회성 프로세스 스냅샷, **TOML / JSON / Clash YAML / Proxifier PPX** 가져오기와 내보내기를 지원하는 프로필 관리자.
- **조절 가능한 레이아웃**: 표의 열을 끌어 너비를 바꾸고(두 번 클릭하면 자동 맞춤) 대화 상자의 가장자리를 끌어 크기를 조절할 수 있습니다. 크기는 기억됩니다.
- **별도의 UDP 경로**: 규칙 하나에서 UDP에 TCP와 다른 동작을 지정하고 전용 노드와 출구 NIC를 쓸 수 있습니다. NIC는 카드 그리드에서 고르며, 마우스를 올리면 상세 정보가 표시됩니다.
- **작은 창에서는 자동으로 압축 표시**: 너비가 900 미만이면 사이드바가 아이콘 열로 바뀌고, 760 미만이면 도구 버튼에 아이콘만 남습니다(올려 두면 이름 표시). 창은 560×440까지 줄일 수 있습니다.
- **가져오기·내보내기와 설정 이전**: 노드 페이지에서 노드를 가져오고 내보낼 수 있습니다. 설정 → 백업 및 이전은 노드, 프록시 그룹, 체인, 규칙, 프록시 포트, 프로필, 화면 환경설정을 파일 하나로 묶습니다. 파일 안의 프록시 암호는 평문이므로 안전하게 보관하세요. 자동 시작, 엄격 모드, 시스템 프록시는 이전되지 않습니다.
- **엔진 중첩 실행**: 주 엔진은 한 번에 하나만 실행되며, 로컬 Mixed 포트(기본적으로 켜짐)와 Windows의 WFP 방화벽 규칙을 함께 실행할 수 있습니다.
- **비정상 종료 후 정리**: 임시 경로, 방화벽 항목, 시스템 프록시는 앱이 죽는 즉시 제거되며, 재부팅이나 정전 후에는 다음 로그인 또는 실행 시 제거됩니다. [자세한 내용](docs/ADVANCED_PROTECTION.md#异常退出后的清理)(중국어)을 참고하세요.
- **엄격 모드(Windows, 기본적으로 꺼짐)**: 부팅 시점부터 라우팅을 우회하는 외부 연결을 차단하고, 앱이 관리자 권한으로 실행되는 동안 차단을 해제합니다. 누출을 막으려면 TUN을 사용하세요. 보호 페이지에서 끄거나 관리자 터미널에서 `proxyfilter --strict-off`로 끌 수 있습니다. [자세한 내용](docs/ADVANCED_PROTECTION.md#严格模式windows)(중국어)을 참고하세요.
- **누락된 종속 항목 설치(Linux)**: `iproute2`, `nftables` 또는 `tun` 모듈이 없으면 프록시 엔진 페이지에 명령이 표시되고, 시스템 권한 승인 창에서 승인하면 설치합니다.

---

## 엔진 비교표

모든 투명 모드는 **인젝션을 사용하지 않습니다**(DLL 인젝션 없음, Winsock LSP 없음). 주 엔진끼리는 함께 실행되지 않지만, Mixed 포트와 WFP 방화벽 규칙은 그 위에 겹쳐 실행할 수 있습니다.

| 엔진 | 플랫폼 | 요구 사항 | 설명 |
| :--- | :--- | :--- | :--- |
| **TUN 어댑터** (`smoltcp`) | Win / Linux / macOS | 관리자 / root; Win은 서명된 `wintun.dll` 필요 | 권장: 모든 앱의 듀얼 스택 TCP/UDP, 업스트림 우회 내장 |
| **WinDivert 가로채기** | Windows | 관리자 + `WinDivert.dll` / `WinDivert64.sys` | ProxyBridge 방식의 락 프리 포트 비트맵 + NAT 릴레이 |
| **WFP callout 리디렉션** | Windows | 관리자 + 서명된 드라이버 | 프로세스를 식별하며 커널에서 루프백으로 리디렉션 |
| **nftables 앱별 리디렉션** | Linux | root + `nft` + `iproute2` | 전용 `inet proxyfilter` 테이블, 중지 시 자동 정리 |
| **eBPF connect 후크** | Linux | root + cgroup v2 + 커널 5.14+ | 커널에서 대상 주소를 다시 쓰며 방화벽은 변경하지 않음 |
| **Network Extension** | macOS | 서명된 앱 번들 | Apple이 지원하는 앱별 투명 프록시, root 불필요 |
| **pf 리디렉션** | macOS | root | 전용 pf 앵커 + `DIOCNATLOOK` |
| **Windows WFP 방화벽** | Windows | 관리자(추가 드라이버 불필요) | 앱 / CIDR / 포트별 차단 및 누출 방지, 종료 시 자동 정리 |
| **NIC 고정 출구** | Win / Linux / macOS | 관리자 / root | 포트 없이 NIC 고정, NIC가 사라지면 직접 연결로 대체하거나 차단 |
| **로컬 Mixed 포트 + 시스템 프록시** | 전체 | **관리자 권한 불필요** | 루프백 `HTTP` / `CONNECT` / `SOCKS5 TCP+UDP` / `SOCKS4(a)`, 비밀번호 선택 가능, 클릭 한 번으로 시스템 프록시 설정 및 중지 시 복원 |

---

## 다운로드 및 패키징

시스템에 맞는 파일, 설치 방법, macOS에서 서명되지 않은 앱을 처음 여는 방법은 [다운로드 및 설치](docs/INSTALL.md#english)를 참고하세요.

**설정 → 정보**를 열면 [GitHub Releases](https://github.com/cniu6/proxyfilter-gui/releases)에서 안정 버전을 확인합니다. GitHub에 연결할 수 없으면 이번 세션에 사용할 HTTP(S) 정방향 프록시를 입력하고 다시 시도하세요. 릴리스를 검토하고 다운로드를 확인하면 진행 상황을 볼 수 있습니다. SHA-256 검증이 끝나면 한 번 더 확인하여 설치 프로그램을 열거나, 백업을 남기고 포터블 버전을 교체합니다. 포터블 버전 교체는 다음 실행부터 적용됩니다.

| 플랫폼 | 빌드 | 결과물 |
| --- | --- | --- |
| Windows x64 | `powershell -File installer/build.ps1` | 포터블 EXE, 안내서와 라이선스를 포함한 ZIP, NSIS 3 설치 프로그램. NSIS를 건너뛰려면 `-PortableOnly`를 사용하세요. Wintun과 WinDivert는 기본적으로 내장되며 필요할 때 추출됩니다 |
| Linux 및 macOS | [네이티브 패키징](docs/UNIX_PACKAGING.md) | x64 및 arm64 포터블 아카이브, 업데이트용 원본 바이너리, Linux `.deb`, `.rpm`, `.AppImage`, macOS `.pkg`, `.dmg` |
| GitHub Actions | [빌드 워크플로](.github/workflows/ci.yml) | 수동 `build` 또는 `v*` 태그 푸시로 6개 대상(파일 24개)을 모두 패키징하고 `SHA256SUMS.txt`를 첨부합니다. 태그를 푸시하면 초안 Release에도 업로드되며 관리자가 게시합니다. 서명되지 않음 |

Tab 또는 Shift+Tab으로 이동하고 Enter 또는 Space로 컨트롤을 실행합니다. 화면 낭독기 레이블은 탐색, 분할 선택 항목, 업데이트 진행률에 적용되어 있습니다. [적용 범위](docs/R12_WINDOW_ACCEPTANCE.md)를 참고하세요.

에이전트는 MCP 서버 없이 `proxyfilter --help`와 함께 제공되는 [CLI 안내서](agent-readme.md)를 사용할 수 있습니다. 데이터를 격리하려면 `--data-dir <PATH>`를 사용하세요. `--headless`는 선택된 엔진을 즉시 시작하며, 빈 폴더에서는 TUN이 시작됩니다. 안내서에는 실행 시간이 제한된 루프백 예제가 있습니다.


---

## 소스에서 빌드

```powershell
cargo fmt --all -- --check
cargo clippy --offline --locked --workspace --no-default-features -- -D warnings
cargo clippy --offline --locked --workspace --all-targets -- -D warnings
cargo test --offline --locked --workspace --all-targets
cargo build --offline --locked --release -p proxyfilter
```

문서: [색인](docs/INDEX.md) · [아키텍처](docs/ARCHITECTURE.md) · [엔진 및 라우팅](docs/ENGINES_AND_ROUTING.md) · [UI 디자인 시스템](docs/UI_DESIGN_SYSTEM.md) · [현지화 및 진단](docs/LOCALIZATION_AND_DIAGNOSTICS.md) · [테스트](docs/TESTING.md)

## 참고 프로젝트

- [InterceptSuite/ProxyBridge](https://github.com/InterceptSuite/ProxyBridge): 선택한 앱의 TCP와 UDP를 프록시로 보내는 크로스 플랫폼 도구입니다. Windows의 WinDivert 가로채기와 로컬 릴레이, Linux의 eBPF connect 후크와 epoll 릴레이, 포트 판정 비트맵, 대량 연결 처리 방식이 이 프로젝트 투명 엔진의 주요 참고 자료입니다.
- [Ray-lea/Argus](https://github.com/Ray-lea/Argus): 역시 GPUI로 만든 데스크톱 앱입니다. 인터페이스 스타일(촘촘한 표, 개요 카드, 사이드바, 반투명 레이어)은 이 앱을 따랐습니다. [스타일 연구](docs/STYLE_STUDY_AND_REMAINING_WORK.md)(중국어)를 참고하세요.

추가 비교 자료: [프록시 도구 참고 자료](docs/REFERENCES.md)(중국어).

## 라이선스

[MIT](LICENSE) 라이선스로 배포됩니다.
