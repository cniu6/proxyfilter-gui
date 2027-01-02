<div align="center">

<img src="../../crates/proxyfilter/resources/icons/logo-128.png" width="88" height="88" alt="ProxyFilterGUI" />

# ProxyFilterGUI

### Bestimmen Sie, wohin der Verkehr jedes Programms geht

Desktop-Proxyclient mit Routing nach Programm, Domain und IP · Windows / Linux / macOS · natives Rust · keine Prozessinjektion

[![Platform](https://img.shields.io/badge/Windows%20%7C%20Linux%20%7C%20macOS-0078d4)](#)
[![Rust](https://img.shields.io/badge/Rust-stable-orange?logo=rust)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-GPUI%20Kit%201.1-6f42c1)](https://gpui-kit.com/)
[![License](https://img.shields.io/badge/License-MIT-blue)](../../LICENSE)

**[Funktionen](#funktionen) · [Schnellstart](#schnellstart) · [Bildschirmfotos](#bildschirmfotos) · [Engines](#engines) · [Kommandozeile](#kommandozeile) · [Dokumentation](#dokumentation)**

<p><sub>
  <a href="../../README.md"><img src="https://flagcdn.com/w20/cn.png" alt="CN" /> 简体中文</a> ·
  <a href="README.en.md"><img src="https://flagcdn.com/w20/us.png" alt="US" /> English</a> ·
  <a href="README.zh-TW.md"><img src="https://flagcdn.com/w20/tw.png" alt="TW" /> 繁體中文</a> ·
  <a href="README.ja.md"><img src="https://flagcdn.com/w20/jp.png" alt="JP" /> 日本語</a> ·
  <a href="README.es.md"><img src="https://flagcdn.com/w20/es.png" alt="ES" /> Español</a> ·
  <a href="README.de.md"><img src="https://flagcdn.com/w20/de.png" alt="DE" /> <b>Deutsch</b></a> ·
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

<a href="../screenshots/overview-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/overview-dark.png" /><img src="../screenshots/overview-light.png" alt="Verkehrsübersicht" width="100%" /></picture></a>

Browser über Hongkong, Musik über Tokio, Firmennetz direkt, Werbedomains gesperrt. Eine Regeltabelle statt Proxy-Einstellungen in jedem Programm.

| Ziel | Regel |
| --- | --- |
| Browser an einen Knoten binden | Programm = `chrome.exe` → Proxy |
| LAN ohne Proxy | Ziel = `192.168.0.0/16` → direkt |
| Werbung und Tracker sperren | Domain = `*.ads.example.com` → sperren |
| Downloader über die zweite Netzwerkkarte | Programm = `downloader.exe` → Schnittstelle |

## Funktionen

| | |
| :--- | :--- |
| **Routingregeln** | Nach Programm, Domain, IP/CIDR, Port und Protokoll; Reihenfolge per Ziehen. Ausgang: direkt, Knoten, Gruppe, Kette, Schnittstelle oder Sperre, UDP separat einstellbar. Trefferzähler und Regeltest. |
| **Proxyknoten** | SOCKS5, SOCKS4a, HTTP, HTTPS, Shadowsocks, [L2TP / L2TP+IPsec / PPTP VPN](../VPN_NODES.md). Gruppen, Ketten, Latenztest und DNS je Knoten. |
| **Proxyports** | Bis zu 32 eigenständige HTTP/SOCKS-Eingänge mit eigenem Knoten, Schnittstelle, Passwort und Client-Freigabe. Per Klick als Systemproxy. |
| **Mehrere Netzwerkkarten** | Auf mehreren Schnittstellen lauschen; ausgehende bündeln oder als geordnete Reserve nutzen. |
| **Überblick** | Live-Geschwindigkeit, Summen je App und Knoten, Verbindungsprotokoll, Topologie. |
| **Start beim Booten** | Dienst vor der Anmeldung registrieren und eigene Skripte beim Start ausführen. |
| **Räumt auf** | Nach einem Absturz werden angelegte Routen, Firewall-Einträge und Systemproxy entfernt. Unter Windows gibt es einen strengen Modus, standardmäßig aus. |
| **Umzug** | Regeln als TOML, JSON, Clash YAML oder Proxifier PPX im- und exportieren; alles in eine Datei packen. |
| **Werkzeuge** | Portbelegung, WLAN-Wiederverbindung, IP-Info, DNS-Abfrage, Portprüfung, Startskripte. |
| **Oberfläche** | Hell und dunkel nach System, Tray-Symbol, 14 Sprachen. |

## Schnellstart

### 1. Bauen

**Version 0.04** ist da: [Release-Seite `v0.04`](https://github.com/cniu6/proxyfilter-gui/releases/tag/v0.04). Meist nimmt man [windows-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) (Windows), [macos-arm64.dmg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) (Apple Silicon; [Intel](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg)) oder [linux-x64.deb](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) (Debian / Ubuntu x64). Die Installationsprogramme sind unsigniert. [Download und Installation](../INSTALL.md) nennt alle Dateien und die Prüfung. Du kannst auch aus dem Quellcode bauen:

Neuestes stabiles Rust installieren (`rustup update stable`). Windows braucht die MSVC-Buildtools, macOS Xcode.

```bash
git clone https://github.com/cniu6/proxyfilter-gui.git
cd proxyfilter-gui
cargo build --locked --release -p proxyfilter
./target/release/proxyfilter        # Windows: .\target\release\proxyfilter.exe
```

Für TUN oder WinDivert unter Windows das Paketskript verwenden, das die Treiber lädt und prüft (`cargo build` liefert keine):

```powershell
powershell -File installer/build.ps1 -Arch x64 -PortableOnly
```

<details>
<summary>Entwicklungsbibliotheken unter Linux (Debian / Ubuntu)</summary>

```bash
sudo apt-get install -y build-essential pkg-config libfontconfig1-dev libfreetype6-dev \
  libsqlite3-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev \
  libxcb1-dev libxcb-render0-dev libxcb-shm0-dev libvulkan-dev libasound2-dev
```

</details>

### 2. Drei Schritte

1. Auf der Seite **Proxyknoten** den Knoten anlegen.
2. Auf der Seite **Routingregeln** Regeln anlegen. Alles andere folgt der letzten Standardregel, anfangs direkt.
3. Auf der Seite **Engines** einen Modus wählen und starten.

- **Alle Programme:** TUN verwenden. Braucht Administrator oder root, die Programme brauchen keine Einstellung.
- **Ohne erhöhte Rechte:** den lokalen Proxyport nutzen und Programme auf `127.0.0.1:8765` (HTTP oder SOCKS5) richten.

Beim ersten Start ist die Engine gestoppt: kein offener Port, Systemproxy, Routen und DNS bleiben unverändert.

## Bildschirmfotos

Echte Linux-Fenster (Oberfläche in vereinfachtem Chinesisch) mit Demodaten, Stand 2026-12-25. Die Bilder folgen dem GitHub-Farbschema; Klick öffnet das Original in 2720×1720.

<table>
  <tr>
    <td width="50%" align="center"><a href="../screenshots/rules-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/rules-dark.png" /><img src="../screenshots/rules-light.png" alt="Routingregeln" width="100%" /></picture></a><br /><b>Routingregeln</b></td>
    <td width="50%" align="center"><a href="../screenshots/connections-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/connections-dark.png" /><img src="../screenshots/connections-light.png" alt="Verbindungen" width="100%" /></picture></a><br /><b>Verbindungen</b></td>
  </tr>
  <tr>
    <td width="50%" align="center"><a href="../screenshots/proxies-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/proxies-dark.png" /><img src="../screenshots/proxies-light.png" alt="Proxyknoten" width="100%" /></picture></a><br /><b>Proxyknoten</b></td>
    <td width="50%" align="center"><a href="../screenshots/ports-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/ports-dark.png" /><img src="../screenshots/ports-light.png" alt="Proxyports" width="100%" /></picture></a><br /><b>Proxyports</b></td>
  </tr>
</table>

<details>
<summary><b>Weitere Seiten</b></summary>

#### Engines

<a href="../screenshots/engines-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/engines-dark.png" /><img src="../screenshots/engines-light.png" alt="Engines" width="100%" /></picture></a>

#### Schutz

<a href="../screenshots/protection-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/protection-dark.png" /><img src="../screenshots/protection-light.png" alt="Schutz" width="100%" /></picture></a>

#### Einstellungen

<a href="../screenshots/settings-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/settings-dark.png" /><img src="../screenshots/settings-light.png" alt="Einstellungen" width="100%" /></picture></a>

</details>

<details>
<summary><b>Fenster und Tray unter macOS und Linux</b></summary>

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

Die macOS-Bilder stammen von einem macOS-Rechner bei GitHub, 2026-12-24. Weitere Linux-Fenster: [Proxyports](../screenshots/platforms/linux-ports-select.png) · [Proxyports (compact)](../screenshots/platforms/linux-ports-compact-dark.png) · [Engines](../screenshots/platforms/linux-requirements.png)

</details>

## Engines

Eine Haupt-Engine wählen; lokaler Proxyport und Windows-Firewallregeln können parallel laufen. Kein Modus lädt eine DLL in andere Programme oder nutzt einen Winsock LSP.

| Modus | System | Voraussetzung |
| :--- | :--- | :--- |
| **Lokaler Proxyport** | Windows · Linux · macOS | Keine erhöhten Rechte |
| **Virtuelle TUN-Karte** (empfohlen) | Windows · Linux · macOS | Admin/root. Windows braucht `wintun.dll` |
| WinDivert | Windows | Admin und WinDivert-Treiber |
| nftables-Umleitung | Linux | root, `nft` und `iproute2` |
| eBPF-Umleitung | Linux | root, cgroup v2, Kernel 5.14+ |
| pf-Umleitung | macOS | root, nur TCP |
| Network Extension | macOS | Systemerweiterung selbst signieren und packen |
| Windows-Firewallregeln | Windows | Admin. Sperrt oder erlaubt, leitet nicht weiter |
| NDIS-Filtertreiber | Windows | Admin; WinpkFilter-Treiber liegt bei (nur nichtkommerzielle Nutzung) |
| LAN-Gateway | Linux | root, `nft` und `iproute2`. Nur andere Geräte, die diesen Rechner als Gateway nutzen; erst nach Auswahl aktiv |

Grenzen der Modi: [Engines und Routing](../ENGINES_AND_ROUTING.md).

## Kommandozeile

Eingebaute Unterbefehle geben JSON aus und verbergen Passwörter; Skripte und KI-Agenten können sie direkt aufrufen.

```bash
# Status anzeigen
proxyfilter status
# Knoten hinzufügen
proxyfilter proxies add --name hk --protocol socks5 --host 127.0.0.1 --port 1080
# Ein Programm darüber leiten
proxyfilter rules add --action proxy:<ID> --process chrome.exe
# Prüfen, welche Regel eine Domain trifft
proxyfilter rules test --domain api.github.com
# Ohne Fenster starten
proxyfilter --headless
```

Vollständige Referenz: [Agentenleitfaden](../../agent-readme.md).

## Daten und Sicherheit

- Einstellungen liegen in `%LOCALAPPDATA%\ProxyFilterGUI` (Windows), `~/.local/share/proxyfiltergui` (Linux) oder `~/Library/Application Support/ProxyFilterGUI` (macOS). Ändern mit `--data-dir`.
- Die Konfiguration enthält Knotenpasswörter; Verschlüsselung lässt sich in den Einstellungen aktivieren. Exportierte Umzugsdateien sind Klartext.
- Die Builds sind unsigniert. Versionsangaben und Prüfsumme kommen ausschließlich von GitHub, direkt oder über den eigenen Proxy. Scheitert der direkte Download, werden eingebaute Spiegel Dritter genutzt; die Datei wird weiterhin gegen die Prüfsumme von GitHub geprüft. Wer keine Spiegel will, trägt im Proxyfeld der Updateseite `direct` oder einen eigenen Proxy ein.

## Stand

Version 0.04, in Entwicklung. WinDivert, die macOS-Systemerweiterung und mehrere Netzwerkkarten sind nicht auf echter Hardware geprüft. Übersetzungen außer Chinesisch, Englisch und Japanisch sind maschinell und ungeprüft.

## Dokumentation

[Übersicht](../INDEX.md) · [Download und Installation](../INSTALL.md) · [Engines und Routing](../ENGINES_AND_ROUTING.md) · [Regelseite](../RULES_PAGE.md) · [Proxyports](../PROXY_PORTS.md) · [Werkzeuge](../QUICK_TOOLS.md) · [Architektur](../ARCHITECTURE.md) · [Bauen und Testen](../TESTING.md)

Die Projektdokumente sind überwiegend chinesisch.

## Mitwirken

Vor dem Commit die [Entwicklungsregeln](../../CLAUDE.md) lesen und ausführen:

```bash
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace --all-targets
```

```text
crates/proxyfilter-core     Konfiguration, Regel-Engine, Formate, Statistik
crates/proxyfilter-engine   Lauschen, Weiterleiten, Engines je System
crates/proxyfilter          Oberfläche, CLI, Dienst
```

## Quellen und Lizenz

Die transparenten Engines orientieren sich an [ProxyBridge](https://github.com/InterceptSuite/ProxyBridge), das Aussehen an [Argus](https://github.com/Ray-lea/Argus).

[MIT](../../LICENSE)-Lizenz.
