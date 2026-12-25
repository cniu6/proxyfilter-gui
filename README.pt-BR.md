<div align="center">

<img src="crates/proxyfilter/resources/icons/logo-128.png" width="80" height="80" alt="ProxyFilterGUI Logo" />

# ProxyFilterGUI

**Roteador de proxy para desktop, multiplataforma, leve e moderno, em Rust nativo, com divisão transparente do tráfego por aplicativo**

*Feito com GPUI Kit e Tokio.*

<p>
  <a href="README.md"><img src="https://flagcdn.com/w20/cn.png" alt="CN" /> 简体中文</a> ·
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
</p>

[![Rust](https://img.shields.io/badge/Rust-stable-orange?logo=rust)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-GPUI%20Kit%201.1-6f42c1)](https://gpui-kit.com/)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20Linux%20%7C%20macOS-0078d4)](https://github.com/cniu6/proxyfilter-gui)
[![License](https://img.shields.io/badge/License-MIT-blue)](LICENSE)

[Capturas de tela](#capturas-de-tela) · [Recursos](#recursos) · [Matriz de motores](#matriz-de-motores) · [Download e empacotamento](#download-e-empacotamento) · [Compilar a partir do código-fonte](#compilar-a-partir-do-código-fonte)

</div>

---

*Esta página foi traduzida automaticamente; [a versão em inglês](README.en.md) é a que prevalece.*

## Introdução

O **ProxyFilterGUI 0.01** combina uma janela de desktop nativa e um motor de roteamento assíncrono. Execute `proxyfilter --version` para verificar sua cópia. A versão do código-fonte não significa que exista uma versão publicada.

- Um perfil novo seleciona o TUN e permanece parado, portanto a primeira abertura no desktop não abre nenhuma porta. Um perfil novo sem interface gráfica (headless) inicia o TUN. Use o [exemplo de loopback](agent-readme.md) para testes locais.
- Iniciar um motor também abre a porta Mixed local `127.0.0.1:8765`. Se a 8765 estiver ocupada, essa execução usa uma porta livre entre 8761 e 8770 e o app a mostra. O antigo padrão `127.0.0.1:17890`, se não foi alterado, passa para 8765; atualize os clientes que apontam para a porta antiga.
- As solicitações sem correspondência usam a regra padrão. Escolha **Bloquear** para impedir conexões diretas do tráfego sem correspondência.
- Os registros de tráfego ao vivo ficam em um buffer de memória de 10 MiB. O arquivo de diagnóstico local guarda apenas data e hora, versão, tipo de compilação e código do evento.

---

## Capturas de tela

### Interface atual

Janelas reais do Linux com a interface em chinês simplificado, uma captura clara e uma escura por página, todas originais de 2720×1720 (escala 2x). Clique em uma imagem para vê-la em tamanho real. Os nós, as regras e o tráfego são dados de demonstração em endereços de loopback. Esta versão da interface ainda não foi capturada em um desktop Windows ou macOS.

#### Visão geral

taxas ao vivo, gráfico de taxas, totais por app e por nó, topologia de roteamento

<img src="docs/screenshots/overview-light.png" alt="Visão geral (claro)" width="100%" />

<img src="docs/screenshots/overview-dark.png" alt="Visão geral (escuro)" width="100%" />

#### Conexões

cada conexão por programa, protocolo e estado

<img src="docs/screenshots/connections-light.png" alt="Conexões (claro)" width="100%" />

<img src="docs/screenshots/connections-dark.png" alt="Conexões (escuro)" width="100%" />

#### Regras de roteamento

arrastar para reordenar, contagem de correspondências, regra padrão que não pode ser excluída

<img src="docs/screenshots/rules-light.png" alt="Regras de roteamento (claro)" width="100%" />

<img src="docs/screenshots/rules-dark.png" alt="Regras de roteamento (escuro)" width="100%" />

#### Proxies

nós, grupos, cadeias e latência

<img src="docs/screenshots/proxies-light.png" alt="Proxies (claro)" width="100%" />

<img src="docs/screenshots/proxies-dark.png" alt="Proxies (escuro)" width="100%" />

#### Configurações

categorias e busca à esquerda

<img src="docs/screenshots/settings-light.png" alt="Configurações (claro)" width="100%" />

<img src="docs/screenshots/settings-dark.png" alt="Configurações (escuro)" width="100%" />

<details>
<summary><b>Mostrar as outras páginas: portas de proxy, motores, proteção avançada, utilitários</b></summary>

#### Portas de proxy

escutas independentes e proxy do sistema

<img src="docs/screenshots/ports-light.png" alt="Portas de proxy (claro)" width="100%" />

<img src="docs/screenshots/ports-dark.png" alt="Portas de proxy (escuro)" width="100%" />

#### Motores

verificação e instalação de dependências, modos disponíveis

<img src="docs/screenshots/engines-light.png" alt="Motores (claro)" width="100%" />

<img src="docs/screenshots/engines-dark.png" alt="Motores (escuro)" width="100%" />

#### Proteção avançada

detecção de loops, limites de UDP e de conexões

<img src="docs/screenshots/protection-light.png" alt="Proteção avançada (claro)" width="100%" />

<img src="docs/screenshots/protection-dark.png" alt="Proteção avançada (escuro)" width="100%" />

#### Utilitários

um utilitário por aba

<img src="docs/screenshots/tools-light.png" alt="Utilitários (claro)" width="100%" />

<img src="docs/screenshots/tools-dark.png" alt="Utilitários (escuro)" width="100%" />

</details>

### Prévias do macOS e do Linux

Os botões de janela e o menu da bandeja de cada plataforma, capturados em 2026-12-24.

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/macos-overview.png" alt="Visão geral no macOS (claro)" /><br />
      <sub><b>Visão geral clara no macOS</b>: botões de semáforo nativos, janela real em uma máquina macOS do GitHub</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/macos-tray.png" alt="Menu da bandeja no macOS" /><br />
      <sub><b>Menu da bandeja no macOS</b>: ícone adaptável na barra de menus · Abrir / Ocultar / Sair</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/linux-wayland-gnome.png" alt="Linux Wayland GNOME (Mutter)" /><br />
      <sub><b>Linux Wayland · GNOME</b>: janela aninhada no Mutter 46.2 com barra de título desenhada pelo app</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/linux-kde-tray.png" alt="Bandeja StatusNotifier no Linux KDE" /><br />
      <sub><b>Linux KDE</b>: desktop Plasma 5.27, com o ícone da bandeja e o menu no canto inferior direito</sub>
    </td>
  </tr>
</table>

> A verificação em hardware real das mudanças da versão 0.01 no macOS e da Network Extension ainda está pendente.

Mais janelas do Linux X11: [seleção de portas](docs/screenshots/platforms/linux-ports-select.png), [modo escuro compacto](docs/screenshots/platforms/linux-ports-compact-dark.png) e [verificação de requisitos](docs/screenshots/platforms/linux-requirements.png). Execute `bash scripts/check-unix-desktop.sh` em qualquer uma das duas plataformas para testar uma compilação local do desktop sem empacotar.

---

## Recursos

- **Desktop nativo em três plataformas**
  - **Windows 11/10**: fundo Fluent (`Auto` / `Mica` / `Mica Alt` / `Acrylic` / sólido), sincronização com a cor de destaque do sistema, elevação UAC com nova verificação, serviço em segundo plano (`ProxyFilterService`).
  - **macOS**: barra de título arrastável com botões de semáforo nativos, ativação automática, ícone de bandeja claro/escuro, atribuição de processos em loopback.
  - **Linux**: bandeja StatusNotifier, reativação da instância única por socket, diretórios de dados XDG, escala HiDPI no X11.
  - **As três**: o ícone da bandeja segue o tema claro ou escuro do sistema, e abrir o app de novo com a mesma pasta de dados traz à frente a janela em execução.
- **Tema de três estados e animações fluidas**: `Auto` (segue o sistema) / `Light` / `Dark`, troca com onda circular, indicador de navegação deslizante e transições de páginas, seções de configurações e abas (podem ser desativadas).
- **14 idiomas + pacotes JSON externos**: chinês simplificado / chinês tradicional / inglês / espanhol / alemão / japonês / coreano / francês / russo / turco / português (Brasil) / hebraico / ucraniano / árabe. Por padrão, o app segue o idioma do sistema. As traduções que não são em chinês, inglês ou japonês foram geradas por máquina e ainda não foram revisadas por falantes nativos. Em hebraico e árabe o texto vai da direita para a esquerda, mas o layout não é espelhado. Os pacotes JSON externos são carregados a quente, com o inglês como alternativa; falhas na inicialização mostram uma janela de diagnóstico bilíngue com o campo exato que falhou.
- **Tabelas densas e motor de regras**: listas virtuais, ícones nativos de `.exe`, prioridade ao arrastar a linha inteira, instantâneos únicos dos processos, gerenciador de perfis com importação e exportação de **TOML / JSON / Clash YAML / Proxifier PPX**.
- **Layout ajustável**: arraste as colunas das tabelas (clique duplo para ajustar ao conteúdo) e as bordas das caixas de diálogo para redimensionar; os tamanhos são lembrados.
- **Caminho UDP separado**: uma mesma regra pode enviar UDP com uma ação diferente da do TCP, com seu próprio nó e adaptador de rede de saída. Os adaptadores são escolhidos em uma grade de cartões, com detalhes ao passar o mouse.
- **Janelas pequenas compactas**: abaixo de 900 px de largura a barra lateral vira uma coluna de ícones, abaixo de 760 px os botões de ferramentas mostram só o ícone (passe o cursor para ver o nome); a janela encolhe até 560×440.
- **Importar, exportar e migrar**: a página de nós importa e exporta nós; Configurações → Backup e migração reúne nós, grupos, cadeias, regras, portas proxy, perfis e preferências da interface em um único arquivo. As senhas de proxy ficam em texto puro, guarde-o com cuidado; inicialização automática, modo estrito e proxy do sistema não são migrados.
- **Motores combinados**: um motor principal por vez, com a porta Mixed local (ativada por padrão) e, no Windows, as regras de firewall WFP em execução junto com ele.
- **Limpeza após uma falha**: as rotas temporárias, as entradas do firewall e o proxy do sistema são removidos assim que o app encerra de forma inesperada; após uma reinicialização ou queda de energia, no próximo login ou na próxima abertura do app. Veja os [detalhes](docs/ADVANCED_PROTECTION.md#异常退出后的清理) (em chinês).
- **Modo estrito (Windows, desativado por padrão)**: bloqueia desde a inicialização do sistema as conexões de saída que contornam o roteamento e suspende o bloqueio enquanto o app é executado como administrador. Use o TUN para evitar vazamentos. Desative-o em **Proteção** ou com `proxyfilter --strict-off` em um terminal de administrador. Veja os [detalhes](docs/ADVANCED_PROTECTION.md#严格模式windows) (em chinês).
- **Instalação de dependências ausentes (Linux)**: quando falta o `iproute2`, o `nftables` ou o módulo `tun`, a página **Motores** mostra o comando e faz a instalação após o pedido de autorização do sistema.

---

## Matriz de motores

Todos os modos transparentes funcionam **sem injeção** (sem injeção de DLL, sem Winsock LSP). Os motores principais não funcionam juntos; a porta Mixed e as regras de firewall WFP podem ser somadas a eles:

| Motor | Plataforma | Requisitos | Observações |
| :--- | :--- | :--- | :--- |
| **Adaptador TUN** (`smoltcp`) | Win / Linux / macOS | administrador / root; o Win precisa do `wintun.dll` assinado | Recomendado: TCP/UDP em pilha dupla para todos os apps, desvio integrado para os proxies upstream |
| **Interceptação com WinDivert** | Windows | administrador + `WinDivert.dll` / `WinDivert64.sys` | Bitmap de portas sem travas no estilo do ProxyBridge + relé NAT |
| **Redirecionamento com callout WFP** | Windows | administrador + driver assinado | Redirecionamento no kernel para loopback com atribuição de processos |
| **Redirecionamento por app com nftables** | Linux | root + `nft` + `iproute2` | Tabela própria `inet proxyfilter`, limpa automaticamente ao parar |
| **Hooks de conexão eBPF** | Linux | root + cgroup v2 + kernel 5.14+ | Reescreve os destinos dentro do kernel, sem alterar o firewall |
| **Network Extension** | macOS | pacote de aplicativo assinado | Proxy transparente por app com suporte da Apple, sem root |
| **Redirecionamento pf** | macOS | root | Âncora pf dedicada + `DIOCNATLOOK` |
| **Firewall WFP do Windows** | Windows | administrador (sem driver extra) | Bloqueio por app / CIDR / porta e proteção contra vazamentos, limpeza automática ao sair |
| **Saída por adaptador fixo** | Win / Linux / macOS | administrador / root | Fixação no adaptador de rede sem abrir portas; se o adaptador sumir, passa para conexão direta ou bloqueia |
| **Porta Mixed local + proxy do sistema** | todas | **sem administrador** | `HTTP` / `CONNECT` / `SOCKS5 TCP+UDP` / `SOCKS4(a)` em loopback, senha opcional, proxy do sistema com um clique, restaurado ao parar |

---

## Download e empacotamento

Qual arquivo baixar para o seu sistema, como instalá-lo e como abrir pela primeira vez o app não assinado no macOS: veja [Baixar e instalar](docs/INSTALL.md#english).

Abra **Configurações → Sobre** para buscar versões estáveis no [GitHub Releases](https://github.com/cniu6/proxyfilter-gui/releases). Se o GitHub estiver inacessível, informe um proxy de encaminhamento HTTP(S) para esta sessão e tente de novo. Revise a versão, confirme o download e acompanhe o progresso. Após a verificação SHA-256, confirme novamente para abrir o instalador ou substituir uma cópia portátil, mantendo um backup. Esta última opção passa a valer na próxima abertura.

| Plataforma | Compilação | Resultado |
| --- | --- | --- |
| Windows x64 | `powershell -File installer/build.ps1` | EXE portátil, ZIP com guia e licenças, e instalador NSIS 3. Use `-PortableOnly` para pular o NSIS. O Wintun e o WinDivert vêm incorporados por padrão e são extraídos sob demanda |
| Linux e macOS | [Empacotamento nativo](docs/UNIX_PACKAGING.md) | Arquivos portáteis x64 e arm64, binários avulsos para atualização, `.deb`, `.rpm` e `.AppImage` para Linux, `.pkg` e `.dmg` para macOS |
| GitHub Actions | [Workflow de compilação](.github/workflows/ci.yml) | Um `build` manual ou o envio de uma tag `v*` empacota os seis alvos (24 arquivos) com `SHA256SUMS.txt`. Uma tag também os envia para um rascunho de Release que um mantenedor publica. Não assinado |

Use Tab ou Shift+Tab para navegar e Enter ou Espaço para ativar os controles. Os rótulos para leitores de tela cobrem a navegação, as opções segmentadas e o progresso das atualizações. Veja a [cobertura](docs/R12_WINDOW_ACCEPTANCE.md).

Agentes podem usar `proxyfilter --help` e o [guia da CLI](agent-readme.md) incluído sem um servidor MCP. Use `--data-dir <PATH>` para isolar os dados. `--headless` inicia imediatamente o motor selecionado, inclusive o TUN em uma pasta vazia. O guia inclui um exemplo de loopback com duração limitada.


---

## Compilar a partir do código-fonte

```powershell
cargo fmt --all -- --check
cargo clippy --offline --locked --workspace --no-default-features -- -D warnings
cargo clippy --offline --locked --workspace --all-targets -- -D warnings
cargo test --offline --locked --workspace --all-targets
cargo build --offline --locked --release -p proxyfilter
```

Documentação: [Índice](docs/INDEX.md) · [Arquitetura](docs/ARCHITECTURE.md) · [Motores e roteamento](docs/ENGINES_AND_ROUTING.md) · [Sistema de design da interface](docs/UI_DESIGN_SYSTEM.md) · [Localização e diagnóstico](docs/LOCALIZATION_AND_DIAGNOSTICS.md) · [Testes](docs/TESTING.md)

## Referências

- [InterceptSuite/ProxyBridge](https://github.com/InterceptSuite/ProxyBridge): ferramenta multiplataforma que envia por proxies o TCP e o UDP dos apps escolhidos. Sua interceptação com WinDivert e seu relé local no Windows, seus hooks de conexão eBPF com relé epoll no Linux, seu bitmap de decisão por porta e seu tratamento de grandes quantidades de conexões são a principal referência dos motores transparentes deste projeto.
- [Ray-lea/Argus](https://github.com/Ray-lea/Argus): outro app de desktop com GPUI; o estilo da interface (tabelas densas, cartões de visão geral, barra lateral e camadas foscas) segue o dele. Veja o [estudo de estilo](docs/STYLE_STUDY_AND_REMAINING_WORK.md) (em chinês).

Mais comparações: [referências de ferramentas de proxy](docs/REFERENCES.md) (em chinês).

## Licença

Publicado sob a licença [MIT](LICENSE).
