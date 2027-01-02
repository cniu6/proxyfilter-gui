<div align="center">

<img src="../../crates/proxyfilter/resources/icons/logo-128.png" width="88" height="88" alt="ProxyFilterGUI" />

# ProxyFilterGUI

### Her programın trafiğinin nereden çıkacağına siz karar verin

Program, alan adı ve IP'ye göre yönlendiren masaüstü proxy istemcisi · Windows / Linux / macOS · yerel Rust · süreçlere enjeksiyon yok

[![Platform](https://img.shields.io/badge/Windows%20%7C%20Linux%20%7C%20macOS-0078d4)](#)
[![Rust](https://img.shields.io/badge/Rust-stable-orange?logo=rust)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-GPUI%20Kit%201.1-6f42c1)](https://gpui-kit.com/)
[![License](https://img.shields.io/badge/License-MIT-blue)](../../LICENSE)

**[Özellikler](#özellikler) · [Hızlı başlangıç](#hızlı-başlangıç) · [Ekran görüntüleri](#ekran-görüntüleri) · [Motorlar](#motorlar) · [Komut satırı](#komut-satırı) · [Belgeler](#belgeler)**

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
  <a href="README.tr.md"><img src="https://flagcdn.com/w20/tr.png" alt="TR" /> <b>Türkçe</b></a> ·
  <a href="README.pt-BR.md"><img src="https://flagcdn.com/w20/br.png" alt="BR" /> Português (Brasil)</a> ·
  <a href="README.he.md"><img src="https://flagcdn.com/w20/il.png" alt="IL" /> עברית</a> ·
  <a href="README.uk.md"><img src="https://flagcdn.com/w20/ua.png" alt="UA" /> Українська</a> ·
  <a href="README.ar.md"><img src="https://flagcdn.com/w20/sa.png" alt="SA" /> العربية</a>
</sub></p>

</div>

<a href="../screenshots/overview-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/overview-dark.png" /><img src="../screenshots/overview-light.png" alt="Trafik özeti" width="100%" /></picture></a>

Tarayıcı Hong Kong'dan, müzik Tokyo'dan, ofis ağı doğrudan, reklam alan adları engelli. Her programda proxy ayarı yerine tek bir kural tablosu.

| İstediğiniz | Kural |
| --- | --- |
| Tarayıcıyı bir düğüme sabitlemek | program = `chrome.exe` → proxy |
| Yerel ağı proxy dışında tutmak | hedef = `192.168.0.0/16` → doğrudan |
| Reklam ve izleyicileri engellemek | alan adı = `*.ads.example.com` → engelle |
| İndiriciyi ikinci ağ kartından çıkarmak | program = `downloader.exe` → arayüz |

## Özellikler

| | |
| :--- | :--- |
| **Kurallar** | Program, alan adı, IP/CIDR, port ve protokole göre eşleşir; sürükleyerek sıralanır. Çıkış: doğrudan, düğüm, grup, zincir, arayüz veya engel; UDP ayrı seçilebilir. İsabet sayıları ve kural deneme. |
| **Düğümler** | SOCKS5, SOCKS4a, HTTP, HTTPS, Shadowsocks, [L2TP / L2TP+IPsec / PPTP VPN](../VPN_NODES.md). Gruplar, zincirler, gecikme testi ve düğüme özel DNS. |
| **Proxy portları** | Her biri kendi düğümü, arayüzü, parolası ve izinli istemcileri olan 32'ye kadar HTTP/SOCKS girişi. Tek tıkla sistem proxy'si olur. |
| **Birden çok ağ kartı** | Birkaç arayüzde dinler; çıkışta birleştirir veya öncelik sırasıyla yedekler. |
| **Görünürlük** | Anlık hız, uygulama ve düğüm toplamları, bağlantı kaydı, yönlendirme haritası. |
| **Açılışta çalışma** | Oturum açmadan önce çalışan hizmet ve açılışta kendi betikleriniz. |
| **Temizlik** | Çökmeden sonra eklediği rotaları, güvenlik duvarı girdilerini ve sistem proxy'sini kaldırır. Windows'ta varsayılan olarak kapalı bir katı mod vardır. |
| **Taşıma** | Kuralları TOML, JSON, Clash YAML veya Proxifier PPX olarak içe ve dışa aktarın; tüm ayarlar tek dosyada. |
| **Araçlar** | Port kullanımı, Wi-Fi yeniden bağlanma, IP bilgisi, DNS sorgusu, port denetimi, açılış betikleri. |
| **Arayüz** | Sisteme uyan açık ve koyu tema, sistem tepsisi simgesi, 14 dil. |

## Hızlı başlangıç

### 1. Derleyin

**0.04 sürümü** yayında: [`v0.04` sürüm sayfası](https://github.com/cniu6/proxyfilter-gui/releases/tag/v0.04). Kurulum dosyaları imzasızdır. İlk açılış için [İndirme ve kurulum](../INSTALL.md) sayfasına bakın.

<!-- dl:direct:tr -->

| Sistem | Genellikle bu indirilir | Diğer biçimler (taşınabilir vb.) |
| --- | --- | --- |
| Windows 10 / 11 (x64, ARM64); Win7–8.1 web sürümünü alır | [windows-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) | [x64 .zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.zip) · [x64 .exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.exe) · [ARM64 .zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.zip) · [ARM64 .exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.exe) |
| Windows 7 64 bit (kurulum tarayıcı içerir) | [windows7-x64-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) | [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.zip) · [.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.exe) |
| Windows 7 32 bit (kurulum tarayıcı içerir) | [windows7-x86-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) | [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.zip) · [.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.exe) |
| macOS Apple Silicon | [macos-arm64.dmg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) | [.pkg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.pkg) · [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable.zip) · [tek çalıştırılabilir dosya](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable) |
| macOS Intel | [macos-x64.dmg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) | [.pkg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.pkg) · [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable.zip) · [tek çalıştırılabilir dosya](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable) |
| Linux x64 | [linux-x64.deb](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) | [.rpm](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.rpm) · [.AppImage](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.AppImage) · [.tar.gz](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable.tar.gz) · [tek çalıştırılabilir dosya](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable) |
| Linux arm64 | [linux-arm64.deb](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) | [.rpm](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.rpm) · [.AppImage](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.AppImage) · [.tar.gz](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable.tar.gz) · [tek çalıştırılabilir dosya](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable) |

Sağlama toplamları: [SHA256SUMS.txt](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/SHA256SUMS.txt). Tüm dosyalar [v0.04 sürüm sayfasında](https://github.com/cniu6/proxyfilter-gui/releases/tag/v0.04) da bulunur. Windows 7 taşınabilir sürümleri için Chrome veya Edge gerekir.

<!-- dl:end -->

<details>
<summary><b>Çin anakarası için GitHub ayna indirmeleri</b></summary>

<!-- dl:mirror:tr -->

GitHub yavaşsa veya açılmıyorsa bu tablodan indirin. Bağlantılar `gh-proxy.com` üzerinden gider; ana kurulum dosyası inmezse yedek 2 (`gh-proxy.org`), 3 (`ghproxy.net`) veya 4 (`ghfast.top`) bağlantısını deneyin. Diğer biçimlerde bağlantının başındaki alan adını bunlardan biriyle değiştirin. Bunlar üçüncü taraf vekil sunuculardır; dosyayı her zaman GitHub’daki [SHA256SUMS.txt](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/SHA256SUMS.txt) ile doğrulayın.

| Sistem | Genellikle bu indirilir | Diğer biçimler (taşınabilir vb.) |
| --- | --- | --- |
| Windows 10 / 11 (x64, ARM64); Win7–8.1 web sürümünü alır | [windows-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe)<br>yedek [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) | [x64 .zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.zip) · [x64 .exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.exe) · [ARM64 .zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.zip) · [ARM64 .exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.exe) |
| Windows 7 64 bit (kurulum tarayıcı içerir) | [windows7-x64-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe)<br>yedek [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) | [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.zip) · [.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.exe) |
| Windows 7 32 bit (kurulum tarayıcı içerir) | [windows7-x86-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe)<br>yedek [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) | [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.zip) · [.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.exe) |
| macOS Apple Silicon | [macos-arm64.dmg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg)<br>yedek [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) | [.pkg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.pkg) · [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable.zip) · [tek çalıştırılabilir dosya](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable) |
| macOS Intel | [macos-x64.dmg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg)<br>yedek [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) | [.pkg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.pkg) · [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable.zip) · [tek çalıştırılabilir dosya](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable) |
| Linux x64 | [linux-x64.deb](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb)<br>yedek [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) | [.rpm](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.rpm) · [.AppImage](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.AppImage) · [.tar.gz](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable.tar.gz) · [tek çalıştırılabilir dosya](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable) |
| Linux arm64 | [linux-arm64.deb](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb)<br>yedek [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) | [.rpm](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.rpm) · [.AppImage](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.AppImage) · [.tar.gz](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable.tar.gz) · [tek çalıştırılabilir dosya](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable) |

<!-- dl:end -->

</details>

Kaynaktan da derleyebilirsiniz:

En güncel stable Rust'ı kurun (`rustup update stable`). Windows'ta MSVC derleme araçları, macOS'ta Xcode gerekir.

```bash
git clone https://github.com/cniu6/proxyfilter-gui.git
cd proxyfilter-gui
cargo build --locked --release -p proxyfilter
./target/release/proxyfilter        # Windows: .\target\release\proxyfilter.exe
```

Windows'ta TUN veya WinDivert için sürücüleri indirip doğrulayan paketleme betiğini kullanın (düz `cargo build` sürücü içermez):

```powershell
powershell -File installer/build.ps1 -Arch x64 -PortableOnly
```

<details>
<summary>Linux geliştirme kütüphaneleri (Debian / Ubuntu)</summary>

```bash
sudo apt-get install -y build-essential pkg-config libfontconfig1-dev libfreetype6-dev \
  libsqlite3-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev \
  libxcb1-dev libxcb-render0-dev libxcb-shm0-dev libvulkan-dev libasound2-dev
```

</details>

### 2. Üç adım

1. **Düğümler** sayfasında düğümünüzü ekleyin.
2. **Kurallar** sayfasında kural ekleyin. Eşleşmeyen trafik en sondaki varsayılan kurala uyar; başlangıçta doğrudan.
3. **Motorlar** sayfasında bir mod seçip başlatın.

- **Tüm programlar:** TUN kullanın. Yönetici veya root gerekir; programlarda ayar gerekmez.
- **Yetki yükseltmeden:** yerel proxy portunu kullanın ve programları `127.0.0.1:8765` adresine yönlendirin (HTTP veya SOCKS5).

İlk açılışta motor durur: port açılmaz; sistem proxy'si, rotalar ve DNS değişmez.

## Ekran görüntüleri

Gerçek Linux pencereleri (Basitleştirilmiş Çince arayüz), örnek veriler, 2026-12-25. Görseller GitHub temasına uyar; 2720×1720 özgün hali için tıklayın.

<table>
  <tr>
    <td width="50%" align="center"><a href="../screenshots/rules-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/rules-dark.png" /><img src="../screenshots/rules-light.png" alt="Kurallar" width="100%" /></picture></a><br /><b>Kurallar</b></td>
    <td width="50%" align="center"><a href="../screenshots/connections-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/connections-dark.png" /><img src="../screenshots/connections-light.png" alt="Bağlantılar" width="100%" /></picture></a><br /><b>Bağlantılar</b></td>
  </tr>
  <tr>
    <td width="50%" align="center"><a href="../screenshots/proxies-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/proxies-dark.png" /><img src="../screenshots/proxies-light.png" alt="Düğümler" width="100%" /></picture></a><br /><b>Düğümler</b></td>
    <td width="50%" align="center"><a href="../screenshots/ports-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/ports-dark.png" /><img src="../screenshots/ports-light.png" alt="Proxy portları" width="100%" /></picture></a><br /><b>Proxy portları</b></td>
  </tr>
</table>

<details>
<summary><b>Diğer sayfalar</b></summary>

#### Motorlar

<a href="../screenshots/engines-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/engines-dark.png" /><img src="../screenshots/engines-light.png" alt="Motorlar" width="100%" /></picture></a>

#### Koruma

<a href="../screenshots/protection-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/protection-dark.png" /><img src="../screenshots/protection-light.png" alt="Koruma" width="100%" /></picture></a>

#### Ayarlar

<a href="../screenshots/settings-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/settings-dark.png" /><img src="../screenshots/settings-light.png" alt="Ayarlar" width="100%" /></picture></a>

</details>

<details>
<summary><b>macOS ve Linux'ta pencere ve tepsi</b></summary>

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

macOS görselleri GitHub'ın bir macOS makinesinden, 2026-12-24. Diğer Linux pencereleri: [Proxy portları](../screenshots/platforms/linux-ports-select.png) · [Proxy portları (compact)](../screenshots/platforms/linux-ports-compact-dark.png) · [Motorlar](../screenshots/platforms/linux-requirements.png)

</details>

## Motorlar

Bir ana motor seçilir; yerel proxy portu ve Windows güvenlik duvarı kuralları yanında çalışabilir. Hiçbir mod başka programlara DLL yüklemez veya Winsock LSP kullanmaz.

| Mod | Sistem | Gerekenler |
| :--- | :--- | :--- |
| **Yerel proxy portu** | Windows · Linux · macOS | Yetki yükseltme yok |
| **TUN sanal ağ kartı** (önerilen) | Windows · Linux · macOS | Yönetici/root. Windows'ta `wintun.dll` |
| WinDivert | Windows | Yönetici ve WinDivert sürücüsü |
| nftables yönlendirme | Linux | root, `nft` ve `iproute2` |
| eBPF yönlendirme | Linux | root, cgroup v2, çekirdek 5.14+ |
| pf yönlendirme | macOS | root, yalnız TCP |
| Network Extension | macOS | Sistem uzantısını kendiniz imzalayıp paketlersiniz |
| Güvenlik duvarı kuralları | Windows | Yönetici. Engeller veya izin verir, iletmez |
| NDIS filtre sürücüsü | Windows | Yönetici; WinpkFilter sürücüsü pakete dahil (yalnızca ticari olmayan kullanım) |
| Yerel ağ geçidi | Linux | root, `nft` ve `iproute2`. Yalnızca bu bilgisayarı ağ geçidi olarak kullanan diğer cihazlar; seçilene kadar kapalı |

Modların sınırları: [Motorlar ve yönlendirme](../ENGINES_AND_ROUTING.md).

## Komut satırı

Yerleşik alt komutlar JSON yazar ve parolaları gizler; betikler ve yapay zekâ aracıları doğrudan çağırabilir.

```bash
# Durumu göster
proxyfilter status
# Düğüm ekle
proxyfilter proxies add --name hk --protocol socks5 --host 127.0.0.1 --port 1080
# Bir programı oradan çıkar
proxyfilter rules add --action proxy:<ID> --process chrome.exe
# Bir alan adının hangi kurala uyduğunu dene
proxyfilter rules test --domain api.github.com
# Penceresiz çalıştır
proxyfilter --headless
```

Tam başvuru: [aracı kılavuzu](../../agent-readme.md).

## Veri ve güvenlik

- Ayarlar `%LOCALAPPDATA%\ProxyFilterGUI` (Windows), `~/.local/share/proxyfiltergui` (Linux) veya `~/Library/Application Support/ProxyFilterGUI` (macOS) altındadır. `--data-dir` ile değiştirilir.
- Yapılandırma düğüm parolalarını içerir; Ayarlar'dan şifreleme açılabilir. Dışa aktarılan taşıma dosyaları düz metindir.
- Paketler imzasızdır. Sürüm bilgisi ve sağlama toplamı yalnızca GitHub'dan, doğrudan veya proxy'niz üzerinden okunur. Paket doğrudan indirilemezse yerleşik üçüncü taraf yansılar kullanılır ve dosya yine GitHub'ın sağlama toplamıyla denetlenir. Yansı istemiyorsanız güncelleme sayfasındaki proxy kutusuna `direct` veya kendi proxy'nizi yazın.

## Durum

Sürüm 0.04, geliştiriliyor. WinDivert yakalaması, macOS sistem uzantısı ve çoklu ağ kartı gerçek donanımda doğrulanmadı. Çince, İngilizce ve Japonca dışındaki çeviriler makine üretimidir, gözden geçirilmemiştir.

## Belgeler

[Dizin](../INDEX.md) · [İndirme ve kurulum](../INSTALL.md) · [Motorlar ve yönlendirme](../ENGINES_AND_ROUTING.md) · [Kurallar sayfası](../RULES_PAGE.md) · [Proxy portları](../PROXY_PORTS.md) · [Araçlar](../QUICK_TOOLS.md) · [Mimari](../ARCHITECTURE.md) · [Derleme ve test](../TESTING.md)

Proje belgeleri ağırlıklı olarak Çincedir.

## Katkı

Göndermeden önce [geliştirme kurallarını](../../CLAUDE.md) okuyun, sonra çalıştırın:

```bash
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace --all-targets
```

```text
crates/proxyfilter-core     yapılandırma, kural motoru, biçimler, istatistik
crates/proxyfilter-engine   dinleme, iletme, sisteme özel motorlar
crates/proxyfilter          arayüz, CLI, hizmet
```

## Kaynaklar ve lisans

Saydam motorlar [ProxyBridge](https://github.com/InterceptSuite/ProxyBridge), görünüm [Argus](https://github.com/Ray-lea/Argus) örnek alınarak yapıldı.

[MIT](../../LICENSE) lisansı.
