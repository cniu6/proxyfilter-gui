<div align="center">

<img src="../../crates/proxyfilter/resources/icons/logo-128.png" width="88" height="88" alt="ProxyFilterGUI" />

# ProxyFilterGUI

### Вирішуйте, куди йде трафік кожної програми

Настільний проксі-клієнт із маршрутизацією за програмою, доменом та IP · Windows / Linux / macOS · нативний Rust · без впровадження в процеси

[![Platform](https://img.shields.io/badge/Windows%20%7C%20Linux%20%7C%20macOS-0078d4)](#)
[![Rust](https://img.shields.io/badge/Rust-stable-orange?logo=rust)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-GPUI%20Kit%201.1-6f42c1)](https://gpui-kit.com/)
[![License](https://img.shields.io/badge/License-MIT-blue)](../../LICENSE)

**[Можливості](#можливості) · [Швидкий старт](#швидкий-старт) · [Знімки екрана](#знімки-екрана) · [Рушії](#рушії) · [Командний рядок](#командний-рядок) · [Документація](#документація)**

<p><sub>
  <a href="../../README.md"><img src="https://flagcdn.com/w20/cn.png" alt="CN" /> 简体中文</a> ·
  <a href="README.en.md"><img src="https://flagcdn.com/w20/us.png" alt="US" /> English</a> ·
  <a href="README.zh-TW.md"><img src="https://flagcdn.com/w20/tw.png" alt="TW" /> 繁體中文</a> ·
  <a href="README.ja.md"><img src="https://flagcdn.com/w20/jp.png" alt="JP" /> 日本語</a> ·
  <a href="README.es.md"><img src="https://flagcdn.com/w20/es.png" alt="ES" /> Español</a> ·
  <a href="README.de.md"><img src="https://flagcdn.com/w20/de.png" alt="DE" /> Deutsch</a> ·
  <a href="README.ko.md"><img src="https://flagcdn.com/w20/kr.png" alt="KR" /> 한국어</a> ·
  <a href="README.fr.md"><img src="https://flagcdn.com/w20/fr.png" alt="FR" /> Français</a> ·
  <a href="README.ru.md"><img src="https://flagcdn.com/w20/ru.png" alt="RU" /> Русский</a> ·
  <a href="README.tr.md"><img src="https://flagcdn.com/w20/tr.png" alt="TR" /> Türkçe</a> ·
  <a href="README.pt-BR.md"><img src="https://flagcdn.com/w20/br.png" alt="BR" /> Português (Brasil)</a> ·
  <a href="README.he.md"><img src="https://flagcdn.com/w20/il.png" alt="IL" /> עברית</a> ·
  <a href="README.uk.md"><img src="https://flagcdn.com/w20/ua.png" alt="UA" /> <b>Українська</b></a> ·
  <a href="README.ar.md"><img src="https://flagcdn.com/w20/sa.png" alt="SA" /> العربية</a>
</sub></p>

</div>

<a href="../screenshots/overview-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/overview-dark.png" /><img src="../screenshots/overview-light.png" alt="Огляд трафіку" width="100%" /></picture></a>

Браузер через Гонконг, музика через Токіо, офісна мережа напряму, рекламні домени заблоковані. Одна таблиця правил замість налаштувань проксі в кожній програмі.

| Завдання | Правило |
| --- | --- |
| Закріпити браузер за вузлом | програма = `chrome.exe` → проксі |
| Локальна мережа без проксі | ціль = `192.168.0.0/16` → напряму |
| Заблокувати рекламу й трекери | домен = `*.ads.example.com` → блокувати |
| Завантажувач через другу мережеву карту | програма = `downloader.exe` → інтерфейс |

## Можливості

| | |
| :--- | :--- |
| **Правила** | За програмою, доменом, IP/CIDR, портом і протоколом; порядок перетягуванням. Вихід: напряму, вузол, група, ланцюжок, інтерфейс або блокування, для UDP можна окремо. Лічильники спрацювань і перевірка правил. |
| **Вузли** | SOCKS5, SOCKS4a, HTTP, HTTPS, Shadowsocks, [L2TP / L2TP+IPsec / PPTP VPN](../VPN_NODES.md). Групи, ланцюжки, перевірка затримки та DNS для вузла. |
| **Проксі-порти** | До 32 незалежних входів HTTP/SOCKS із власними вузлом, інтерфейсом, паролем і списком клієнтів. Одним клацанням стає системним проксі. |
| **Кілька мережевих карт** | Прийом на кількох інтерфейсах; вихідні додаються або є резервом за пріоритетом. |
| **Наочність** | Швидкість наживо, підсумки за застосунками та вузлами, журнал з'єднань, топологія. |
| **Запуск під час завантаження** | Служба, що працює до входу в систему, і ваші скрипти під час запуску. |
| **Прибирання** | Після збою видаляються додані маршрути, правила брандмауера та системний проксі. У Windows є суворий режим, типово вимкнений. |
| **Перенесення** | Імпорт та експорт правил у TOML, JSON, Clash YAML, Proxifier PPX; усе налаштування в одному файлі. |
| **Інструменти** | Зайняті порти, перепідключення Wi-Fi, відомості про IP, DNS-запит, перевірка порту, скрипти запуску. |
| **Інтерфейс** | Світла й темна тема за системою, значок у треї, 14 мов. |

## Швидкий старт

### 1. Збирання

Вийшла **версія 0.04**: [сторінка релізу `v0.04`](https://github.com/cniu6/proxyfilter-gui/releases/tag/v0.04). Інсталятори не підписані. Як їх відкрити, описано в розділі [Завантаження та встановлення](../INSTALL.md).

<!-- dl:direct:uk -->

| Система | Зазвичай беруть | Інші формати (портативні тощо) |
| --- | --- | --- |
| Windows 10 / 11 (x64, ARM64); на Win7–8.1 ставиться вебверсія | [windows-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) | [x64 .zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.zip) · [x64 .exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.exe) · [ARM64 .zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.zip) · [ARM64 .exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.exe) |
| Windows 7, 64 біт (інсталятор із браузером) | [windows7-x64-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) | [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.zip) · [.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.exe) |
| Windows 7, 32 біт (інсталятор із браузером) | [windows7-x86-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) | [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.zip) · [.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.exe) |
| macOS Apple Silicon | [macos-arm64.dmg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) | [.pkg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.pkg) · [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable.zip) · [один виконуваний файл](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable) |
| macOS Intel | [macos-x64.dmg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) | [.pkg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.pkg) · [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable.zip) · [один виконуваний файл](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable) |
| Linux x64 | [linux-x64.deb](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) | [.rpm](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.rpm) · [.AppImage](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.AppImage) · [.tar.gz](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable.tar.gz) · [один виконуваний файл](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable) |
| Linux arm64 | [linux-arm64.deb](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) | [.rpm](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.rpm) · [.AppImage](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.AppImage) · [.tar.gz](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable.tar.gz) · [один виконуваний файл](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable) |

Контрольні суми: [SHA256SUMS.txt](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/SHA256SUMS.txt). Усі файли є також на [сторінці релізу v0.04](https://github.com/cniu6/proxyfilter-gui/releases/tag/v0.04). Портативним версіям для Windows 7 потрібен Chrome або Edge.

<!-- dl:end -->

<details>
<summary><b>Дзеркала GitHub для материкового Китаю</b></summary>

<!-- dl:mirror:uk -->

Якщо GitHub працює повільно або недоступний, завантажуйте з цієї таблиці. Посилання йдуть через `gh-proxy.com`; якщо основний інсталятор не завантажується, спробуйте запасні 2 (`gh-proxy.org`), 3 (`ghproxy.net`) або 4 (`ghfast.top`). Для інших форматів замініть домен на початку посилання на один із них. Це сторонні проксі: завжди перевіряйте файл за [SHA256SUMS.txt](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/SHA256SUMS.txt) з GitHub.

| Система | Зазвичай беруть | Інші формати (портативні тощо) |
| --- | --- | --- |
| Windows 10 / 11 (x64, ARM64); на Win7–8.1 ставиться вебверсія | [windows-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe)<br>запасні [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) | [x64 .zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.zip) · [x64 .exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.exe) · [ARM64 .zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.zip) · [ARM64 .exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.exe) |
| Windows 7, 64 біт (інсталятор із браузером) | [windows7-x64-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe)<br>запасні [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) | [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.zip) · [.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.exe) |
| Windows 7, 32 біт (інсталятор із браузером) | [windows7-x86-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe)<br>запасні [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) | [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.zip) · [.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.exe) |
| macOS Apple Silicon | [macos-arm64.dmg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg)<br>запасні [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) | [.pkg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.pkg) · [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable.zip) · [один виконуваний файл](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable) |
| macOS Intel | [macos-x64.dmg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg)<br>запасні [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) | [.pkg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.pkg) · [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable.zip) · [один виконуваний файл](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable) |
| Linux x64 | [linux-x64.deb](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb)<br>запасні [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) | [.rpm](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.rpm) · [.AppImage](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.AppImage) · [.tar.gz](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable.tar.gz) · [один виконуваний файл](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable) |
| Linux arm64 | [linux-arm64.deb](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb)<br>запасні [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) | [.rpm](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.rpm) · [.AppImage](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.AppImage) · [.tar.gz](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable.tar.gz) · [один виконуваний файл](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable) |

<!-- dl:end -->

</details>

Також можна зібрати з вихідного коду:

Встановіть свіжий stable Rust (`rustup update stable`). Для Windows потрібні інструменти MSVC, для macOS потрібен Xcode.

```bash
git clone https://github.com/cniu6/proxyfilter-gui.git
cd proxyfilter-gui
cargo build --locked --release -p proxyfilter
./target/release/proxyfilter        # Windows: .\target\release\proxyfilter.exe
```

Для TUN або WinDivert у Windows скористайтеся скриптом пакування: він завантажує та перевіряє драйвери (`cargo build` їх не містить):

```powershell
powershell -File installer/build.ps1 -Arch x64 -PortableOnly
```

<details>
<summary>Бібліотеки розробки в Linux (Debian / Ubuntu)</summary>

```bash
sudo apt-get install -y build-essential pkg-config libfontconfig1-dev libfreetype6-dev \
  libsqlite3-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev \
  libxcb1-dev libxcb-render0-dev libxcb-shm0-dev libvulkan-dev libasound2-dev
```

</details>

### 2. Три кроки

1. Додайте вузол на сторінці **Вузли**.
2. Додайте правила на сторінці **Правила**. Решта трафіку йде за останнім типовим правилом, спочатку напряму.
3. Виберіть режим на сторінці **Рушії** та запустіть.

- **Усі програми:** TUN. Потрібні права адміністратора або root, програми налаштовувати не треба.
- **Без підвищення прав:** локальний проксі-порт, у програмах вкажіть `127.0.0.1:8765` (HTTP або SOCKS5).

Під час першого запуску рушій зупинений: порти не відкриваються, системний проксі, маршрути та DNS не змінюються.

## Знімки екрана

Справжні вікна Linux (інтерфейс спрощеною китайською), демонстраційні дані, 2026-12-25. Зображення слідують темі GitHub; клацання відкриває оригінал 2720×1720.

<table>
  <tr>
    <td width="50%" align="center"><a href="../screenshots/rules-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/rules-dark.png" /><img src="../screenshots/rules-light.png" alt="Правила" width="100%" /></picture></a><br /><b>Правила</b></td>
    <td width="50%" align="center"><a href="../screenshots/connections-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/connections-dark.png" /><img src="../screenshots/connections-light.png" alt="З'єднання" width="100%" /></picture></a><br /><b>З'єднання</b></td>
  </tr>
  <tr>
    <td width="50%" align="center"><a href="../screenshots/proxies-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/proxies-dark.png" /><img src="../screenshots/proxies-light.png" alt="Вузли" width="100%" /></picture></a><br /><b>Вузли</b></td>
    <td width="50%" align="center"><a href="../screenshots/ports-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/ports-dark.png" /><img src="../screenshots/ports-light.png" alt="Проксі-порти" width="100%" /></picture></a><br /><b>Проксі-порти</b></td>
  </tr>
</table>

<details>
<summary><b>Інші сторінки</b></summary>

#### Рушії

<a href="../screenshots/engines-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/engines-dark.png" /><img src="../screenshots/engines-light.png" alt="Рушії" width="100%" /></picture></a>

#### Захист

<a href="../screenshots/protection-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/protection-dark.png" /><img src="../screenshots/protection-light.png" alt="Захист" width="100%" /></picture></a>

#### Налаштування

<a href="../screenshots/settings-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/settings-dark.png" /><img src="../screenshots/settings-light.png" alt="Налаштування" width="100%" /></picture></a>

</details>

<details>
<summary><b>Вікно й трей у macOS та Linux</b></summary>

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

Знімки macOS зроблені на машині GitHub 2026-12-24. Ще вікна Linux: [Проксі-порти](../screenshots/platforms/linux-ports-select.png) · [Проксі-порти (compact)](../screenshots/platforms/linux-ports-compact-dark.png) · [Рушії](../screenshots/platforms/linux-requirements.png)

</details>

## Рушії

Обирається один основний рушій; локальний проксі-порт і правила брандмауера Windows можуть працювати разом із ним. Жоден режим не завантажує DLL в інші програми й не використовує Winsock LSP.

| Режим | Система | Що потрібно |
| :--- | :--- | :--- |
| **Локальний проксі-порт** | Windows · Linux · macOS | Без підвищення прав |
| **Віртуальна карта TUN** (радимо) | Windows · Linux · macOS | Адмін/root. У Windows потрібен `wintun.dll` |
| Перехоплення WinDivert | Windows | Адмін і драйвер WinDivert |
| Перенаправлення nftables | Linux | root, `nft` і `iproute2` |
| Перенаправлення eBPF | Linux | root, cgroup v2, ядро 5.14+ |
| Перенаправлення pf | macOS | root, лише TCP |
| Network Extension | macOS | Розширення треба підписати й зібрати самому |
| Правила брандмауера | Windows | Адмін. Лише блокує або дозволяє |
| Фільтрувальний драйвер NDIS | Windows | Адмін; драйвер WinpkFilter у комплекті (лише некомерційне використання) |
| Шлюз локальної мережі | Linux | root, `nft` і `iproute2`. Лише інші пристрої, для яких ця машина є шлюзом; вимкнений, доки не вибраний |

Обмеження режимів: [Рушії та маршрутизація](../ENGINES_AND_ROUTING.md).

## Командний рядок

Вбудовані підкоманди виводять JSON і приховують паролі; їх можуть викликати скрипти та ШІ-агенти.

```bash
# Показати стан
proxyfilter status
# Додати вузол
proxyfilter proxies add --name hk --protocol socks5 --host 127.0.0.1 --port 1080
# Спрямувати програму через нього
proxyfilter rules add --action proxy:<ID> --process chrome.exe
# Перевірити, яке правило спрацює для домену
proxyfilter rules test --domain api.github.com
# Запуск без вікна
proxyfilter --headless
```

Повний опис: [посібник для агентів](../../agent-readme.md).

## Дані та безпека

- Налаштування лежать у `%LOCALAPPDATA%\ProxyFilterGUI` (Windows), `~/.local/share/proxyfiltergui` (Linux) або `~/Library/Application Support/ProxyFilterGUI` (macOS). Змінюється через `--data-dir`.
- У налаштуваннях зберігаються паролі вузлів; можна ввімкнути шифрування. Експортовані файли перенесення не зашифровані.
- Збірки не підписані. Відомості про версію й контрольна сума читаються лише з GitHub, напряму або через ваш проксі. Якщо пряме завантаження пакета не вдається, використовуються вбудовані сторонні дзеркала, а файл усе одно звіряється із сумою з GitHub. Щоб обійтися без дзеркал, впишіть у поле проксі на сторінці оновлення `direct` або свій проксі.

## Стан

Версія 0.04, у розробці. Перехоплення WinDivert, розширення macOS і робота з кількома картами не перевірені на реальному обладнанні. Усі переклади, крім китайського, англійського та японського, машинні й не вичитані.

## Документація

[Покажчик](../INDEX.md) · [Завантаження та встановлення](../INSTALL.md) · [Рушії та маршрутизація](../ENGINES_AND_ROUTING.md) · [Сторінка правил](../RULES_PAGE.md) · [Проксі-порти](../PROXY_PORTS.md) · [Інструменти](../QUICK_TOOLS.md) · [Архітектура](../ARCHITECTURE.md) · [Збирання й тести](../TESTING.md)

Документи проєкту переважно китайською.

## Участь

Перед комітом прочитайте [правила розробки](../../CLAUDE.md) і виконайте:

```bash
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace --all-targets
```

```text
crates/proxyfilter-core     налаштування, рушій правил, формати, статистика
crates/proxyfilter-engine   прийом і пересилання, рушії для кожної ОС
crates/proxyfilter          інтерфейс, CLI, служба
```

## Джерела та ліцензія

Прозорі рушії спираються на [ProxyBridge](https://github.com/InterceptSuite/ProxyBridge), оформлення на [Argus](https://github.com/Ray-lea/Argus).

Ліцензія [MIT](../../LICENSE).
