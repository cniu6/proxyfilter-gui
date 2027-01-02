<div align="center">

<img src="../../crates/proxyfilter/resources/icons/logo-128.png" width="88" height="88" alt="ProxyFilterGUI" />

# ProxyFilterGUI

### Decide por dónde sale el tráfico de cada programa

Cliente proxy de escritorio que enruta por programa, dominio e IP · Windows / Linux / macOS · Rust nativo · sin inyección en procesos

[![Platform](https://img.shields.io/badge/Windows%20%7C%20Linux%20%7C%20macOS-0078d4)](#)
[![Rust](https://img.shields.io/badge/Rust-stable-orange?logo=rust)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-GPUI%20Kit%201.1-6f42c1)](https://gpui-kit.com/)
[![License](https://img.shields.io/badge/License-MIT-blue)](../../LICENSE)

**[Funciones](#funciones) · [Inicio rápido](#inicio-rápido) · [Capturas](#capturas) · [Motores](#motores) · [Línea de comandos](#línea-de-comandos) · [Documentación](#documentación)**

<p><sub>
  <a href="../../README.md"><img src="https://flagcdn.com/w20/cn.png" alt="CN" /> 简体中文</a> ·
  <a href="README.en.md"><img src="https://flagcdn.com/w20/us.png" alt="US" /> English</a> ·
  <a href="README.zh-TW.md"><img src="https://flagcdn.com/w20/tw.png" alt="TW" /> 繁體中文</a> ·
  <a href="README.ja.md"><img src="https://flagcdn.com/w20/jp.png" alt="JP" /> 日本語</a> ·
  <a href="README.es.md"><img src="https://flagcdn.com/w20/es.png" alt="ES" /> <b>Español</b></a> ·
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

<a href="../screenshots/overview-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/overview-dark.png" /><img src="../screenshots/overview-light.png" alt="Resumen de tráfico" width="100%" /></picture></a>

El navegador por Hong Kong, la música por Tokio, la red de la oficina en directo y los dominios de anuncios bloqueados. Una sola tabla de reglas, sin configurar el proxy en cada programa.

| Quieres | La regla |
| --- | --- |
| Fijar el navegador a un nodo | programa = `chrome.exe` → proxy |
| Dejar la LAN fuera del proxy | destino = `192.168.0.0/16` → directo |
| Bloquear anuncios y rastreadores | dominio = `*.ads.example.com` → bloquear |
| Sacar un gestor de descargas por la segunda tarjeta | programa = `downloader.exe` → interfaz |

## Funciones

| | |
| :--- | :--- |
| **Reglas** | Coinciden por programa, dominio, IP/CIDR, puerto y protocolo; se ordenan arrastrando. Salida: directa, nodo, grupo, cadena, interfaz o bloqueo, con opción aparte para UDP. Contador de aciertos y probador de reglas. |
| **Nodos** | SOCKS5, SOCKS4a, HTTP, HTTPS, Shadowsocks, [L2TP / L2TP+IPsec / PPTP VPN](../VPN_NODES.md). Grupos, cadenas, pruebas de latencia y DNS por nodo. |
| **Puertos proxy** | Hasta 32 entradas HTTP/SOCKS independientes, cada una con su nodo, interfaz, contraseña y clientes permitidos. Un clic para usarla como proxy del sistema. |
| **Varias tarjetas** | Escucha en varias interfaces; las de salida se combinan o quedan como respaldo ordenado. |
| **Visibilidad** | Velocidad en vivo, totales por aplicación y nodo, registro de conexiones y topología. |
| **Al arrancar** | Registra un servicio previo al inicio de sesión y ejecuta tus scripts al arrancar. |
| **Limpieza** | Tras un fallo retira las rutas, reglas de cortafuegos y proxy del sistema que añadió. En Windows hay un modo estricto, desactivado por defecto. |
| **Migración** | Importa y exporta reglas en TOML, JSON, Clash YAML o Proxifier PPX; empaqueta toda la configuración en un archivo. |
| **Herramientas** | Uso de puertos, reconexión Wi-Fi, información IP, consulta DNS, prueba de puerto y scripts de inicio. |
| **Interfaz** | Tema claro y oscuro según el sistema, icono en la bandeja, 14 idiomas. |

## Inicio rápido

### 1. Compilar

Ya está disponible la **versión 0.04**: [página de `v0.04`](https://github.com/cniu6/proxyfilter-gui/releases/tag/v0.04). Los instaladores no están firmados. [Descarga e instalación](../INSTALL.md) explica cómo abrirlos.

<!-- dl:direct:es -->

| Sistema | Lo habitual | Otros formatos (portátiles y más) |
| --- | --- | --- |
| Windows 10 / 11 (x64, ARM64); en Win7–8.1 se instala la versión web | [windows-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) | [x64 .zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.zip) · [x64 .exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.exe) · [ARM64 .zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.zip) · [ARM64 .exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.exe) |
| Windows 7 de 64 bits (el instalador incluye navegador) | [windows7-x64-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) | [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.zip) · [.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.exe) |
| Windows 7 de 32 bits (el instalador incluye navegador) | [windows7-x86-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) | [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.zip) · [.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.exe) |
| macOS Apple Silicon | [macos-arm64.dmg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) | [.pkg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.pkg) · [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable.zip) · [binario único](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable) |
| macOS Intel | [macos-x64.dmg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) | [.pkg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.pkg) · [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable.zip) · [binario único](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable) |
| Linux x64 | [linux-x64.deb](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) | [.rpm](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.rpm) · [.AppImage](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.AppImage) · [.tar.gz](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable.tar.gz) · [binario único](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable) |
| Linux arm64 | [linux-arm64.deb](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) | [.rpm](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.rpm) · [.AppImage](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.AppImage) · [.tar.gz](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable.tar.gz) · [binario único](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable) |

Sumas de verificación: [SHA256SUMS.txt](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/SHA256SUMS.txt). Todos los archivos están también en la [página de v0.04](https://github.com/cniu6/proxyfilter-gui/releases/tag/v0.04). Las versiones portátiles para Windows 7 necesitan Chrome o Edge.

<!-- dl:end -->

<details>
<summary><b>Descarga por réplicas de GitHub para China continental</b></summary>

<!-- dl:mirror:es -->

Si GitHub va lento o no responde, descarga desde esta tabla. Los enlaces pasan por `gh-proxy.com`; si falla un instalador principal, prueba la alternativa 2 (`gh-proxy.org`), 3 (`ghproxy.net`) o 4 (`ghfast.top`). En otros formatos, cambia el dominio del principio del enlace por uno de estos. Son proxies de terceros: comprueba siempre el archivo con [SHA256SUMS.txt](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/SHA256SUMS.txt) de GitHub.

| Sistema | Lo habitual | Otros formatos (portátiles y más) |
| --- | --- | --- |
| Windows 10 / 11 (x64, ARM64); en Win7–8.1 se instala la versión web | [windows-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe)<br>alternativa [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) | [x64 .zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.zip) · [x64 .exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.exe) · [ARM64 .zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.zip) · [ARM64 .exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.exe) |
| Windows 7 de 64 bits (el instalador incluye navegador) | [windows7-x64-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe)<br>alternativa [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) | [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.zip) · [.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.exe) |
| Windows 7 de 32 bits (el instalador incluye navegador) | [windows7-x86-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe)<br>alternativa [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) | [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.zip) · [.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.exe) |
| macOS Apple Silicon | [macos-arm64.dmg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg)<br>alternativa [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) | [.pkg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.pkg) · [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable.zip) · [binario único](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable) |
| macOS Intel | [macos-x64.dmg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg)<br>alternativa [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) | [.pkg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.pkg) · [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable.zip) · [binario único](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable) |
| Linux x64 | [linux-x64.deb](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb)<br>alternativa [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) | [.rpm](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.rpm) · [.AppImage](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.AppImage) · [.tar.gz](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable.tar.gz) · [binario único](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable) |
| Linux arm64 | [linux-arm64.deb](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb)<br>alternativa [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) | [.rpm](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.rpm) · [.AppImage](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.AppImage) · [.tar.gz](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable.tar.gz) · [binario único](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable) |

<!-- dl:end -->

</details>

También puedes compilar desde el código:

Instala el último Rust stable (`rustup update stable`). Windows necesita las herramientas MSVC y macOS necesita Xcode.

```bash
git clone https://github.com/cniu6/proxyfilter-gui.git
cd proxyfilter-gui
cargo build --locked --release -p proxyfilter
./target/release/proxyfilter        # Windows: .\target\release\proxyfilter.exe
```

Para usar TUN o WinDivert en Windows, usa el script de empaquetado, que descarga y verifica los controladores (`cargo build` no los incluye):

```powershell
powershell -File installer/build.ps1 -Arch x64 -PortableOnly
```

<details>
<summary>Bibliotecas de desarrollo en Linux (Debian / Ubuntu)</summary>

```bash
sudo apt-get install -y build-essential pkg-config libfontconfig1-dev libfreetype6-dev \
  libsqlite3-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev \
  libxcb1-dev libxcb-render0-dev libxcb-shm0-dev libvulkan-dev libasound2-dev
```

</details>

### 2. Tres pasos

1. Añade tu nodo en la página **Nodos**.
2. Añade reglas en la página **Reglas**. Lo que no coincide sigue la regla final, que empieza en directo.
3. Elige un modo en la página **Motores** y arráncalo.

- **Todos los programas:** usa TUN. Requiere administrador o root y los programas no necesitan ajustes.
- **Sin privilegios:** usa el puerto proxy local y apunta los programas a `127.0.0.1:8765` (HTTP o SOCKS5).

En el primer arranque el motor está parado: no abre puertos ni toca el proxy del sistema, las rutas o el DNS.

## Capturas

Ventanas reales en Linux (interfaz en chino simplificado) con datos de ejemplo, tomadas el 2026-12-25. Siguen el tema de GitHub; haz clic para ver el original de 2720×1720.

<table>
  <tr>
    <td width="50%" align="center"><a href="../screenshots/rules-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/rules-dark.png" /><img src="../screenshots/rules-light.png" alt="Reglas" width="100%" /></picture></a><br /><b>Reglas</b></td>
    <td width="50%" align="center"><a href="../screenshots/connections-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/connections-dark.png" /><img src="../screenshots/connections-light.png" alt="Conexiones" width="100%" /></picture></a><br /><b>Conexiones</b></td>
  </tr>
  <tr>
    <td width="50%" align="center"><a href="../screenshots/proxies-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/proxies-dark.png" /><img src="../screenshots/proxies-light.png" alt="Nodos" width="100%" /></picture></a><br /><b>Nodos</b></td>
    <td width="50%" align="center"><a href="../screenshots/ports-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/ports-dark.png" /><img src="../screenshots/ports-light.png" alt="Puertos proxy" width="100%" /></picture></a><br /><b>Puertos proxy</b></td>
  </tr>
</table>

<details>
<summary><b>Más páginas</b></summary>

#### Motores

<a href="../screenshots/engines-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/engines-dark.png" /><img src="../screenshots/engines-light.png" alt="Motores" width="100%" /></picture></a>

#### Protección

<a href="../screenshots/protection-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/protection-dark.png" /><img src="../screenshots/protection-light.png" alt="Protección" width="100%" /></picture></a>

#### Ajustes

<a href="../screenshots/settings-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/settings-dark.png" /><img src="../screenshots/settings-light.png" alt="Ajustes" width="100%" /></picture></a>

</details>

<details>
<summary><b>Ventana y bandeja en macOS y Linux</b></summary>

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

Las imágenes de macOS son de una máquina macOS de GitHub, del 2026-12-24. Más ventanas de Linux: [Puertos proxy](../screenshots/platforms/linux-ports-select.png) · [Puertos proxy (compact)](../screenshots/platforms/linux-ports-compact-dark.png) · [Motores](../screenshots/platforms/linux-requirements.png)

</details>

## Motores

Se elige un motor principal; el puerto local y las reglas del cortafuegos de Windows pueden funcionar a la vez. Ningún modo carga una DLL en otros programas ni usa un LSP de Winsock.

| Modo | Sistema | Requisitos |
| :--- | :--- | :--- |
| **Puerto proxy local** | Windows · Linux · macOS | Sin privilegios |
| **Interfaz virtual TUN** (recomendado) | Windows · Linux · macOS | Admin/root. Windows necesita `wintun.dll` |
| Intercepción WinDivert | Windows | Admin y controlador WinDivert |
| Redirección nftables | Linux | root, `nft` e `iproute2` |
| Redirección eBPF | Linux | root, cgroup v2, kernel 5.14+ |
| Redirección pf | macOS | root, solo TCP |
| Network Extension | macOS | Tienes que firmar y empaquetar la extensión |
| Reglas del cortafuegos | Windows | Admin. Bloquea o permite, no reenvía |
| Controlador de filtro NDIS | Windows | Admin; incluye el controlador WinpkFilter (solo uso no comercial) |
| Puerta de enlace LAN | Linux | root, `nft` e `iproute2`. Solo otros equipos que usan este como puerta de enlace; inactiva hasta elegirla |

Límites de cada modo: [Motores y enrutamiento](../ENGINES_AND_ROUTING.md).

## Línea de comandos

Los subcomandos integrados devuelven JSON y ocultan las contraseñas; scripts y agentes de IA pueden llamarlos directamente.

```bash
# Ver el estado
proxyfilter status
# Añadir un nodo
proxyfilter proxies add --name hk --protocol socks5 --host 127.0.0.1 --port 1080
# Enviar un programa por él
proxyfilter rules add --action proxy:<ID> --process chrome.exe
# Probar qué regla toca un dominio
proxyfilter rules test --domain api.github.com
# Ejecutar sin ventana
proxyfilter --headless
```

Referencia completa: [guía para agentes](../../agent-readme.md).

## Datos y seguridad

- La configuración está en `%LOCALAPPDATA%\ProxyFilterGUI` (Windows), `~/.local/share/proxyfiltergui` (Linux) o `~/Library/Application Support/ProxyFilterGUI` (macOS). Se cambia con `--data-dir`.
- La configuración guarda contraseñas de nodos; puedes activar el cifrado en Ajustes. Los archivos de migración exportados van en texto plano.
- Los binarios no están firmados. La versión y la suma de verificación se leen solo de GitHub, directamente o a través de su proxy. Si falla la descarga directa, se usan espejos de terceros integrados y el archivo se sigue comprobando con la suma de GitHub. Para evitar los espejos, escriba `direct` o su propio proxy en la casilla de proxy de actualizaciones.

## Estado

Versión 0.04, en desarrollo. La intercepción WinDivert, la extensión de macOS y el soporte de varias tarjetas no se han verificado en equipos reales. Las traducciones salvo chino, inglés y japonés son automáticas y sin revisar.

## Documentación

[Índice](../INDEX.md) · [Descarga e instalación](../INSTALL.md) · [Motores y enrutamiento](../ENGINES_AND_ROUTING.md) · [Página de reglas](../RULES_PAGE.md) · [Puertos proxy](../PROXY_PORTS.md) · [Herramientas](../QUICK_TOOLS.md) · [Arquitectura](../ARCHITECTURE.md) · [Compilación y pruebas](../TESTING.md)

La documentación está principalmente en chino.

## Contribuir

Lee las [normas de desarrollo](../../CLAUDE.md) antes de confirmar cambios y ejecuta:

```bash
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace --all-targets
```

```text
crates/proxyfilter-core     configuración, motor de reglas, formatos, estadísticas
crates/proxyfilter-engine   escucha, reenvío y motores por sistema
crates/proxyfilter          interfaz, CLI, servicio
```

## Créditos y licencia

Los motores transparentes siguen a [ProxyBridge](https://github.com/InterceptSuite/ProxyBridge) y el estilo a [Argus](https://github.com/Ray-lea/Argus).

Licencia [MIT](../../LICENSE).
