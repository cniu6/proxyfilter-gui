<div align="center">

<img src="crates/proxyfilter/resources/icons/logo-128.png" width="80" height="80" alt="ProxyFilterGUI Logo" />

# ProxyFilterGUI

**Enrutador de proxy de escritorio multiplataforma, ligero y moderno, en Rust nativo, con separación transparente del tráfico por aplicación**

*Creado con GPUI Kit y Tokio.*

<p>
  <a href="README.md"><img src="https://flagcdn.com/w20/cn.png" alt="CN" /> 简体中文</a> ·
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
</p>

[![Rust](https://img.shields.io/badge/Rust-stable-orange?logo=rust)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-GPUI%20Kit%201.1-6f42c1)](https://gpui-kit.com/)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20Linux%20%7C%20macOS-0078d4)](https://github.com/cniu6/proxyfilter-gui)
[![License](https://img.shields.io/badge/License-MIT-blue)](LICENSE)

[Capturas de pantalla](#capturas-de-pantalla) · [Características](#características) · [Matriz de motores](#matriz-de-motores) · [Descarga y empaquetado](#descarga-y-empaquetado) · [Compilar desde el código fuente](#compilar-desde-el-código-fuente)

</div>

---

*Esta página se ha traducido automáticamente; [la versión en inglés](README.en.md) es la que prevalece.*

## Introducción

**ProxyFilterGUI 0.01** combina una ventana de escritorio nativa y un motor de enrutamiento asíncrono. Ejecuta `proxyfilter --version` para comprobar tu copia. La versión del código fuente no implica que exista una versión publicada.

- Un perfil nuevo selecciona TUN y permanece detenido, por lo que el primer inicio en el escritorio no abre ningún puerto. Un perfil nuevo sin interfaz gráfica (headless) sí inicia TUN. Usa el [ejemplo de loopback](agent-readme.md) para pruebas locales.
- Al iniciar un motor también se abre el puerto Mixed local `127.0.0.1:8765`. Si el 8765 está ocupado, esa ejecución usa un puerto libre entre 8761 y 8770 y la app lo muestra. El antiguo valor predeterminado `127.0.0.1:17890`, si no se modificó, pasa a 8765, así que actualiza los clientes que apunten al puerto antiguo.
- Las solicitudes sin coincidencia usan la regla predeterminada. Elige **Bloquear** para impedir las conexiones directas del tráfico sin coincidencia.
- Los registros de tráfico en vivo se guardan en un búfer de memoria de 10 MiB. El archivo de diagnóstico local solo almacena una marca de tiempo, la versión, el tipo de compilación y el código de evento.

---

## Capturas de pantalla

### Interfaz actual

Ventanas reales de Linux con la interfaz en chino simplificado, una captura clara y otra oscura por página, todas originales de 2720×1720 (escala 2x). Haz clic en una imagen para verla a tamaño completo. Los nodos, las reglas y el tráfico son datos de demostración en direcciones de loopback. Esta versión de la interfaz aún no se ha capturado en un escritorio Windows o macOS.

#### Resumen

velocidades en vivo, gráfico de velocidad, totales por app y por nodo, topología de enrutamiento

<img src="docs/screenshots/overview-light.png" alt="Resumen (claro)" width="100%" />

<img src="docs/screenshots/overview-dark.png" alt="Resumen (oscuro)" width="100%" />

#### Conexiones

cada conexión por programa, protocolo y estado

<img src="docs/screenshots/connections-light.png" alt="Conexiones (claro)" width="100%" />

<img src="docs/screenshots/connections-dark.png" alt="Conexiones (oscuro)" width="100%" />

#### Reglas de enrutamiento

arrastrar para reordenar, recuento de coincidencias, regla predeterminada que no se puede eliminar

<img src="docs/screenshots/rules-light.png" alt="Reglas de enrutamiento (claro)" width="100%" />

<img src="docs/screenshots/rules-dark.png" alt="Reglas de enrutamiento (oscuro)" width="100%" />

#### Proxies

nodos, grupos, cadenas y latencia

<img src="docs/screenshots/proxies-light.png" alt="Proxies (claro)" width="100%" />

<img src="docs/screenshots/proxies-dark.png" alt="Proxies (oscuro)" width="100%" />

#### Ajustes

categorías y búsqueda a la izquierda

<img src="docs/screenshots/settings-light.png" alt="Ajustes (claro)" width="100%" />

<img src="docs/screenshots/settings-dark.png" alt="Ajustes (oscuro)" width="100%" />

<details>
<summary><b>Mostrar las demás páginas: puertos proxy, motores, protección avanzada, utilidades</b></summary>

#### Puertos proxy

escuchas independientes y proxy del sistema

<img src="docs/screenshots/ports-light.png" alt="Puertos proxy (claro)" width="100%" />

<img src="docs/screenshots/ports-dark.png" alt="Puertos proxy (oscuro)" width="100%" />

#### Motores

comprobación e instalación de dependencias, modos disponibles

<img src="docs/screenshots/engines-light.png" alt="Motores (claro)" width="100%" />

<img src="docs/screenshots/engines-dark.png" alt="Motores (oscuro)" width="100%" />

#### Protección avanzada

detección de bucles, límites de UDP y de conexiones

<img src="docs/screenshots/protection-light.png" alt="Protección avanzada (claro)" width="100%" />

<img src="docs/screenshots/protection-dark.png" alt="Protección avanzada (oscuro)" width="100%" />

#### Utilidades

una utilidad por pestaña

<img src="docs/screenshots/tools-light.png" alt="Utilidades (claro)" width="100%" />

<img src="docs/screenshots/tools-dark.png" alt="Utilidades (oscuro)" width="100%" />

</details>

### Vistas previas de macOS y Linux

Los botones de ventana y el menú de la bandeja de cada plataforma, capturados el 2026-12-24.

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/macos-overview.png" alt="Resumen en macOS (claro)" /><br />
      <sub><b>Resumen claro en macOS</b>: botones de semáforo nativos, ventana real en una máquina macOS de GitHub</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/macos-tray.png" alt="Menú de la bandeja en macOS" /><br />
      <sub><b>Menú de la bandeja en macOS</b>: icono adaptable en la barra de menús · Abrir / Ocultar / Salir</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/linux-wayland-gnome.png" alt="Linux Wayland GNOME (Mutter)" /><br />
      <sub><b>Linux Wayland · GNOME</b>: ventana anidada en Mutter 46.2 con barra de título dibujada por la app</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/linux-kde-tray.png" alt="Bandeja StatusNotifier en Linux KDE" /><br />
      <sub><b>Linux KDE</b>: escritorio Plasma 5.27, con el icono de la bandeja y el menú abajo a la derecha</sub>
    </td>
  </tr>
</table>

> La verificación en hardware real de los cambios de la versión 0.01 en macOS y de Network Extension sigue pendiente.

Más ventanas de Linux X11: [selección de puertos](docs/screenshots/platforms/linux-ports-select.png), [modo oscuro compacto](docs/screenshots/platforms/linux-ports-compact-dark.png) y [comprobación de requisitos](docs/screenshots/platforms/linux-requirements.png). Ejecuta `bash scripts/check-unix-desktop.sh` en cualquiera de las dos plataformas para probar una compilación de escritorio local sin empaquetar.

---

## Características

- **Escritorio nativo en tres plataformas**
  - **Windows 11/10**: fondo Fluent (`Auto` / `Mica` / `Mica Alt` / `Acrylic` / sólido), sincronización con el color de énfasis del sistema, elevación UAC con nueva verificación, servicio en segundo plano (`ProxyFilterService`).
  - **macOS**: barra de título arrastrable con botones de semáforo nativos, activación automática, icono de bandeja claro/oscuro, atribución de procesos en loopback.
  - **Linux**: bandeja StatusNotifier, reactivación de la instancia única por socket, directorios de datos XDG, escalado HiDPI en X11.
  - **Las tres**: el icono de la bandeja sigue el tema claro u oscuro del sistema, y volver a iniciar la app con la misma carpeta de datos trae al frente la ventana en ejecución.
- **Tema de tres estados y animaciones fluidas**: `Auto` (según el sistema) / `Light` / `Dark`, cambio con onda circular, indicador de navegación deslizante y transiciones de páginas, secciones de ajustes y pestañas (se pueden desactivar).
- **14 idiomas + paquetes JSON externos**: chino simplificado / chino tradicional / inglés / español / alemán / japonés / coreano / francés / ruso / turco / portugués (Brasil) / hebreo / ucraniano / árabe. La app usa por defecto el idioma del sistema. Las traducciones que no son al chino, inglés o japonés se han generado automáticamente y aún no las han revisado hablantes nativos. En hebreo y árabe el texto va de derecha a izquierda, pero la disposición no se refleja. Los paquetes JSON externos se cargan en caliente, con el inglés como respaldo; los fallos de inicio muestran una ventana de diagnóstico bilingüe con el campo exacto que falla.
- **Tablas densas y motor de reglas**: listas virtuales, iconos nativos de `.exe`, prioridad al arrastrar la fila completa, instantáneas puntuales de procesos, gestor de perfiles con importación y exportación de **TOML / JSON / Clash YAML / Proxifier PPX**.
- **Disposición ajustable**: arrastra las columnas de las tablas (doble clic para ajustar al contenido) y los bordes de los diálogos para cambiar su tamaño; los tamaños se recuerdan.
- **Ruta UDP independiente**: una misma regla puede enviar UDP con una acción distinta de la de TCP, con su propio nodo y adaptador de red de salida. Los adaptadores se eligen en una cuadrícula de tarjetas, con detalles al pasar el cursor.
- **Ventanas pequeñas compactas**: por debajo de 900 px de ancho la barra lateral pasa a ser de iconos, por debajo de 760 px los botones de herramientas muestran solo el icono (pasa el cursor para ver el nombre); la ventana se reduce hasta 560×440.
- **Importar, exportar y trasladar la configuración**: la página de nodos importa y exporta nodos; Ajustes → Copia de seguridad y traslado reúne nodos, grupos, cadenas, reglas, puertos proxy, perfiles y preferencias de la interfaz en un archivo. Las contraseñas de proxy van en texto plano, así que guárdalo bien; el inicio automático, el modo estricto y el proxy del sistema no se trasladan.
- **Motores combinados**: un motor principal a la vez, con el puerto Mixed local (activado por defecto) y, en Windows, las reglas de firewall WFP funcionando junto a él.
- **Limpieza tras un fallo**: las rutas temporales, las entradas del firewall y el proxy del sistema se eliminan en cuanto la app termina de forma inesperada; tras un reinicio o un corte de energía, en el siguiente inicio de sesión o de la app. Consulta los [detalles](docs/ADVANCED_PROTECTION.md#异常退出后的清理) (en chino).
- **Modo estricto (Windows, desactivado por defecto)**: bloquea desde el arranque las conexiones salientes que eluden el enrutamiento y levanta el bloqueo mientras la app se ejecuta como administrador. Usa TUN para evitar fugas. Desactívalo en **Protección** o con `proxyfilter --strict-off` desde un terminal de administrador. Consulta los [detalles](docs/ADVANCED_PROTECTION.md#严格模式windows) (en chino).
- **Instalación de dependencias que faltan (Linux)**: cuando falta `iproute2`, `nftables` o el módulo `tun`, la página **Motores** muestra el comando y lo instala tras la solicitud de autorización del sistema.

---

## Matriz de motores

Todos los modos transparentes funcionan **sin inyección** (sin inyección de DLL ni Winsock LSP). Los motores principales no funcionan a la vez; el puerto Mixed y las reglas de firewall WFP se pueden añadir encima:

| Motor | Plataforma | Requisitos | Notas |
| :--- | :--- | :--- | :--- |
| **Adaptador TUN** (`smoltcp`) | Win / Linux / macOS | administrador / root; Win necesita `wintun.dll` firmado | Recomendado: TCP/UDP de doble pila para todas las apps, exclusión integrada de los proxies ascendentes |
| **Interceptación con WinDivert** | Windows | administrador + `WinDivert.dll` / `WinDivert64.sys` | Mapa de bits de puertos sin bloqueos al estilo de ProxyBridge + relé NAT |
| **Redirección con callout de WFP** | Windows | administrador + controlador firmado | Redirección en el kernel hacia loopback con atribución de procesos |
| **Redirección por app con nftables** | Linux | root + `nft` + `iproute2` | Tabla propia `inet proxyfilter`, se limpia automáticamente al detener |
| **Hooks de conexión eBPF** | Linux | root + cgroup v2 + kernel 5.14+ | Reescribe los destinos dentro del kernel, sin cambios en el firewall |
| **Network Extension** | macOS | paquete de aplicación firmado | Proxy transparente por app admitido por Apple, sin root |
| **Redirección pf** | macOS | root | Ancla pf dedicada + `DIOCNATLOOK` |
| **Firewall WFP de Windows** | Windows | administrador (sin controlador adicional) | Bloqueo por app / CIDR / puerto y protección contra fugas, limpieza automática al salir |
| **Salida por adaptador fijo** | Win / Linux / macOS | administrador / root | Fijación al adaptador de red sin abrir puertos; si el adaptador desaparece, pasa a conexión directa o bloquea |
| **Puerto Mixed local + proxy del sistema** | todas | **sin administrador** | `HTTP` / `CONNECT` / `SOCKS5 TCP+UDP` / `SOCKS4(a)` en loopback, contraseña opcional, proxy del sistema con un clic que se restaura al detener |

---

## Descarga y empaquetado

Qué archivo descargar para tu sistema, cómo instalarlo y cómo abrir por primera vez la app sin firmar en macOS: consulta [Descargar e instalar](docs/INSTALL.md#english).

Abre **Ajustes → Acerca de** para buscar versiones estables en [GitHub Releases](https://github.com/cniu6/proxyfilter-gui/releases). Si no se puede acceder a GitHub, introduce un proxy de reenvío HTTP(S) para esta sesión y vuelve a intentarlo. Revisa la versión, confirma la descarga y sigue su progreso. Tras la verificación SHA-256, confirma de nuevo para abrir el instalador o reemplazar una copia portátil conservando una copia de seguridad. Esto último surte efecto en el siguiente inicio.

| Plataforma | Compilación | Resultado |
| --- | --- | --- |
| Windows x64 | `powershell -File installer/build.ps1` | EXE portátil, ZIP con guía y licencias, e instalador NSIS 3. Usa `-PortableOnly` para omitir NSIS. Wintun y WinDivert van incluidos por defecto y se extraen cuando hacen falta |
| Linux y macOS | [Empaquetado nativo](docs/UNIX_PACKAGING.md) | Archivos portátiles x64 y arm64, binarios sueltos para actualizaciones, `.deb`, `.rpm` y `.AppImage` para Linux, `.pkg` y `.dmg` para macOS |
| GitHub Actions | [Flujo de compilación](.github/workflows/ci.yml) | Un `build` manual o el envío de una etiqueta `v*` empaqueta los seis destinos (24 archivos) con `SHA256SUMS.txt`. Una etiqueta además los sube a un borrador de Release que publica un mantenedor. Sin firmar |

Usa Tab o Mayús+Tab para navegar y Entrar o Espacio para activar los controles. Las etiquetas para lectores de pantalla cubren la navegación, las opciones segmentadas y el progreso de las actualizaciones. Consulta la [cobertura](docs/R12_WINDOW_ACCEPTANCE.md).

Los agentes pueden usar `proxyfilter --help` y la [guía de la CLI](agent-readme.md) incluida sin un servidor MCP. Usa `--data-dir <PATH>` para aislar los datos. `--headless` inicia de inmediato el motor seleccionado, incluido TUN en una carpeta vacía. La guía incluye un ejemplo de loopback acotado.


---

## Compilar desde el código fuente

```powershell
cargo fmt --all -- --check
cargo clippy --offline --locked --workspace --no-default-features -- -D warnings
cargo clippy --offline --locked --workspace --all-targets -- -D warnings
cargo test --offline --locked --workspace --all-targets
cargo build --offline --locked --release -p proxyfilter
```

Documentación: [Índice](docs/INDEX.md) · [Arquitectura](docs/ARCHITECTURE.md) · [Motores y enrutamiento](docs/ENGINES_AND_ROUTING.md) · [Sistema de diseño de la interfaz](docs/UI_DESIGN_SYSTEM.md) · [Localización y diagnóstico](docs/LOCALIZATION_AND_DIAGNOSTICS.md) · [Pruebas](docs/TESTING.md)

## Referencias

- [InterceptSuite/ProxyBridge](https://github.com/InterceptSuite/ProxyBridge): herramienta multiplataforma que envía a través de proxies el TCP y el UDP de las apps elegidas. Su interceptación con WinDivert y su relé local en Windows, sus hooks de conexión eBPF con un relé epoll en Linux, su mapa de bits de decisión por puerto y su manejo de grandes cantidades de conexiones son la referencia principal de los motores transparentes de este proyecto.
- [Ray-lea/Argus](https://github.com/Ray-lea/Argus): otra app de escritorio con GPUI; el estilo de la interfaz (tablas densas, tarjetas de resumen, barra lateral y capas esmeriladas) sigue el suyo. Consulta el [estudio de estilo](docs/STYLE_STUDY_AND_REMAINING_WORK.md) (en chino).

Más comparaciones: [referencias de herramientas de proxy](docs/REFERENCES.md) (en chino).

## Licencia

Publicado bajo la licencia [MIT](LICENSE).
