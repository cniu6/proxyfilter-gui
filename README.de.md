<div align="center">

<img src="crates/proxyfilter/resources/icons/logo-128.png" width="80" height="80" alt="ProxyFilterGUI Logo" />

# ProxyFilterGUI

**Schlanker, moderner, plattformübergreifender Desktop-Proxy-Router in nativem Rust mit transparenter Aufteilung des Datenverkehrs pro App**

*Entwickelt mit GPUI Kit und Tokio.*

<p>
  <a href="README.md"><img src="https://flagcdn.com/w20/cn.png" alt="CN" /> 简体中文</a> ·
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
</p>

[![Rust](https://img.shields.io/badge/Rust-stable-orange?logo=rust)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-GPUI%20Kit%201.1-6f42c1)](https://gpui-kit.com/)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20Linux%20%7C%20macOS-0078d4)](https://github.com/cniu6/proxyfilter-gui)
[![License](https://img.shields.io/badge/License-MIT-blue)](LICENSE)

[Screenshots](#screenshots) · [Funktionen](#funktionen) · [Engine-Matrix](#engine-matrix) · [Download und Paketierung](#download-und-paketierung) · [Aus dem Quellcode bauen](#aus-dem-quellcode-bauen)

</div>

---

*Diese Seite wurde maschinell übersetzt; maßgeblich ist [die englische Fassung](README.en.md).*

## Einführung

**ProxyFilterGUI 0.01** verbindet ein natives Desktop-Fenster mit einer asynchronen Routing-Engine. Mit `proxyfilter --version` prüfen Sie Ihre Kopie. Die Version des Quellcodes bedeutet nicht, dass ein entsprechendes Release veröffentlicht wurde.

- Ein neues Profil wählt TUN aus und bleibt gestoppt, der erste Desktop-Start öffnet also keinen Port. Ein neues Headless-Profil startet TUN. Für lokale Tests dient das [Loopback-Beispiel](agent-readme.md).
- Beim Start einer Engine wird auch der lokale Mixed-Port `127.0.0.1:8765` geöffnet. Ist 8765 belegt, verwendet dieser Lauf einen freien Port aus 8761–8770, und die App zeigt ihn an. Ein unveränderter alter Standardwert `127.0.0.1:17890` wird auf 8765 umgestellt; passen Sie daher Clients an, die auf den alten Port zeigen.
- Anfragen ohne Treffer verwenden die Standardregel. Wählen Sie **Blockieren**, um direkte Verbindungen für Datenverkehr ohne Treffer zu verhindern.
- Live-Verkehrsdaten bleiben in einem 10-MiB-Speicherpuffer. Die lokale Diagnosedatei speichert nur Zeitstempel, Version, Build-Typ und Ereigniscode.

---

## Screenshots

### Aktuelle Oberfläche

Echte Linux-Fenster mit der Oberfläche in vereinfachtem Chinesisch, je Seite eine helle und eine dunkle Aufnahme, alle als Originale in 2720×1720 (2-fache Skalierung). Klicken Sie auf ein Bild für die volle Größe. Knoten, Regeln und Datenverkehr sind Demodaten auf Loopback-Adressen. Diese Version der Oberfläche wurde noch nicht auf einem Windows- oder macOS-Desktop aufgenommen.

#### Übersicht

Live-Raten, Ratendiagramm, Summen pro App und pro Knoten, Routing-Topologie

<img src="docs/screenshots/overview-light.png" alt="Übersicht (hell)" width="100%" />

<img src="docs/screenshots/overview-dark.png" alt="Übersicht (dunkel)" width="100%" />

#### Verbindungen

jede Verbindung nach Programm, Protokoll und Status

<img src="docs/screenshots/connections-light.png" alt="Verbindungen (hell)" width="100%" />

<img src="docs/screenshots/connections-dark.png" alt="Verbindungen (dunkel)" width="100%" />

#### Routing-Regeln

Sortieren durch Ziehen, Trefferzahlen, nicht löschbare Standardregel

<img src="docs/screenshots/rules-light.png" alt="Routing-Regeln (hell)" width="100%" />

<img src="docs/screenshots/rules-dark.png" alt="Routing-Regeln (dunkel)" width="100%" />

#### Proxys

Knoten, Gruppen, Ketten und Latenz

<img src="docs/screenshots/proxies-light.png" alt="Proxys (hell)" width="100%" />

<img src="docs/screenshots/proxies-dark.png" alt="Proxys (dunkel)" width="100%" />

#### Einstellungen

Kategorien und Suche auf der linken Seite

<img src="docs/screenshots/settings-light.png" alt="Einstellungen (hell)" width="100%" />

<img src="docs/screenshots/settings-dark.png" alt="Einstellungen (dunkel)" width="100%" />

<details>
<summary><b>Weitere Seiten anzeigen: Proxy-Ports, Proxy-Engines, erweiterter Schutz, Werkzeuge</b></summary>

#### Proxy-Ports

unabhängige Listener und Systemproxy

<img src="docs/screenshots/ports-light.png" alt="Proxy-Ports (hell)" width="100%" />

<img src="docs/screenshots/ports-dark.png" alt="Proxy-Ports (dunkel)" width="100%" />

#### Proxy-Engines

Prüfung und Installation von Abhängigkeiten, verfügbare Modi

<img src="docs/screenshots/engines-light.png" alt="Proxy-Engines (hell)" width="100%" />

<img src="docs/screenshots/engines-dark.png" alt="Proxy-Engines (dunkel)" width="100%" />

#### Erweiterter Schutz

Schleifenerkennung, UDP- und Verbindungslimits

<img src="docs/screenshots/protection-light.png" alt="Erweiterter Schutz (hell)" width="100%" />

<img src="docs/screenshots/protection-dark.png" alt="Erweiterter Schutz (dunkel)" width="100%" />

#### Werkzeuge

ein Werkzeug pro Tab

<img src="docs/screenshots/tools-light.png" alt="Werkzeuge (hell)" width="100%" />

<img src="docs/screenshots/tools-dark.png" alt="Werkzeuge (dunkel)" width="100%" />

</details>

### Vorschau für macOS und Linux

Fensterschaltflächen und Tray-Menü der einzelnen Plattformen, aufgenommen am 2026-12-24.

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/macos-overview.png" alt="Übersicht unter macOS (hell)" /><br />
      <sub><b>Helle Übersicht unter macOS</b> – native Ampel-Schaltflächen, echtes Fenster auf einem macOS-Rechner von GitHub</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/macos-tray.png" alt="Tray-Menü unter macOS" /><br />
      <sub><b>Tray-Menü unter macOS</b> – adaptives Menüleistensymbol · Öffnen / Ausblenden / Beenden</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/linux-wayland-gnome.png" alt="Linux Wayland GNOME (Mutter)" /><br />
      <sub><b>Linux Wayland · GNOME</b> – verschachteltes Fenster in Mutter 46.2 mit von der App gezeichneter Titelleiste</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/linux-kde-tray.png" alt="StatusNotifier-Tray unter Linux KDE" /><br />
      <sub><b>Linux KDE</b> – Plasma-5.27-Desktop, Tray-Symbol und Menü unten rechts</sub>
    </td>
  </tr>
</table>

> Die Prüfung der macOS-Änderungen aus 0.01 und der Network Extension auf echter Hardware steht noch aus.

Weitere Linux-X11-Fenster: [Portauswahl](docs/screenshots/platforms/linux-ports-select.png), [kompakter Dunkelmodus](docs/screenshots/platforms/linux-ports-compact-dark.png) und [Prüfung der Voraussetzungen](docs/screenshots/platforms/linux-requirements.png). Führen Sie auf einer der beiden Plattformen `bash scripts/check-unix-desktop.sh` aus, um einen lokalen Desktop-Build ohne Paketierung zu testen.

---

## Funktionen

- **Nativer Desktop auf drei Plattformen**
  - **Windows 11/10**: Fluent-Hintergrund (`Auto` / `Mica` / `Mica Alt` / `Acrylic` / einfarbig), Abgleich mit der Akzentfarbe des Systems, UAC-Rechteerhöhung mit erneuter Prüfung, Hintergrunddienst (`ProxyFilterService`).
  - **macOS**: ziehbare Titelleiste mit nativen Ampel-Schaltflächen, automatische Aktivierung, helles/dunkles Tray-Symbol, Prozesszuordnung bei Loopback-Verbindungen.
  - **Linux**: StatusNotifier-Tray, Aktivierung der einzigen laufenden Instanz per Socket, XDG-Datenverzeichnisse, X11-HiDPI-Skalierung.
  - **Alle drei**: Das Tray-Symbol folgt dem hellen oder dunklen Systemdesign, und ein erneuter Start mit demselben Datenordner holt das laufende Fenster nach vorn.
- **Dreistufiges Design und flüssige Animationen**: `Auto` (wie System) / `Light` / `Dark`, Umschalten mit kreisförmigem Welleneffekt, gleitende Navigationsmarkierung sowie Übergänge für Seiten, Einstellungsbereiche und Tabs (abschaltbar).
- **14 Sprachen + externe JSON-Pakete**: Chinesisch (vereinfacht) / Chinesisch (traditionell) / Englisch / Spanisch / Deutsch / Japanisch / Koreanisch / Französisch / Russisch / Türkisch / Portugiesisch (Brasilien) / Hebräisch / Ukrainisch / Arabisch. Die App folgt standardmäßig der Systemsprache. Andere Übersetzungen als Chinesisch, Englisch und Japanisch sind maschinell erstellt und noch nicht von Muttersprachlern geprüft. Hebräisch und Arabisch werden von rechts nach links geschrieben, das Layout wird aber nicht gespiegelt. Externe JSON-Pakete werden im laufenden Betrieb geladen, mit Englisch als Rückfallsprache; bei Startfehlern erscheint ein zweisprachiges Diagnosefenster mit dem genauen fehlerhaften Feld.
- **Kompakte Tabellen und Regel-Engine**: virtuelle Listen, native `.exe`-Symbole, Priorität durch Ziehen der ganzen Zeile, einmalige Prozess-Schnappschüsse, Profilverwaltung mit Import und Export von **TOML / JSON / Clash YAML / Proxifier PPX**.
- **Anpassbares Layout**: Tabellenspalten (Doppelklick passt die Breite an) und Dialogränder lassen sich durch Ziehen in der Größe ändern; die Größen bleiben gespeichert.
- **Eigener UDP-Pfad**: Eine Regel kann UDP mit einer anderen Aktion als TCP senden, mit eigenem Knoten und eigenem ausgehenden Netzwerkadapter. Adapter werden in einem Kartenraster ausgewählt, Details erscheinen beim Überfahren mit der Maus.
- **Kompakte kleine Fenster**: Unter 900 px Breite wird die Seitenleiste zur Symbolleiste, unter 760 px zeigen Werkzeugschaltflächen nur noch Symbole (Name beim Überfahren); das Fenster lässt sich auf 560×440 verkleinern.
- **Import, Export und Umzug**: Auf der Knotenseite lassen sich Knoten importieren und exportieren; Einstellungen → Sicherung und Umzug packt Knoten, Proxygruppen, Ketten, Regeln, Proxy-Ports, Profile und Oberflächeneinstellungen in eine Datei. Proxy-Passwörter stehen darin im Klartext, also sicher aufbewahren; Autostart, strenger Modus und Systemproxy werden nicht übernommen.
- **Kombinierbare Engines**: jeweils eine Haupt-Engine, neben der der lokale Mixed-Port (standardmäßig an) und unter Windows die WFP-Firewallregeln laufen.
- **Bereinigung nach einem Absturz**: Temporäre Routen, Firewall-Einträge und der Systemproxy werden entfernt, sobald die App abbricht; nach einem Neustart oder Stromausfall bei der nächsten Anmeldung oder beim nächsten Start der App. Siehe [Details](docs/ADVANCED_PROTECTION.md#异常退出后的清理) (Chinesisch).
- **Strenger Modus (Windows, standardmäßig aus)**: blockiert ab dem Systemstart ausgehende Verbindungen, die das Routing umgehen, und hebt die Sperre auf, solange die App als Administrator läuft. Verwenden Sie TUN, um Lecks zu vermeiden. Ausschalten lässt er sich unter **Schutz** oder mit `proxyfilter --strict-off` in einem Administrator-Terminal. Siehe [Details](docs/ADVANCED_PROTECTION.md#严格模式windows) (Chinesisch).
- **Fehlende Abhängigkeiten installieren (Linux)**: Fehlt `iproute2`, `nftables` oder das Modul `tun`, zeigt die Seite **Proxy-Engines** den Befehl an und führt die Installation nach der Autorisierungsabfrage des Systems aus.

---

## Engine-Matrix

Alle transparenten Modi arbeiten **ohne Injektion** (keine DLL-Injektion, kein Winsock LSP). Haupt-Engines laufen nicht gleichzeitig; der Mixed-Port und die WFP-Firewallregeln können zusätzlich laufen:

| Engine | Plattform | Voraussetzungen | Hinweise |
| :--- | :--- | :--- | :--- |
| **TUN-Adapter** (`smoltcp`) | Win / Linux / macOS | Administrator / root; Win benötigt eine signierte `wintun.dll` | Empfohlen: Dual-Stack-TCP/UDP für alle Apps, eingebaute Umgehung für Upstream-Proxys |
| **WinDivert-Erfassung** | Windows | Administrator + `WinDivert.dll` / `WinDivert64.sys` | Sperrfreie Port-Bitmap nach Art von ProxyBridge + NAT-Relay |
| **WFP-Callout-Umleitung** | Windows | Administrator + signierter Treiber | Kernel-Umleitung auf Loopback mit Prozesszuordnung |
| **nftables-Umleitung pro App** | Linux | root + `nft` + `iproute2` | Eigene Tabelle `inet proxyfilter`, wird beim Stoppen automatisch bereinigt |
| **eBPF-Connect-Hooks** | Linux | root + cgroup v2 + Kernel 5.14+ | Schreibt Ziele im Kernel um, keine Änderungen an der Firewall |
| **Network Extension** | macOS | signiertes App-Bundle | Von Apple unterstützter transparenter Proxy pro App, ohne root |
| **pf-Umleitung** | macOS | root | Eigener pf-Anker + `DIOCNATLOOK` |
| **Windows-WFP-Firewall** | Windows | Administrator (kein zusätzlicher Treiber) | Sperren pro App / CIDR / Port und Leckschutz, automatische Bereinigung beim Beenden |
| **Ausgang über festen Adapter** | Win / Linux / macOS | Administrator / root | Bindung an einen Netzwerkadapter ohne offenen Port; verschwindet der Adapter, wird direkt verbunden oder blockiert |
| **Lokaler Mixed-Port + Systemproxy** | alle | **keine Administratorrechte** | `HTTP` / `CONNECT` / `SOCKS5 TCP+UDP` / `SOCKS4(a)` auf Loopback, optionales Passwort, Systemproxy mit einem Klick, beim Stoppen wiederhergestellt |

---

## Download und Paketierung

Welche Datei für Ihr System die richtige ist, wie Sie sie installieren und wie Sie die unsignierte App unter macOS zum ersten Mal öffnen, steht unter [Herunterladen und installieren](docs/INSTALL.md#english).

Öffnen Sie **Einstellungen → Info**, um in den [GitHub Releases](https://github.com/cniu6/proxyfilter-gui/releases) nach stabilen Versionen zu suchen. Ist GitHub nicht erreichbar, geben Sie für diese Sitzung einen HTTP(S)-Forward-Proxy ein und versuchen Sie es erneut. Sehen Sie sich das Release an, bestätigen Sie den Download und verfolgen Sie den Fortschritt. Nach der SHA-256-Prüfung bestätigen Sie erneut, um das Installationsprogramm zu öffnen oder eine portable Kopie mit Sicherung zu ersetzen. Letzteres wird beim nächsten Start wirksam.

| Plattform | Build | Ergebnis |
| --- | --- | --- |
| Windows x64 | `powershell -File installer/build.ps1` | Portable EXE, ZIP mit Anleitung und Lizenzen sowie NSIS-3-Installationsprogramm. Mit `-PortableOnly` wird NSIS übersprungen. Wintun und WinDivert sind standardmäßig eingebettet und werden bei Bedarf entpackt |
| Linux und macOS | [Native Paketierung](docs/UNIX_PACKAGING.md) | Portable Archive für x64 und arm64, einzelne Binärdateien für Updates, unter Linux `.deb`, `.rpm` und `.AppImage`, unter macOS `.pkg` und `.dmg` |
| GitHub Actions | [Build-Workflow](.github/workflows/ci.yml) | Ein manueller `build` oder ein gepushtes `v*`-Tag paketiert alle sechs Ziele (24 Dateien) mit `SHA256SUMS.txt`. Ein Tag lädt sie zusätzlich in einen Release-Entwurf hoch, den ein Maintainer veröffentlicht. Unsigniert |

Mit Tab oder Umschalt+Tab navigieren Sie, mit Eingabe oder Leertaste aktivieren Sie Bedienelemente. Beschriftungen für Screenreader decken Navigation, segmentierte Auswahlen und den Update-Fortschritt ab. Siehe [Abdeckung](docs/R12_WINDOW_ACCEPTANCE.md).

Agenten können `proxyfilter --help` und die mitgelieferte [CLI-Anleitung](agent-readme.md) ohne MCP-Server nutzen. Mit `--data-dir <PATH>` isolieren Sie die Daten. `--headless` startet die ausgewählte Engine sofort, in einem leeren Ordner also auch TUN. Die Anleitung enthält ein begrenztes Loopback-Beispiel.


---

## Aus dem Quellcode bauen

```powershell
cargo fmt --all -- --check
cargo clippy --offline --locked --workspace --no-default-features -- -D warnings
cargo clippy --offline --locked --workspace --all-targets -- -D warnings
cargo test --offline --locked --workspace --all-targets
cargo build --offline --locked --release -p proxyfilter
```

Dokumentation: [Index](docs/INDEX.md) · [Architektur](docs/ARCHITECTURE.md) · [Engines und Routing](docs/ENGINES_AND_ROUTING.md) · [UI-Designsystem](docs/UI_DESIGN_SYSTEM.md) · [Lokalisierung und Diagnose](docs/LOCALIZATION_AND_DIAGNOSTICS.md) · [Tests](docs/TESTING.md)

## Referenzen

- [InterceptSuite/ProxyBridge](https://github.com/InterceptSuite/ProxyBridge): ein plattformübergreifendes Werkzeug, das TCP und UDP ausgewählter Apps über Proxys sendet. Die WinDivert-Erfassung mit lokalem Relay unter Windows, die eBPF-Connect-Hooks mit epoll-Relay unter Linux, die Bitmap für Portentscheidungen und der Umgang mit sehr vielen Verbindungen sind die wichtigste Referenz für die transparenten Engines dieses Projekts.
- [Ray-lea/Argus](https://github.com/Ray-lea/Argus): eine weitere GPUI-Desktop-App; der Stil der Oberfläche (kompakte Tabellen, Übersichtskarten, Seitenleiste und Milchglas-Ebenen) orientiert sich daran. Siehe [Stilstudie](docs/STYLE_STUDY_AND_REMAINING_WORK.md) (Chinesisch).

Weitere Vergleiche: [Referenzen zu Proxy-Werkzeugen](docs/REFERENCES.md) (Chinesisch).

## Lizenz

Veröffentlicht unter der [MIT](LICENSE)-Lizenz.
