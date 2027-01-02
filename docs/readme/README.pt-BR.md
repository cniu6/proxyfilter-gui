<div align="center">

<img src="../../crates/proxyfilter/resources/icons/logo-128.png" width="88" height="88" alt="ProxyFilterGUI" />

# ProxyFilterGUI

### Escolha por onde sai o tráfego de cada programa

Cliente proxy de desktop que roteia por programa, domínio e IP · Windows / Linux / macOS · Rust nativo · sem injeção em processos

[![Platform](https://img.shields.io/badge/Windows%20%7C%20Linux%20%7C%20macOS-0078d4)](#)
[![Rust](https://img.shields.io/badge/Rust-stable-orange?logo=rust)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-GPUI%20Kit%201.1-6f42c1)](https://gpui-kit.com/)
[![License](https://img.shields.io/badge/License-MIT-blue)](../../LICENSE)

**[Recursos](#recursos) · [Início rápido](#início-rápido) · [Capturas](#capturas) · [Motores](#motores) · [Linha de comando](#linha-de-comando) · [Documentação](#documentação)**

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
  <a href="README.pt-BR.md"><img src="https://flagcdn.com/w20/br.png" alt="BR" /> <b>Português (Brasil)</b></a> ·
  <a href="README.he.md"><img src="https://flagcdn.com/w20/il.png" alt="IL" /> עברית</a> ·
  <a href="README.uk.md"><img src="https://flagcdn.com/w20/ua.png" alt="UA" /> Українська</a> ·
  <a href="README.ar.md"><img src="https://flagcdn.com/w20/sa.png" alt="SA" /> العربية</a>
</sub></p>

</div>

<a href="../screenshots/overview-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/overview-dark.png" /><img src="../screenshots/overview-light.png" alt="Visão geral do tráfego" width="100%" /></picture></a>

Navegador por Hong Kong, música por Tóquio, rede do escritório direta e domínios de anúncios bloqueados. Uma tabela de regras, sem configurar proxy em cada programa.

| Você quer | A regra |
| --- | --- |
| Fixar o navegador em um nó | programa = `chrome.exe` → proxy |
| Deixar a LAN fora do proxy | destino = `192.168.0.0/16` → direto |
| Bloquear anúncios e rastreadores | domínio = `*.ads.example.com` → bloquear |
| Mandar um gerenciador de downloads pela segunda placa | programa = `downloader.exe` → interface |

## Recursos

| | |
| :--- | :--- |
| **Regras** | Por programa, domínio, IP/CIDR, porta e protocolo; ordem por arrastar. Saída: direta, nó, grupo, cadeia, interface ou bloqueio, com escolha separada para UDP. Contagem de acertos e teste de regras. |
| **Nós** | SOCKS5, SOCKS4a, HTTP, HTTPS, Shadowsocks, [L2TP / L2TP+IPsec / PPTP VPN](../VPN_NODES.md). Grupos, cadeias, teste de latência e DNS por nó. |
| **Portas proxy** | Até 32 entradas HTTP/SOCKS independentes, cada uma com nó, interface, senha e clientes permitidos. Um clique para usar como proxy do sistema. |
| **Várias placas** | Escuta em várias interfaces; na saída, soma ou reserva por prioridade. |
| **Visibilidade** | Velocidade ao vivo, totais por aplicativo e nó, registro de conexões e topologia. |
| **Na inicialização** | Serviço que roda antes do login e seus scripts na inicialização. |
| **Faz a limpeza** | Depois de uma falha, remove rotas, regras de firewall e proxy do sistema que criou. No Windows há um modo estrito, desligado por padrão. |
| **Migração** | Importe e exporte regras em TOML, JSON, Clash YAML ou Proxifier PPX; toda a configuração em um arquivo. |
| **Ferramentas** | Uso de portas, reconexão Wi-Fi, informações de IP, consulta DNS, teste de porta, scripts de inicialização. |
| **Interface** | Tema claro e escuro conforme o sistema, ícone na bandeja, 14 idiomas. |

## Início rápido

### 1. Compile

A **versão 0.04** está disponível: [página da versão `v0.04`](https://github.com/cniu6/proxyfilter-gui/releases/tag/v0.04). Os instaladores não são assinados. [Download e instalação](../INSTALL.md) explica como abri-los.

<!-- dl:direct:pt-BR -->

| Sistema | Em geral, baixe | Outros formatos (portáteis e mais) |
| --- | --- | --- |
| Windows 10 / 11 (x64, ARM64); Win7–8.1 recebem a versão web | [windows-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) | [x64 .zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.zip) · [x64 .exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.exe) · [ARM64 .zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.zip) · [ARM64 .exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.exe) |
| Windows 7 64 bits (o instalador inclui um navegador) | [windows7-x64-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) | [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.zip) · [.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.exe) |
| Windows 7 32 bits (o instalador inclui um navegador) | [windows7-x86-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) | [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.zip) · [.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.exe) |
| macOS Apple Silicon | [macos-arm64.dmg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) | [.pkg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.pkg) · [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable.zip) · [binário único](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable) |
| macOS Intel | [macos-x64.dmg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) | [.pkg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.pkg) · [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable.zip) · [binário único](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable) |
| Linux x64 | [linux-x64.deb](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) | [.rpm](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.rpm) · [.AppImage](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.AppImage) · [.tar.gz](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable.tar.gz) · [binário único](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable) |
| Linux arm64 | [linux-arm64.deb](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) | [.rpm](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.rpm) · [.AppImage](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.AppImage) · [.tar.gz](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable.tar.gz) · [binário único](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable) |

Somas de verificação: [SHA256SUMS.txt](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/SHA256SUMS.txt). Todos os arquivos também estão na [página da versão v0.04](https://github.com/cniu6/proxyfilter-gui/releases/tag/v0.04). As versões portáteis para Windows 7 precisam do Chrome ou do Edge.

<!-- dl:end -->

<details>
<summary><b>Download por espelhos do GitHub para a China continental</b></summary>

<!-- dl:mirror:pt-BR -->

Se o GitHub estiver lento ou fora do ar, baixe por esta tabela. Os links passam por `gh-proxy.com`; se um instalador principal falhar, tente a reserva 2 (`gh-proxy.org`), 3 (`ghproxy.net`) ou 4 (`ghfast.top`). Nos outros formatos, troque o domínio no início do link por um deles. São proxies de terceiros: confira sempre o arquivo com o [SHA256SUMS.txt](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/SHA256SUMS.txt) do GitHub.

| Sistema | Em geral, baixe | Outros formatos (portáteis e mais) |
| --- | --- | --- |
| Windows 10 / 11 (x64, ARM64); Win7–8.1 recebem a versão web | [windows-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe)<br>reserva [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) | [x64 .zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.zip) · [x64 .exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.exe) · [ARM64 .zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.zip) · [ARM64 .exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.exe) |
| Windows 7 64 bits (o instalador inclui um navegador) | [windows7-x64-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe)<br>reserva [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) | [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.zip) · [.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.exe) |
| Windows 7 32 bits (o instalador inclui um navegador) | [windows7-x86-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe)<br>reserva [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) | [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.zip) · [.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.exe) |
| macOS Apple Silicon | [macos-arm64.dmg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg)<br>reserva [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) | [.pkg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.pkg) · [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable.zip) · [binário único](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable) |
| macOS Intel | [macos-x64.dmg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg)<br>reserva [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) | [.pkg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.pkg) · [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable.zip) · [binário único](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable) |
| Linux x64 | [linux-x64.deb](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb)<br>reserva [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) | [.rpm](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.rpm) · [.AppImage](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.AppImage) · [.tar.gz](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable.tar.gz) · [binário único](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable) |
| Linux arm64 | [linux-arm64.deb](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb)<br>reserva [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) | [.rpm](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.rpm) · [.AppImage](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.AppImage) · [.tar.gz](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable.tar.gz) · [binário único](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable) |

<!-- dl:end -->

</details>

Você também pode compilar do código:

Instale o Rust stable mais recente (`rustup update stable`). No Windows são necessárias as ferramentas MSVC; no macOS, o Xcode.

```bash
git clone https://github.com/cniu6/proxyfilter-gui.git
cd proxyfilter-gui
cargo build --locked --release -p proxyfilter
./target/release/proxyfilter        # Windows: .\target\release\proxyfilter.exe
```

Para usar TUN ou WinDivert no Windows, use o script de empacotamento, que baixa e verifica os drivers (`cargo build` não os inclui):

```powershell
powershell -File installer/build.ps1 -Arch x64 -PortableOnly
```

<details>
<summary>Bibliotecas de desenvolvimento no Linux (Debian / Ubuntu)</summary>

```bash
sudo apt-get install -y build-essential pkg-config libfontconfig1-dev libfreetype6-dev \
  libsqlite3-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev \
  libxcb1-dev libxcb-render0-dev libxcb-shm0-dev libvulkan-dev libasound2-dev
```

</details>

### 2. Três passos

1. Adicione seu nó na página **Nós**.
2. Adicione regras na página **Regras**. O que não casar segue a regra padrão final, que começa direta.
3. Escolha um modo na página **Motores** e inicie.

- **Todos os programas:** use TUN. Exige administrador ou root; os programas não precisam de ajuste.
- **Sem elevação:** use a porta proxy local e aponte os programas para `127.0.0.1:8765` (HTTP ou SOCKS5).

Na primeira abertura o motor está parado: nenhuma porta aberta; proxy do sistema, rotas e DNS intocados.

## Capturas

Janelas reais no Linux (interface em chinês simplificado) com dados de demonstração, de 2026-12-25. As imagens seguem o tema do GitHub; clique para ver o original 2720×1720.

<table>
  <tr>
    <td width="50%" align="center"><a href="../screenshots/rules-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/rules-dark.png" /><img src="../screenshots/rules-light.png" alt="Regras" width="100%" /></picture></a><br /><b>Regras</b></td>
    <td width="50%" align="center"><a href="../screenshots/connections-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/connections-dark.png" /><img src="../screenshots/connections-light.png" alt="Conexões" width="100%" /></picture></a><br /><b>Conexões</b></td>
  </tr>
  <tr>
    <td width="50%" align="center"><a href="../screenshots/proxies-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/proxies-dark.png" /><img src="../screenshots/proxies-light.png" alt="Nós" width="100%" /></picture></a><br /><b>Nós</b></td>
    <td width="50%" align="center"><a href="../screenshots/ports-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/ports-dark.png" /><img src="../screenshots/ports-light.png" alt="Portas proxy" width="100%" /></picture></a><br /><b>Portas proxy</b></td>
  </tr>
</table>

<details>
<summary><b>Mais páginas</b></summary>

#### Motores

<a href="../screenshots/engines-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/engines-dark.png" /><img src="../screenshots/engines-light.png" alt="Motores" width="100%" /></picture></a>

#### Proteção

<a href="../screenshots/protection-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/protection-dark.png" /><img src="../screenshots/protection-light.png" alt="Proteção" width="100%" /></picture></a>

#### Configurações

<a href="../screenshots/settings-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/settings-dark.png" /><img src="../screenshots/settings-light.png" alt="Configurações" width="100%" /></picture></a>

</details>

<details>
<summary><b>Janela e bandeja no macOS e Linux</b></summary>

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

As imagens do macOS vêm de uma máquina macOS do GitHub, de 2026-12-24. Mais janelas do Linux: [Portas proxy](../screenshots/platforms/linux-ports-select.png) · [Portas proxy (compact)](../screenshots/platforms/linux-ports-compact-dark.png) · [Motores](../screenshots/platforms/linux-requirements.png)

</details>

## Motores

Escolha um motor principal; a porta proxy local e as regras de firewall do Windows podem rodar junto. Nenhum modo carrega DLL em outros programas nem usa Winsock LSP.

| Modo | Sistema | Requisitos |
| :--- | :--- | :--- |
| **Porta proxy local** | Windows · Linux · macOS | Sem elevação |
| **Placa virtual TUN** (recomendado) | Windows · Linux · macOS | Admin/root. Windows precisa de `wintun.dll` |
| Interceptação WinDivert | Windows | Admin e driver WinDivert |
| Redirecionamento nftables | Linux | root, `nft` e `iproute2` |
| Redirecionamento eBPF | Linux | root, cgroup v2, kernel 5.14+ |
| Redirecionamento pf | macOS | root, só TCP |
| Network Extension | macOS | Você precisa assinar e empacotar a extensão |
| Regras de firewall | Windows | Admin. Bloqueia ou libera, não encaminha |
| Driver de filtro NDIS | Windows | Admin; driver WinpkFilter incluído (apenas uso não comercial) |
| Gateway de rede local | Linux | root, `nft` e `iproute2`. Só outros aparelhos que usam esta máquina como gateway; desligado até ser escolhido |

Limites de cada modo: [Motores e roteamento](../ENGINES_AND_ROUTING.md).

## Linha de comando

Os subcomandos embutidos retornam JSON e ocultam senhas; scripts e agentes de IA podem chamá-los direto.

```bash
# Ver o estado
proxyfilter status
# Adicionar um nó
proxyfilter proxies add --name hk --protocol socks5 --host 127.0.0.1 --port 1080
# Enviar um programa por ele
proxyfilter rules add --action proxy:<ID> --process chrome.exe
# Testar qual regra um domínio atinge
proxyfilter rules test --domain api.github.com
# Rodar sem janela
proxyfilter --headless
```

Referência completa: [guia para agentes](../../agent-readme.md).

## Dados e segurança

- As configurações ficam em `%LOCALAPPDATA%\ProxyFilterGUI` (Windows), `~/.local/share/proxyfiltergui` (Linux) ou `~/Library/Application Support/ProxyFilterGUI` (macOS). Mude com `--data-dir`.
- A configuração guarda senhas dos nós; dá para ativar a criptografia em Configurações. Arquivos de migração exportados são texto puro.
- Os binários não são assinados. A versão e a soma de verificação são lidas apenas do GitHub, diretamente ou pelo seu proxy. Se o download direto falhar, são usados espelhos de terceiros embutidos, e o arquivo continua sendo conferido com a soma do GitHub. Para evitar espelhos, digite `direct` ou seu proxy no campo de proxy da atualização.

## Situação

Versão 0.04, em desenvolvimento. A interceptação WinDivert, a extensão do macOS e o suporte a várias placas não foram verificados em máquinas reais. Fora chinês, inglês e japonês, as traduções são automáticas e sem revisão.

## Documentação

[Índice](../INDEX.md) · [Download e instalação](../INSTALL.md) · [Motores e roteamento](../ENGINES_AND_ROUTING.md) · [Página de regras](../RULES_PAGE.md) · [Portas proxy](../PROXY_PORTS.md) · [Ferramentas](../QUICK_TOOLS.md) · [Arquitetura](../ARCHITECTURE.md) · [Compilação e testes](../TESTING.md)

A documentação do projeto é principalmente em chinês.

## Contribuir

Leia as [regras de desenvolvimento](../../CLAUDE.md) antes de enviar e rode:

```bash
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace --all-targets
```

```text
crates/proxyfilter-core     configuração, motor de regras, formatos, estatísticas
crates/proxyfilter-engine   escuta, encaminhamento, motores por sistema
crates/proxyfilter          interface, CLI, serviço
```

## Créditos e licença

Os motores transparentes seguem o [ProxyBridge](https://github.com/InterceptSuite/ProxyBridge); o visual, o [Argus](https://github.com/Ray-lea/Argus).

Licença [MIT](../../LICENSE).
