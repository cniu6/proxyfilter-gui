<div align="center">

<img src="../../crates/proxyfilter/resources/icons/logo-128.png" width="88" height="88" alt="ProxyFilterGUI" />

# ProxyFilterGUI

### Решайте, куда идёт трафик каждой программы

Настольный прокси-клиент с маршрутизацией по программе, домену и IP · Windows / Linux / macOS · нативный Rust · без внедрения в процессы

[![Platform](https://img.shields.io/badge/Windows%20%7C%20Linux%20%7C%20macOS-0078d4)](#)
[![Rust](https://img.shields.io/badge/Rust-stable-orange?logo=rust)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-GPUI%20Kit%201.1-6f42c1)](https://gpui-kit.com/)
[![License](https://img.shields.io/badge/License-MIT-blue)](../../LICENSE)

**[Возможности](#возможности) · [Быстрый старт](#быстрый-старт) · [Снимки экрана](#снимки-экрана) · [Движки](#движки) · [Командная строка](#командная-строка) · [Документация](#документация)**

<p><sub>
  <a href="../../README.md"><img src="https://flagcdn.com/w20/cn.png" alt="CN" /> 简体中文</a> ·
  <a href="README.en.md"><img src="https://flagcdn.com/w20/us.png" alt="US" /> English</a> ·
  <a href="README.zh-TW.md"><img src="https://flagcdn.com/w20/tw.png" alt="TW" /> 繁體中文</a> ·
  <a href="README.ja.md"><img src="https://flagcdn.com/w20/jp.png" alt="JP" /> 日本語</a> ·
  <a href="README.es.md"><img src="https://flagcdn.com/w20/es.png" alt="ES" /> Español</a> ·
  <a href="README.de.md"><img src="https://flagcdn.com/w20/de.png" alt="DE" /> Deutsch</a> ·
  <a href="README.ko.md"><img src="https://flagcdn.com/w20/kr.png" alt="KR" /> 한국어</a> ·
  <a href="README.fr.md"><img src="https://flagcdn.com/w20/fr.png" alt="FR" /> Français</a> ·
  <a href="README.ru.md"><img src="https://flagcdn.com/w20/ru.png" alt="RU" /> <b>Русский</b></a> ·
  <a href="README.tr.md"><img src="https://flagcdn.com/w20/tr.png" alt="TR" /> Türkçe</a> ·
  <a href="README.pt-BR.md"><img src="https://flagcdn.com/w20/br.png" alt="BR" /> Português (Brasil)</a> ·
  <a href="README.he.md"><img src="https://flagcdn.com/w20/il.png" alt="IL" /> עברית</a> ·
  <a href="README.uk.md"><img src="https://flagcdn.com/w20/ua.png" alt="UA" /> Українська</a> ·
  <a href="README.ar.md"><img src="https://flagcdn.com/w20/sa.png" alt="SA" /> العربية</a>
</sub></p>

</div>

<a href="../screenshots/overview-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/overview-dark.png" /><img src="../screenshots/overview-light.png" alt="Обзор трафика" width="100%" /></picture></a>

Браузер через Гонконг, музыка через Токио, офисная сеть напрямую, рекламные домены заблокированы. Одна таблица правил вместо настроек прокси в каждой программе.

| Задача | Правило |
| --- | --- |
| Закрепить браузер за узлом | программа = `chrome.exe` → прокси |
| Локальная сеть без прокси | цель = `192.168.0.0/16` → напрямую |
| Заблокировать рекламу и трекеры | домен = `*.ads.example.com` → блокировать |
| Загрузчик через вторую сетевую карту | программа = `downloader.exe` → интерфейс |

## Возможности

| | |
| :--- | :--- |
| **Правила** | По программе, домену, IP/CIDR, порту и протоколу; порядок перетаскиванием. Выход: напрямую, узел, группа, цепочка, интерфейс или блокировка, для UDP можно задать отдельно. Счётчики срабатываний и проверка правил. |
| **Узлы** | SOCKS5, SOCKS4a, HTTP, HTTPS, Shadowsocks, [L2TP / L2TP+IPsec / PPTP VPN](../VPN_NODES.md). Группы, цепочки, проверка задержки и DNS для узла. |
| **Прокси-порты** | До 32 независимых входов HTTP/SOCKS со своими узлом, интерфейсом, паролем и списком клиентов. Один щелчок делает порт системным прокси. |
| **Несколько сетевых карт** | Приём на нескольких интерфейсах; исходящие суммируются или служат резервом по приоритету. |
| **Наглядность** | Скорость в реальном времени, итоги по приложениям и узлам, журнал соединений, топология. |
| **Запуск при загрузке** | Служба, работающая до входа в систему, и ваши скрипты при запуске. |
| **Уборка** | После сбоя удаляются добавленные маршруты, правила брандмауэра и системный прокси. В Windows есть строгий режим, по умолчанию выключен. |
| **Перенос** | Импорт и экспорт правил в TOML, JSON, Clash YAML, Proxifier PPX; вся настройка в одном файле. |
| **Инструменты** | Занятые порты, переподключение Wi-Fi, сведения об IP, DNS-запрос, проверка порта, скрипты запуска. |
| **Интерфейс** | Светлая и тёмная тема по системе, значок в трее, 14 языков. |

## Быстрый старт

### 1. Сборка

Вышла **версия 0.04**: [страница релиза `v0.04`](https://github.com/cniu6/proxyfilter-gui/releases/tag/v0.04). Установщики не подписаны. Как их открыть, описано в разделе [Загрузка и установка](../INSTALL.md).

<!-- dl:direct:ru -->

| Система | Обычно берут | Другие форматы (портативные и пр.) |
| --- | --- | --- |
| Windows 10 / 11 (x64, ARM64); на Win7–8.1 ставится веб-версия | [windows-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) | [x64 .zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.zip) · [x64 .exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.exe) · [ARM64 .zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.zip) · [ARM64 .exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.exe) |
| Windows 7, 64 бит (установщик с браузером) | [windows7-x64-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) | [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.zip) · [.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.exe) |
| Windows 7, 32 бит (установщик с браузером) | [windows7-x86-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) | [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.zip) · [.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.exe) |
| macOS Apple Silicon | [macos-arm64.dmg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) | [.pkg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.pkg) · [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable.zip) · [один исполняемый файл](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable) |
| macOS Intel | [macos-x64.dmg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) | [.pkg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.pkg) · [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable.zip) · [один исполняемый файл](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable) |
| Linux x64 | [linux-x64.deb](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) | [.rpm](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.rpm) · [.AppImage](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.AppImage) · [.tar.gz](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable.tar.gz) · [один исполняемый файл](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable) |
| Linux arm64 | [linux-arm64.deb](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) | [.rpm](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.rpm) · [.AppImage](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.AppImage) · [.tar.gz](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable.tar.gz) · [один исполняемый файл](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable) |

Контрольные суммы: [SHA256SUMS.txt](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/SHA256SUMS.txt). Все файлы есть и на [странице релиза v0.04](https://github.com/cniu6/proxyfilter-gui/releases/tag/v0.04). Портативным версиям для Windows 7 нужен Chrome или Edge.

<!-- dl:end -->

<details>
<summary><b>Зеркала GitHub для материкового Китая</b></summary>

<!-- dl:mirror:ru -->

Если GitHub работает медленно или недоступен, скачивайте из этой таблицы. Ссылки идут через `gh-proxy.com`; если основной установщик не скачивается, попробуйте запасные 2 (`gh-proxy.org`), 3 (`ghproxy.net`) или 4 (`ghfast.top`). Для других форматов замените домен в начале ссылки на один из них. Это сторонние прокси: всегда проверяйте файл по [SHA256SUMS.txt](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/SHA256SUMS.txt) с GitHub.

| Система | Обычно берут | Другие форматы (портативные и пр.) |
| --- | --- | --- |
| Windows 10 / 11 (x64, ARM64); на Win7–8.1 ставится веб-версия | [windows-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe)<br>запасные [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) | [x64 .zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.zip) · [x64 .exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.exe) · [ARM64 .zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.zip) · [ARM64 .exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.exe) |
| Windows 7, 64 бит (установщик с браузером) | [windows7-x64-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe)<br>запасные [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) | [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.zip) · [.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.exe) |
| Windows 7, 32 бит (установщик с браузером) | [windows7-x86-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe)<br>запасные [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) | [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.zip) · [.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.exe) |
| macOS Apple Silicon | [macos-arm64.dmg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg)<br>запасные [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) | [.pkg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.pkg) · [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable.zip) · [один исполняемый файл](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable) |
| macOS Intel | [macos-x64.dmg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg)<br>запасные [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) | [.pkg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.pkg) · [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable.zip) · [один исполняемый файл](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable) |
| Linux x64 | [linux-x64.deb](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb)<br>запасные [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) | [.rpm](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.rpm) · [.AppImage](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.AppImage) · [.tar.gz](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable.tar.gz) · [один исполняемый файл](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable) |
| Linux arm64 | [linux-arm64.deb](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb)<br>запасные [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) | [.rpm](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.rpm) · [.AppImage](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.AppImage) · [.tar.gz](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable.tar.gz) · [один исполняемый файл](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable) |

<!-- dl:end -->

</details>

Также можно собрать из исходников:

Установите свежий stable Rust (`rustup update stable`). Для Windows нужны инструменты MSVC, для macOS нужен Xcode.

```bash
git clone https://github.com/cniu6/proxyfilter-gui.git
cd proxyfilter-gui
cargo build --locked --release -p proxyfilter
./target/release/proxyfilter        # Windows: .\target\release\proxyfilter.exe
```

Для TUN или WinDivert в Windows используйте скрипт упаковки: он скачивает и проверяет драйверы (`cargo build` их не включает):

```powershell
powershell -File installer/build.ps1 -Arch x64 -PortableOnly
```

<details>
<summary>Библиотеки разработки в Linux (Debian / Ubuntu)</summary>

```bash
sudo apt-get install -y build-essential pkg-config libfontconfig1-dev libfreetype6-dev \
  libsqlite3-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev \
  libxcb1-dev libxcb-render0-dev libxcb-shm0-dev libvulkan-dev libasound2-dev
```

</details>

### 2. Три шага

1. Добавьте узел на странице **Узлы**.
2. Добавьте правила на странице **Правила**. Остальной трафик идёт по последнему правилу по умолчанию, сначала напрямую.
3. Выберите режим на странице **Движки** и запустите.

- **Все программы:** TUN. Нужны права администратора или root, настраивать программы не надо.
- **Без повышения прав:** локальный прокси-порт, в программах укажите `127.0.0.1:8765` (HTTP или SOCKS5).

При первом запуске движок остановлен: порты не открываются, системный прокси, маршруты и DNS не меняются.

## Снимки экрана

Настоящие окна Linux (интерфейс на упрощённом китайском), демонстрационные данные, 2026-12-25. Картинки следуют теме GitHub; щелчок открывает оригинал 2720×1720.

<table>
  <tr>
    <td width="50%" align="center"><a href="../screenshots/rules-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/rules-dark.png" /><img src="../screenshots/rules-light.png" alt="Правила" width="100%" /></picture></a><br /><b>Правила</b></td>
    <td width="50%" align="center"><a href="../screenshots/connections-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/connections-dark.png" /><img src="../screenshots/connections-light.png" alt="Соединения" width="100%" /></picture></a><br /><b>Соединения</b></td>
  </tr>
  <tr>
    <td width="50%" align="center"><a href="../screenshots/proxies-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/proxies-dark.png" /><img src="../screenshots/proxies-light.png" alt="Узлы" width="100%" /></picture></a><br /><b>Узлы</b></td>
    <td width="50%" align="center"><a href="../screenshots/ports-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/ports-dark.png" /><img src="../screenshots/ports-light.png" alt="Прокси-порты" width="100%" /></picture></a><br /><b>Прокси-порты</b></td>
  </tr>
</table>

<details>
<summary><b>Другие страницы</b></summary>

#### Движки

<a href="../screenshots/engines-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/engines-dark.png" /><img src="../screenshots/engines-light.png" alt="Движки" width="100%" /></picture></a>

#### Защита

<a href="../screenshots/protection-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/protection-dark.png" /><img src="../screenshots/protection-light.png" alt="Защита" width="100%" /></picture></a>

#### Настройки

<a href="../screenshots/settings-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/settings-dark.png" /><img src="../screenshots/settings-light.png" alt="Настройки" width="100%" /></picture></a>

</details>

<details>
<summary><b>Окно и трей в macOS и Linux</b></summary>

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

Снимки macOS сделаны на машине GitHub 2026-12-24. Ещё окна Linux: [Прокси-порты](../screenshots/platforms/linux-ports-select.png) · [Прокси-порты (compact)](../screenshots/platforms/linux-ports-compact-dark.png) · [Движки](../screenshots/platforms/linux-requirements.png)

</details>

## Движки

Выбирается один основной движок; локальный прокси-порт и правила брандмауэра Windows могут работать вместе с ним. Ни один режим не загружает DLL в другие программы и не использует Winsock LSP.

| Режим | Система | Что нужно |
| :--- | :--- | :--- |
| **Локальный прокси-порт** | Windows · Linux · macOS | Без повышения прав |
| **Виртуальная карта TUN** (советуем) | Windows · Linux · macOS | Админ/root. В Windows нужен `wintun.dll` |
| Перехват WinDivert | Windows | Админ и драйвер WinDivert |
| Перенаправление nftables | Linux | root, `nft` и `iproute2` |
| Перенаправление eBPF | Linux | root, cgroup v2, ядро 5.14+ |
| Перенаправление pf | macOS | root, только TCP |
| Network Extension | macOS | Расширение нужно подписать и собрать самому |
| Правила брандмауэра | Windows | Админ. Только блокирует или разрешает |
| Фильтрующий драйвер NDIS | Windows | Админ; драйвер WinpkFilter в комплекте (только некоммерческое использование) |
| Шлюз локальной сети | Linux | root, `nft` и `iproute2`. Только другие устройства, для которых эта машина — шлюз; выключен, пока не выбран |

Ограничения режимов: [Движки и маршрутизация](../ENGINES_AND_ROUTING.md).

## Командная строка

Встроенные подкоманды выводят JSON и скрывают пароли; их могут вызывать скрипты и ИИ-агенты.

```bash
# Показать состояние
proxyfilter status
# Добавить узел
proxyfilter proxies add --name hk --protocol socks5 --host 127.0.0.1 --port 1080
# Направить программу через него
proxyfilter rules add --action proxy:<ID> --process chrome.exe
# Проверить, какое правило сработает для домена
proxyfilter rules test --domain api.github.com
# Запуск без окна
proxyfilter --headless
```

Полное описание: [руководство для агентов](../../agent-readme.md).

## Данные и безопасность

- Настройки лежат в `%LOCALAPPDATA%\ProxyFilterGUI` (Windows), `~/.local/share/proxyfiltergui` (Linux) или `~/Library/Application Support/ProxyFilterGUI` (macOS). Меняется через `--data-dir`.
- В настройках хранятся пароли узлов; можно включить шифрование. Экспортированные файлы переноса не зашифрованы.
- Сборки не подписаны. Сведения о версии и контрольная сумма читаются только с GitHub, напрямую или через ваш прокси. Если прямая загрузка пакета не удаётся, используются встроенные сторонние зеркала, а файл всё равно сверяется с суммой с GitHub. Чтобы обойтись без зеркал, впишите в поле прокси на странице обновления `direct` или свой прокси.

## Состояние

Версия 0.04, в разработке. Перехват WinDivert, расширение macOS и работа с несколькими картами не проверены на реальном оборудовании. Все переводы, кроме китайского, английского и японского, машинные и не вычитаны.

## Документация

[Указатель](../INDEX.md) · [Загрузка и установка](../INSTALL.md) · [Движки и маршрутизация](../ENGINES_AND_ROUTING.md) · [Страница правил](../RULES_PAGE.md) · [Прокси-порты](../PROXY_PORTS.md) · [Инструменты](../QUICK_TOOLS.md) · [Архитектура](../ARCHITECTURE.md) · [Сборка и тесты](../TESTING.md)

Документы проекта в основном на китайском.

## Участие

Перед коммитом прочтите [правила разработки](../../CLAUDE.md) и выполните:

```bash
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace --all-targets
```

```text
crates/proxyfilter-core     настройки, движок правил, форматы, статистика
crates/proxyfilter-engine   приём и пересылка, движки для каждой ОС
crates/proxyfilter          интерфейс, CLI, служба
```

## Источники и лицензия

Прозрачные движки опираются на [ProxyBridge](https://github.com/InterceptSuite/ProxyBridge), оформление на [Argus](https://github.com/Ray-lea/Argus).

Лицензия [MIT](../../LICENSE).
