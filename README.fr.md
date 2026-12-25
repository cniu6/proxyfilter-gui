<div align="center">

<img src="crates/proxyfilter/resources/icons/logo-128.png" width="80" height="80" alt="ProxyFilterGUI Logo" />

# ProxyFilterGUI

**Routeur proxy de bureau multiplateforme, léger et moderne, en Rust natif, avec répartition transparente du trafic par application**

*Développé avec GPUI Kit et Tokio.*

<p>
  <a href="README.md"><img src="https://flagcdn.com/w20/cn.png" alt="CN" /> 简体中文</a> ·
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
</p>

[![Rust](https://img.shields.io/badge/Rust-stable-orange?logo=rust)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-GPUI%20Kit%201.1-6f42c1)](https://gpui-kit.com/)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20Linux%20%7C%20macOS-0078d4)](https://github.com/cniu6/proxyfilter-gui)
[![License](https://img.shields.io/badge/License-MIT-blue)](LICENSE)

[Captures d’écran](#captures-décran) · [Fonctionnalités](#fonctionnalités) · [Matrice des moteurs](#matrice-des-moteurs) · [Téléchargement et paquets](#téléchargement-et-paquets) · [Compiler depuis les sources](#compiler-depuis-les-sources)

</div>

---

*Cette page a été traduite automatiquement ; [la version anglaise](README.en.md) fait foi.*

## Présentation

**ProxyFilterGUI 0.01** réunit une fenêtre de bureau native et un moteur de routage asynchrone. Exécutez `proxyfilter --version` pour vérifier votre copie. La version du code source n’implique pas qu’une version a été publiée.

- Un nouveau profil sélectionne TUN et reste arrêté : le premier lancement sur le bureau n’ouvre donc aucun port. Un nouveau profil sans interface (headless) démarre TUN. Utilisez l’[exemple en bouclage](agent-readme.md) pour les tests locaux.
- Le démarrage d’un moteur ouvre aussi le port Mixed local `127.0.0.1:8765`. Si le port 8765 est occupé, cette exécution utilise un port libre entre 8761 et 8770 et l’application l’affiche. L’ancienne valeur par défaut `127.0.0.1:17890`, si elle n’a pas été modifiée, passe à 8765 ; mettez donc à jour les clients qui pointent vers l’ancien port.
- Les requêtes sans correspondance utilisent la règle par défaut. Choisissez **Bloquer** pour empêcher les connexions directes du trafic sans correspondance.
- Les enregistrements du trafic en direct restent dans un tampon mémoire de 10 Mio. Le fichier de diagnostic local ne contient qu’un horodatage, la version, le type de compilation et le code d’événement.

---

## Captures d’écran

### Interface actuelle

Fenêtres Linux réelles avec l’interface en chinois simplifié, une capture claire et une sombre par page, toutes en originaux de 2720×1720 (échelle 2x). Cliquez sur une image pour l’afficher en taille réelle. Les nœuds, les règles et le trafic sont des données de démonstration sur des adresses de bouclage. Cette version de l’interface n’a pas encore été capturée sur un bureau Windows ou macOS.

#### Aperçu

débits en direct, graphique des débits, totaux par application et par nœud, topologie de routage

<img src="docs/screenshots/overview-light.png" alt="Aperçu (clair)" width="100%" />

<img src="docs/screenshots/overview-dark.png" alt="Aperçu (sombre)" width="100%" />

#### Connexions

chaque connexion par programme, protocole et état

<img src="docs/screenshots/connections-light.png" alt="Connexions (clair)" width="100%" />

<img src="docs/screenshots/connections-dark.png" alt="Connexions (sombre)" width="100%" />

#### Règles de routage

réorganisation par glisser-déposer, nombre de correspondances, règle par défaut non supprimable

<img src="docs/screenshots/rules-light.png" alt="Règles de routage (clair)" width="100%" />

<img src="docs/screenshots/rules-dark.png" alt="Règles de routage (sombre)" width="100%" />

#### Proxys

nœuds, groupes, chaînes et latence

<img src="docs/screenshots/proxies-light.png" alt="Proxys (clair)" width="100%" />

<img src="docs/screenshots/proxies-dark.png" alt="Proxys (sombre)" width="100%" />

#### Paramètres

catégories et recherche à gauche

<img src="docs/screenshots/settings-light.png" alt="Paramètres (clair)" width="100%" />

<img src="docs/screenshots/settings-dark.png" alt="Paramètres (sombre)" width="100%" />

<details>
<summary><b>Afficher les autres pages : ports proxy, moteurs proxy, protection avancée, outils</b></summary>

#### Ports proxy

écouteurs indépendants et proxy système

<img src="docs/screenshots/ports-light.png" alt="Ports proxy (clair)" width="100%" />

<img src="docs/screenshots/ports-dark.png" alt="Ports proxy (sombre)" width="100%" />

#### Moteurs proxy

vérification et installation des dépendances, modes disponibles

<img src="docs/screenshots/engines-light.png" alt="Moteurs proxy (clair)" width="100%" />

<img src="docs/screenshots/engines-dark.png" alt="Moteurs proxy (sombre)" width="100%" />

#### Protection avancée

détection des boucles, limites UDP et limites de connexions

<img src="docs/screenshots/protection-light.png" alt="Protection avancée (clair)" width="100%" />

<img src="docs/screenshots/protection-dark.png" alt="Protection avancée (sombre)" width="100%" />

#### Outils

un outil par onglet

<img src="docs/screenshots/tools-light.png" alt="Outils (clair)" width="100%" />

<img src="docs/screenshots/tools-dark.png" alt="Outils (sombre)" width="100%" />

</details>

### Aperçus macOS et Linux

Les boutons de fenêtre et le menu de la zone de notification de chaque plateforme, capturés le 2026-12-24.

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/macos-overview.png" alt="Aperçu sous macOS (clair)" /><br />
      <sub><b>Aperçu clair sous macOS</b> — boutons tricolores natifs, fenêtre réelle sur une machine macOS de GitHub</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/macos-tray.png" alt="Menu de la barre des menus sous macOS" /><br />
      <sub><b>Menu de la barre des menus sous macOS</b> — icône adaptative · Ouvrir / Masquer / Quitter</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/linux-wayland-gnome.png" alt="Linux Wayland GNOME (Mutter)" /><br />
      <sub><b>Linux Wayland · GNOME</b> — fenêtre Mutter 46.2 imbriquée avec barre de titre dessinée par l’application</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/linux-kde-tray.png" alt="Zone de notification StatusNotifier sous Linux KDE" /><br />
      <sub><b>Linux KDE</b> — bureau Plasma 5.27, icône et menu de la zone de notification en bas à droite</sub>
    </td>
  </tr>
</table>

> La vérification sur matériel réel des changements macOS de la version 0.01 et de Network Extension reste à faire.

Autres fenêtres Linux X11 : [sélection des ports](docs/screenshots/platforms/linux-ports-select.png), [mode sombre compact](docs/screenshots/platforms/linux-ports-compact-dark.png) et [vérification des prérequis](docs/screenshots/platforms/linux-requirements.png). Exécutez `bash scripts/check-unix-desktop.sh` sur l’une ou l’autre plateforme pour tester une compilation de bureau locale sans créer de paquet.

---

## Fonctionnalités

- **Application de bureau native sur trois plateformes**
  - **Windows 11/10** : arrière-plan Fluent (`Auto` / `Mica` / `Mica Alt` / `Acrylic` / uni), synchronisation avec la couleur d’accentuation du système, élévation UAC avec nouvelle vérification, service en arrière-plan (`ProxyFilterService`).
  - **macOS** : barre de titre déplaçable avec boutons tricolores natifs, activation automatique, icône claire/sombre dans la barre des menus, attribution des connexions de bouclage aux processus.
  - **Linux** : zone de notification StatusNotifier, réveil de l’instance unique par socket, répertoires de données XDG, mise à l’échelle HiDPI sous X11.
  - **Les trois** : l’icône de la zone de notification suit le thème clair ou sombre du système, et relancer l’application avec le même dossier de données fait réapparaître la fenêtre en cours d’exécution.
- **Thème à trois états et animations fluides** : `Auto` (comme le système) / `Light` / `Dark`, bascule avec onde circulaire, indicateur de navigation coulissant et transitions des pages, des sections de paramètres et des onglets (désactivables).
- **14 langues + paquets JSON externes** : chinois simplifié / chinois traditionnel / anglais / espagnol / allemand / japonais / coréen / français / russe / turc / portugais (Brésil) / hébreu / ukrainien / arabe. L’application suit par défaut la langue du système. Les traductions autres que le chinois, l’anglais et le japonais sont générées automatiquement et n’ont pas encore été relues par des locuteurs natifs. L’hébreu et l’arabe s’affichent de droite à gauche, mais la disposition n’est pas inversée. Les paquets JSON externes sont chargés à chaud, avec repli sur l’anglais ; en cas d’échec au démarrage, une fenêtre de diagnostic bilingue indique le champ exact en cause.
- **Tableaux denses et moteur de règles** : listes virtuelles, icônes `.exe` natives, priorité par glissement de la ligne entière, instantanés ponctuels des processus, gestionnaire de profils avec import et export **TOML / JSON / Clash YAML / Proxifier PPX**.
- **Disposition ajustable** : faites glisser les colonnes des tableaux (double-clic pour ajuster) et les bords des boîtes de dialogue pour les redimensionner ; les tailles sont mémorisées.
- **Chemin UDP distinct** : une même règle peut appliquer à l’UDP une action différente de celle du TCP, avec son propre nœud et sa propre carte réseau de sortie. Les cartes réseau se choisissent dans une grille, avec les détails au survol.
- **Petites fenêtres compactes** : sous 900 px de large, la barre latérale se réduit à des icônes ; sous 760 px, les boutons d’outils ne gardent que l’icône (le nom s’affiche au survol). La fenêtre descend jusqu’à 560×440.
- **Import, export et migration** : la page des nœuds importe et exporte les nœuds ; Paramètres → Sauvegarde et migration réunit nœuds, groupes, chaînes, règles, ports proxy, profils et préférences d’interface dans un seul fichier. Les mots de passe des proxys y sont en clair, conservez-le en lieu sûr ; le démarrage automatique, le mode strict et le proxy système ne sont pas transférés.
- **Moteurs cumulables** : un seul moteur principal à la fois, avec à ses côtés le port Mixed local (activé par défaut) et, sous Windows, les règles de pare-feu WFP.
- **Nettoyage après un plantage** : les routes temporaires, les entrées de pare-feu et le proxy système sont supprimés dès que l’application s’arrête brutalement ; après un redémarrage ou une coupure de courant, à la prochaine ouverture de session ou au prochain lancement. Voir les [détails](docs/ADVANCED_PROTECTION.md#异常退出后的清理) (en chinois).
- **Mode strict (Windows, désactivé par défaut)** : bloque dès le démarrage du système les connexions sortantes qui contournent le routage, et lève le blocage tant que l’application s’exécute en tant qu’administrateur. Utilisez TUN pour éviter les fuites. Désactivez-le dans **Protection** ou avec `proxyfilter --strict-off` depuis un terminal administrateur. Voir les [détails](docs/ADVANCED_PROTECTION.md#严格模式windows) (en chinois).
- **Installation des dépendances manquantes (Linux)** : lorsque `iproute2`, `nftables` ou le module `tun` est absent, la page **Moteurs proxy** affiche la commande et procède à l’installation après la demande d’autorisation du système.

---

## Matrice des moteurs

Tous les modes transparents fonctionnent **sans injection** (pas d’injection de DLL, pas de Winsock LSP). Les moteurs principaux ne fonctionnent pas ensemble ; le port Mixed et les règles de pare-feu WFP peuvent s’y ajouter :

| Moteur | Plateforme | Prérequis | Remarques |
| :--- | :--- | :--- | :--- |
| **Carte TUN** (`smoltcp`) | Win / Linux / macOS | administrateur / root ; Win requiert `wintun.dll` signé | Recommandé : TCP/UDP en double pile pour toutes les applications, contournement intégré pour les proxys en amont |
| **Interception WinDivert** | Windows | administrateur + `WinDivert.dll` / `WinDivert64.sys` | Table de bits des ports sans verrou, à la manière de ProxyBridge + relais NAT |
| **Redirection par callout WFP** | Windows | administrateur + pilote signé | Redirection noyau vers le bouclage avec attribution des processus |
| **Redirection nftables par application** | Linux | root + `nft` + `iproute2` | Table `inet proxyfilter` dédiée, nettoyée automatiquement à l’arrêt |
| **Hooks de connexion eBPF** | Linux | root + cgroup v2 + noyau 5.14+ | Réécrit les destinations dans le noyau, aucune modification du pare-feu |
| **Network Extension** | macOS | bundle d’application signé | Proxy transparent par application pris en charge par Apple, sans root |
| **Redirection pf** | macOS | root | Ancre pf dédiée + `DIOCNATLOOK` |
| **Pare-feu WFP de Windows** | Windows | administrateur (aucun pilote supplémentaire) | Blocage par application / CIDR / port et protection contre les fuites, nettoyage automatique à la fermeture |
| **Sortie par carte réseau imposée** | Win / Linux / macOS | administrateur / root | Liaison à une carte réseau sans ouvrir de port ; repli en connexion directe ou blocage si la carte disparaît |
| **Port Mixed local + proxy système** | toutes | **sans droits d’administrateur** | `HTTP` / `CONNECT` / `SOCKS5 TCP+UDP` / `SOCKS4(a)` en bouclage, mot de passe facultatif, proxy système en un clic, rétabli à l’arrêt |

---

## Téléchargement et paquets

Quel fichier télécharger pour votre système, comment l’installer et comment ouvrir la première fois l’application non signée sous macOS : voir [Télécharger et installer](docs/INSTALL.md#english).

Ouvrez **Paramètres → À propos** pour rechercher les versions stables dans les [GitHub Releases](https://github.com/cniu6/proxyfilter-gui/releases). Si GitHub est inaccessible, saisissez un proxy direct (forward) HTTP(S) pour cette session et réessayez. Consultez la version, confirmez le téléchargement et suivez sa progression. Après la vérification SHA-256, confirmez à nouveau pour ouvrir le programme d’installation ou remplacer une copie portable en gardant une sauvegarde. Ce remplacement prend effet au prochain lancement.

| Plateforme | Compilation | Résultat |
| --- | --- | --- |
| Windows x64 | `powershell -File installer/build.ps1` | EXE portable, ZIP avec guide et licences, et programme d’installation NSIS 3. Utilisez `-PortableOnly` pour ignorer NSIS. Wintun et WinDivert sont intégrés par défaut et extraits à la demande |
| Linux et macOS | [Création de paquets natifs](docs/UNIX_PACKAGING.md) | Archives portables x64 et arm64, binaires bruts pour les mises à jour, `.deb`, `.rpm` et `.AppImage` pour Linux, `.pkg` et `.dmg` pour macOS |
| GitHub Actions | [Workflow de compilation](.github/workflows/ci.yml) | Un `build` manuel ou l’envoi d’un tag `v*` crée les paquets des six cibles (24 fichiers) avec `SHA256SUMS.txt`. Un tag les téléverse aussi dans un brouillon de Release qu’un mainteneur publie. Non signé |

Utilisez Tab ou Maj+Tab pour naviguer et Entrée ou Espace pour activer les commandes. Les libellés pour lecteurs d’écran couvrent la navigation, les choix segmentés et la progression des mises à jour. Voir la [couverture](docs/R12_WINDOW_ACCEPTANCE.md).

Les agents peuvent utiliser `proxyfilter --help` et le [guide de la CLI](agent-readme.md) fourni, sans serveur MCP. Utilisez `--data-dir <PATH>` pour isoler les données. `--headless` démarre immédiatement le moteur sélectionné, y compris TUN dans un dossier vide. Le guide contient un exemple en bouclage à durée limitée.


---

## Compiler depuis les sources

```powershell
cargo fmt --all -- --check
cargo clippy --offline --locked --workspace --no-default-features -- -D warnings
cargo clippy --offline --locked --workspace --all-targets -- -D warnings
cargo test --offline --locked --workspace --all-targets
cargo build --offline --locked --release -p proxyfilter
```

Documentation : [Index](docs/INDEX.md) · [Architecture](docs/ARCHITECTURE.md) · [Moteurs et routage](docs/ENGINES_AND_ROUTING.md) · [Système de design de l’interface](docs/UI_DESIGN_SYSTEM.md) · [Localisation et diagnostics](docs/LOCALIZATION_AND_DIAGNOSTICS.md) · [Tests](docs/TESTING.md)

## Références

- [InterceptSuite/ProxyBridge](https://github.com/InterceptSuite/ProxyBridge) : un outil multiplateforme qui fait passer par des proxys le TCP et l’UDP des applications choisies. Son interception WinDivert et son relais local sous Windows, ses hooks de connexion eBPF avec relais epoll sous Linux, sa table de bits de décision par port et sa gestion d’un grand nombre de connexions sont la principale référence des moteurs transparents de ce projet.
- [Ray-lea/Argus](https://github.com/Ray-lea/Argus) : une autre application de bureau GPUI ; le style de l’interface (tableaux denses, cartes d’aperçu, barre latérale et couches givrées) s’en inspire. Voir l’[étude de style](docs/STYLE_STUDY_AND_REMAINING_WORK.md) (en chinois).

Autres comparaisons : [références des outils de proxy](docs/REFERENCES.md) (en chinois).

## Licence

Publié sous licence [MIT](LICENSE).
