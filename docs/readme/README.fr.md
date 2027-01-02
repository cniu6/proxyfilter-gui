<div align="center">

<img src="../../crates/proxyfilter/resources/icons/logo-128.png" width="88" height="88" alt="ProxyFilterGUI" />

# ProxyFilterGUI

### Choisissez par où sort le trafic de chaque programme

Client proxy de bureau qui route par programme, domaine et IP · Windows / Linux / macOS · Rust natif · aucune injection de processus par défaut

[![Platform](https://img.shields.io/badge/Windows%20%7C%20Linux%20%7C%20macOS-0078d4)](#)
[![Rust](https://img.shields.io/badge/Rust-stable-orange?logo=rust)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-GPUI%20Kit%201.1-6f42c1)](https://gpui-kit.com/)
[![License](https://img.shields.io/badge/License-MIT-blue)](../../LICENSE)

**[Fonctions](#fonctions) · [Démarrage rapide](#démarrage-rapide) · [Captures](#captures) · [Moteurs](#moteurs) · [Ligne de commande](#ligne-de-commande) · [Documentation](#documentation)**

<p><sub>
  <a href="../../README.md"><img src="https://flagcdn.com/w20/cn.png" alt="CN" /> 简体中文</a> ·
  <a href="README.en.md"><img src="https://flagcdn.com/w20/us.png" alt="US" /> English</a> ·
  <a href="README.zh-TW.md"><img src="https://flagcdn.com/w20/tw.png" alt="TW" /> 繁體中文</a> ·
  <a href="README.ja.md"><img src="https://flagcdn.com/w20/jp.png" alt="JP" /> 日本語</a> ·
  <a href="README.es.md"><img src="https://flagcdn.com/w20/es.png" alt="ES" /> Español</a> ·
  <a href="README.de.md"><img src="https://flagcdn.com/w20/de.png" alt="DE" /> Deutsch</a> ·
  <a href="README.ko.md"><img src="https://flagcdn.com/w20/kr.png" alt="KR" /> 한국어</a> ·
  <a href="README.fr.md"><img src="https://flagcdn.com/w20/fr.png" alt="FR" /> <b>Français</b></a> ·
  <a href="README.ru.md"><img src="https://flagcdn.com/w20/ru.png" alt="RU" /> Русский</a> ·
  <a href="README.tr.md"><img src="https://flagcdn.com/w20/tr.png" alt="TR" /> Türkçe</a> ·
  <a href="README.pt-BR.md"><img src="https://flagcdn.com/w20/br.png" alt="BR" /> Português (Brasil)</a> ·
  <a href="README.he.md"><img src="https://flagcdn.com/w20/il.png" alt="IL" /> עברית</a> ·
  <a href="README.uk.md"><img src="https://flagcdn.com/w20/ua.png" alt="UA" /> Українська</a> ·
  <a href="README.ar.md"><img src="https://flagcdn.com/w20/sa.png" alt="SA" /> العربية</a>
</sub></p>

</div>

<a href="../screenshots/overview-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/overview-dark.png" /><img src="../screenshots/overview-light.png" alt="Vue d'ensemble du trafic" width="100%" /></picture></a>

Le navigateur par Hong Kong, la musique par Tokyo, le réseau du bureau en direct et les domaines publicitaires bloqués. Un seul tableau de règles, sans réglage de proxy dans chaque programme.

| Objectif | La règle |
| --- | --- |
| Fixer le navigateur sur un nœud | programme = `chrome.exe` → proxy |
| Garder le réseau local hors proxy | cible = `192.168.0.0/16` → direct |
| Bloquer publicités et traqueurs | domaine = `*.ads.example.com` → bloquer |
| Faire sortir un téléchargeur par la seconde carte | programme = `downloader.exe` → interface |

## Fonctions

| | |
| :--- | :--- |
| **Règles** | Par programme, domaine, IP/CIDR, port et protocole ; ordre par glisser-déposer. Sortie : directe, nœud, groupe, chaîne, interface ou blocage, avec un choix distinct pour UDP. Compteurs et testeur de règles. |
| **Nœuds** | SOCKS5, SOCKS4a, HTTP, HTTPS, Shadowsocks, [L2TP / L2TP+IPsec / PPTP VPN](../VPN_NODES.md). Groupes, chaînes, test de latence et DNS par nœud. |
| **Ports proxy** | Jusqu'à 32 entrées HTTP/SOCKS indépendantes, chacune avec son nœud, son interface, son mot de passe et ses clients autorisés. Un clic pour en faire le proxy système. |
| **Plusieurs cartes** | Écoute sur plusieurs interfaces ; en sortie, cumul ou secours par priorité. |
| **Visibilité** | Débit en direct, totaux par application et par nœud, journal des connexions, topologie. |
| **Au démarrage** | Un service lancé avant l'ouverture de session et vos scripts au démarrage. |
| **Nettoyage** | Après un plantage, les routes, règles de pare-feu et proxy système ajoutés sont retirés. Sous Windows, un mode strict existe, désactivé par défaut. |
| **Migration** | Import et export des règles en TOML, JSON, Clash YAML ou Proxifier PPX ; toute la configuration tient dans un fichier. |
| **Outils** | Occupation des ports, reconnexion Wi-Fi, informations IP, résolution DNS, test de port, scripts de démarrage. |
| **Interface** | Thème clair ou sombre selon le système, icône de notification, 14 langues. |

## Démarrage rapide

### 1. Compiler

La **version 0.04** est disponible : [page de la version `v0.04`](https://github.com/cniu6/proxyfilter-gui/releases/tag/v0.04). Les installateurs ne sont pas signés. [Téléchargement et installation](../INSTALL.md) explique comment les ouvrir.

<!-- dl:direct:fr -->

| Système | En général, prenez | Autres formats (portables, etc.) |
| --- | --- | --- |
| Windows 10 / 11 (x64, ARM64) ; Win7–8.1 reçoivent la version web | [windows-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) | [x64 .zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.zip) · [x64 .exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.exe) · [ARM64 .zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.zip) · [ARM64 .exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.exe) |
| Windows 7 64 bits (l’installateur inclut un navigateur) | [windows7-x64-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) | [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.zip) · [.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.exe) |
| Windows 7 32 bits (l’installateur inclut un navigateur) | [windows7-x86-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) | [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.zip) · [.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.exe) |
| macOS Apple Silicon | [macos-arm64.dmg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) | [.pkg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.pkg) · [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable.zip) · [binaire seul](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable) |
| macOS Intel | [macos-x64.dmg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) | [.pkg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.pkg) · [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable.zip) · [binaire seul](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable) |
| Linux x64 | [linux-x64.deb](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) | [.rpm](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.rpm) · [.AppImage](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.AppImage) · [.tar.gz](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable.tar.gz) · [binaire seul](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable) |
| Linux arm64 | [linux-arm64.deb](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) | [.rpm](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.rpm) · [.AppImage](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.AppImage) · [.tar.gz](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable.tar.gz) · [binaire seul](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable) |

Sommes de contrôle : [SHA256SUMS.txt](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/SHA256SUMS.txt). Tous les fichiers sont aussi sur la [page de la version v0.04](https://github.com/cniu6/proxyfilter-gui/releases/tag/v0.04). Les versions portables pour Windows 7 demandent Chrome ou Edge.

<!-- dl:end -->

<details>
<summary><b>Miroirs GitHub pour la Chine continentale</b></summary>

<!-- dl:mirror:fr -->

Si GitHub est lent ou inaccessible, téléchargez depuis ce tableau. Les liens passent par `gh-proxy.com` ; si un installateur principal échoue, essayez le secours 2 (`gh-proxy.org`), 3 (`ghproxy.net`) ou 4 (`ghfast.top`). Pour les autres formats, remplacez le domaine au début du lien par l’un d’eux. Ce sont des proxys tiers : vérifiez toujours le fichier avec le [SHA256SUMS.txt](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/SHA256SUMS.txt) de GitHub.

| Système | En général, prenez | Autres formats (portables, etc.) |
| --- | --- | --- |
| Windows 10 / 11 (x64, ARM64) ; Win7–8.1 reçoivent la version web | [windows-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe)<br>secours [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) | [x64 .zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.zip) · [x64 .exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.exe) · [ARM64 .zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.zip) · [ARM64 .exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.exe) |
| Windows 7 64 bits (l’installateur inclut un navigateur) | [windows7-x64-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe)<br>secours [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) | [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.zip) · [.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.exe) |
| Windows 7 32 bits (l’installateur inclut un navigateur) | [windows7-x86-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe)<br>secours [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) | [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.zip) · [.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.exe) |
| macOS Apple Silicon | [macos-arm64.dmg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg)<br>secours [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) | [.pkg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.pkg) · [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable.zip) · [binaire seul](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable) |
| macOS Intel | [macos-x64.dmg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg)<br>secours [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) | [.pkg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.pkg) · [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable.zip) · [binaire seul](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable) |
| Linux x64 | [linux-x64.deb](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb)<br>secours [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) | [.rpm](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.rpm) · [.AppImage](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.AppImage) · [.tar.gz](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable.tar.gz) · [binaire seul](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable) |
| Linux arm64 | [linux-arm64.deb](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb)<br>secours [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) | [.rpm](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.rpm) · [.AppImage](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.AppImage) · [.tar.gz](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable.tar.gz) · [binaire seul](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable) |

<!-- dl:end -->

</details>

Vous pouvez aussi compiler depuis les sources :

Installez le dernier Rust stable (`rustup update stable`). Windows demande les outils MSVC, macOS demande Xcode.

```bash
git clone https://github.com/cniu6/proxyfilter-gui.git
cd proxyfilter-gui
cargo build --locked --release -p proxyfilter
./target/release/proxyfilter        # Windows: .\target\release\proxyfilter.exe
```

Pour TUN ou WinDivert sous Windows, utilisez le script d'empaquetage, qui télécharge et vérifie les pilotes (`cargo build` n'en fournit pas) :

```powershell
powershell -File installer/build.ps1 -Arch x64 -PortableOnly
```

<details>
<summary>Bibliothèques de développement sous Linux (Debian / Ubuntu)</summary>

```bash
sudo apt-get install -y build-essential pkg-config libfontconfig1-dev libfreetype6-dev \
  libsqlite3-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev \
  libxcb1-dev libxcb-render0-dev libxcb-shm0-dev libvulkan-dev libasound2-dev
```

</details>

### 2. Trois étapes

1. Ajoutez votre nœud dans la page **Nœuds**.
2. Ajoutez des règles dans la page **Règles**. Le reste suit la règle par défaut, directe au départ.
3. Choisissez un mode dans la page **Moteurs** et démarrez.

- **Tous les programmes :** utilisez TUN. Droits administrateur ou root requis, aucun réglage dans les programmes.
- **Sans élévation :** utilisez le port proxy local et pointez les programmes vers `127.0.0.1:8765` (HTTP ou SOCKS5).

Au premier lancement le moteur est arrêté : aucun port ouvert, proxy système, routes et DNS intacts.

## Captures

Fenêtres Linux réelles (interface en chinois simplifié), données de démonstration, prises le 2026-12-25. Les images suivent le thème GitHub ; cliquez pour l'original en 2720×1720.

<table>
  <tr>
    <td width="50%" align="center"><a href="../screenshots/rules-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/rules-dark.png" /><img src="../screenshots/rules-light.png" alt="Règles" width="100%" /></picture></a><br /><b>Règles</b></td>
    <td width="50%" align="center"><a href="../screenshots/connections-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/connections-dark.png" /><img src="../screenshots/connections-light.png" alt="Connexions" width="100%" /></picture></a><br /><b>Connexions</b></td>
  </tr>
  <tr>
    <td width="50%" align="center"><a href="../screenshots/proxies-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/proxies-dark.png" /><img src="../screenshots/proxies-light.png" alt="Nœuds" width="100%" /></picture></a><br /><b>Nœuds</b></td>
    <td width="50%" align="center"><a href="../screenshots/ports-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/ports-dark.png" /><img src="../screenshots/ports-light.png" alt="Ports proxy" width="100%" /></picture></a><br /><b>Ports proxy</b></td>
  </tr>
</table>

<details>
<summary><b>Autres pages</b></summary>

#### Moteurs

<a href="../screenshots/engines-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/engines-dark.png" /><img src="../screenshots/engines-light.png" alt="Moteurs" width="100%" /></picture></a>

#### Protection

<a href="../screenshots/protection-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/protection-dark.png" /><img src="../screenshots/protection-light.png" alt="Protection" width="100%" /></picture></a>

#### Réglages

<a href="../screenshots/settings-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/settings-dark.png" /><img src="../screenshots/settings-light.png" alt="Réglages" width="100%" /></picture></a>

</details>

<details>
<summary><b>Fenêtre et icône sous macOS et Linux</b></summary>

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

Les images macOS viennent d'une machine macOS de GitHub, le 2026-12-24. Autres fenêtres Linux : [Ports proxy](../screenshots/platforms/linux-ports-select.png) · [Ports proxy (compact)](../screenshots/platforms/linux-ports-compact-dark.png) · [Moteurs](../screenshots/platforms/linux-requirements.png)

</details>

## Moteurs

Un moteur principal au choix ; le port proxy local et les règles de pare-feu Windows peuvent tourner en même temps. Aucun mode ne charge de DLL dans d’autres programmes ni n’utilise de LSP Winsock.

| Mode | Système | Prérequis |
| :--- | :--- | :--- |
| **Port proxy local** | Windows · Linux · macOS | Aucune élévation |
| **Carte virtuelle TUN** (conseillé) | Windows · Linux · macOS | Admin/root. Windows demande `wintun.dll` |
| Interception WinDivert | Windows | Admin et pilote WinDivert |
| Redirection nftables | Linux | root, `nft` et `iproute2` |
| Redirection eBPF | Linux | root, cgroup v2, noyau 5.14+ |
| Redirection pf | macOS | root, TCP seulement |
| Network Extension | macOS | Extension système à signer et empaqueter soi-même |
| Règles de pare-feu | Windows | Admin. Bloque ou autorise, ne relaie pas |
| Pilote de filtrage NDIS | Windows | Admin ; pilote WinpkFilter fourni (usage non commercial uniquement) |
| Passerelle LAN | Linux | root, `nft` et `iproute2`. Seulement les autres appareils qui utilisent cette machine comme passerelle ; inactive tant qu’on ne la choisit pas |

Limites de chaque mode : [Moteurs et routage](../ENGINES_AND_ROUTING.md).

## Ligne de commande

Les sous-commandes intégrées renvoient du JSON et masquent les mots de passe ; scripts et agents IA peuvent les appeler directement.

```bash
# Afficher l'état
proxyfilter status
# Ajouter un nœud
proxyfilter proxies add --name hk --protocol socks5 --host 127.0.0.1 --port 1080
# Y envoyer un programme
proxyfilter rules add --action proxy:<ID> --process chrome.exe
# Tester la règle touchée par un domaine
proxyfilter rules test --domain api.github.com
# Lancer sans fenêtre
proxyfilter --headless
```

Référence complète : [guide pour agents](../../agent-readme.md).

## Données et sécurité

- Les réglages sont dans `%LOCALAPPDATA%\ProxyFilterGUI` (Windows), `~/.local/share/proxyfiltergui` (Linux) ou `~/Library/Application Support/ProxyFilterGUI` (macOS). Modifiable avec `--data-dir`.
- La configuration contient les mots de passe des nœuds ; le chiffrement s'active dans les réglages. Les fichiers de migration exportés sont en clair.
- Les binaires ne sont pas signés. La version et la somme de contrôle sont lues sur GitHub uniquement, en direct ou via votre proxy. Si le téléchargement direct échoue, des miroirs tiers intégrés prennent le relais et le fichier reste vérifié avec la somme de GitHub. Pour éviter les miroirs, saisissez `direct` ou votre proxy dans le champ proxy de la mise à jour.

## État

Version 0.04, en développement. L'interception WinDivert, l'extension système macOS et le multi-carte ne sont pas vérifiés sur du matériel réel. Hors chinois, anglais et japonais, les traductions sont automatiques et non relues.

## Documentation

[Index](../INDEX.md) · [Téléchargement et installation](../INSTALL.md) · [Moteurs et routage](../ENGINES_AND_ROUTING.md) · [Page des règles](../RULES_PAGE.md) · [Ports proxy](../PROXY_PORTS.md) · [Outils](../QUICK_TOOLS.md) · [Architecture](../ARCHITECTURE.md) · [Compilation et tests](../TESTING.md)

La documentation du projet est surtout en chinois.

## Contribuer

Lisez les [règles de développement](../../CLAUDE.md) avant de valider, puis lancez :

```bash
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace --all-targets
```

```text
crates/proxyfilter-core     configuration, moteur de règles, formats, statistiques
crates/proxyfilter-engine   écoute, relais, moteurs par système
crates/proxyfilter          interface, CLI, service
```

## Crédits et licence

Les moteurs transparents s'inspirent de [ProxyBridge](https://github.com/InterceptSuite/ProxyBridge), l'apparence d'[Argus](https://github.com/Ray-lea/Argus).

Licence [MIT](../../LICENSE).
