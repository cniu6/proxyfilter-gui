<div align="center">

<img src="crates/proxyfilter/resources/icons/logo-128.png" width="80" height="80" alt="ProxyFilterGUI Logo" />

# ProxyFilterGUI

**Yerel Rust ile yazılmış, hafif, modern, platformlar arası masaüstü proxy yönlendiricisi ve uygulama başına saydam trafik ayırıcı**

*GPUI Kit ve Tokio ile geliştirildi.*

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
  <a href="README.tr.md"><img src="https://flagcdn.com/w20/tr.png" alt="TR" /> <b>Türkçe</b></a> ·
  <a href="README.pt-BR.md"><img src="https://flagcdn.com/w20/br.png" alt="BR" /> Português (Brasil)</a> ·
  <a href="README.he.md"><img src="https://flagcdn.com/w20/il.png" alt="IL" /> עברית</a> ·
  <a href="README.uk.md"><img src="https://flagcdn.com/w20/ua.png" alt="UA" /> Українська</a> ·
  <a href="README.ar.md"><img src="https://flagcdn.com/w20/sa.png" alt="SA" /> العربية</a>
</p>

[![Rust](https://img.shields.io/badge/Rust-stable-orange?logo=rust)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-GPUI%20Kit%201.1-6f42c1)](https://gpui-kit.com/)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20Linux%20%7C%20macOS-0078d4)](https://github.com/cniu6/proxyfilter-gui)
[![License](https://img.shields.io/badge/License-MIT-blue)](LICENSE)

[Ekran görüntüleri](#ekran-görüntüleri) · [Özellikler](#özellikler) · [Motor matrisi](#motor-matrisi) · [Dosya indirme ve paketleme](#dosya-indirme-ve-paketleme) · [Kaynak koddan derleme](#kaynak-koddan-derleme)

</div>

---

*Bu sayfa makine çevirisidir; esas alınması gereken metin [İngilizce sürümdür](README.en.md).*

## Giriş

**ProxyFilterGUI 0.01**, yerel bir masaüstü penceresi ile eşzamansız bir yönlendirme motorunu birleştirir. Elinizdeki kopyayı denetlemek için `proxyfilter --version` komutunu çalıştırın. Kaynak kodun sürümü, yayımlanmış bir sürüm olduğu anlamına gelmez.

- Yeni bir profil TUN'u seçer ve durdurulmuş hâlde kalır; bu nedenle masaüstündeki ilk açılış hiçbir port açmaz. Yeni bir penceresiz (headless) profil ise TUN'u başlatır. Yerel testler için [geri döngü örneğini](agent-readme.md) kullanın.
- Bir motoru başlatmak yerel Mixed portunu da açar: `127.0.0.1:8765`. 8765 doluysa o çalıştırmada 8761–8770 aralığından boş bir port kullanılır ve uygulama bunu gösterir. Değiştirilmemiş eski varsayılan `127.0.0.1:17890` 8765'e taşınır; eski portu kullanan istemcileri güncelleyin.
- Eşleşmeyen istekler varsayılan kuralı kullanır. Eşleşmeyen trafiğin doğrudan bağlanmasını önlemek için **Engelle** seçeneğini seçin.
- Canlı trafik kayıtları 10 MiB'lık bir bellek arabelleğinde kalır. Yerel tanılama dosyası yalnızca zaman damgası, sürüm, derleme türü ve olay kodunu saklar.

---

## Ekran görüntüleri

### Güncel arayüz

Basitleştirilmiş Çince arayüzlü gerçek Linux pencereleri; her sayfa için bir açık ve bir koyu görüntü, tümü 2720×1720 özgün boyutta (2x ölçek). Tam boyut için bir görüntüye tıklayın. Düğümler, kurallar ve trafik, geri döngü adreslerindeki tanıtım verileridir. Arayüzün bu sürümünün görüntüleri henüz bir Windows veya macOS masaüstünde alınmadı.

#### Genel bakış

canlı hızlar, hız grafiği, uygulama ve düğüm başına toplamlar, yönlendirme topolojisi

<img src="docs/screenshots/overview-light.png" alt="Genel bakış (açık)" width="100%" />

<img src="docs/screenshots/overview-dark.png" alt="Genel bakış (koyu)" width="100%" />

#### Bağlantılar

programa, protokole ve duruma göre her bağlantı

<img src="docs/screenshots/connections-light.png" alt="Bağlantılar (açık)" width="100%" />

<img src="docs/screenshots/connections-dark.png" alt="Bağlantılar (koyu)" width="100%" />

#### Yönlendirme kuralları

sürükleyerek sıralama, eşleşme sayıları, silinemeyen varsayılan kural

<img src="docs/screenshots/rules-light.png" alt="Yönlendirme kuralları (açık)" width="100%" />

<img src="docs/screenshots/rules-dark.png" alt="Yönlendirme kuralları (koyu)" width="100%" />

#### Proxy'ler

düğümler, gruplar, zincirler ve gecikme

<img src="docs/screenshots/proxies-light.png" alt="Proxy'ler (açık)" width="100%" />

<img src="docs/screenshots/proxies-dark.png" alt="Proxy'ler (koyu)" width="100%" />

#### Ayarlar

solda kategoriler ve arama

<img src="docs/screenshots/settings-light.png" alt="Ayarlar (açık)" width="100%" />

<img src="docs/screenshots/settings-dark.png" alt="Ayarlar (koyu)" width="100%" />

<details>
<summary><b>Diğer sayfaları göster: proxy portları, proxy motorları, gelişmiş koruma, araçlar</b></summary>

#### Proxy portları

bağımsız dinleyiciler ve sistem proxy'si

<img src="docs/screenshots/ports-light.png" alt="Proxy portları (açık)" width="100%" />

<img src="docs/screenshots/ports-dark.png" alt="Proxy portları (koyu)" width="100%" />

#### Proxy motorları

bağımlılık denetimi ve kurulumu, kullanılabilir modlar

<img src="docs/screenshots/engines-light.png" alt="Proxy motorları (açık)" width="100%" />

<img src="docs/screenshots/engines-dark.png" alt="Proxy motorları (koyu)" width="100%" />

#### Gelişmiş koruma

döngü algılama, UDP ve bağlantı sınırları

<img src="docs/screenshots/protection-light.png" alt="Gelişmiş koruma (açık)" width="100%" />

<img src="docs/screenshots/protection-dark.png" alt="Gelişmiş koruma (koyu)" width="100%" />

#### Araçlar

her sekmede bir araç

<img src="docs/screenshots/tools-light.png" alt="Araçlar (açık)" width="100%" />

<img src="docs/screenshots/tools-dark.png" alt="Araçlar (koyu)" width="100%" />

</details>

### macOS ve Linux önizlemeleri

Her platformun pencere düğmeleri ve tepsi menüsü; görüntüler 2026-12-24 tarihinde alındı.

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/macos-overview.png" alt="macOS'te Genel bakış (açık)" /><br />
      <sub><b>macOS'te açık temalı Genel bakış</b>: yerel trafik ışığı düğmeleri, GitHub'ın bir macOS makinesinde gerçek pencere</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/macos-tray.png" alt="macOS tepsi menüsü" /><br />
      <sub><b>macOS tepsi menüsü</b>: uyarlanabilir menü çubuğu simgesi · Aç / Gizle / Çık</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/linux-wayland-gnome.png" alt="Linux Wayland GNOME (Mutter)" /><br />
      <sub><b>Linux Wayland · GNOME</b>: başlık çubuğunu uygulamanın çizdiği, iç içe Mutter 46.2 penceresi</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/linux-kde-tray.png" alt="Linux KDE StatusNotifier tepsisi" /><br />
      <sub><b>Linux KDE</b>: Plasma 5.27 masaüstü, tepsi simgesi ve menüsü sağ altta</sub>
    </td>
  </tr>
</table>

> 0.01 sürümündeki macOS değişikliklerinin ve Network Extension'ın gerçek donanımda doğrulanması hâlâ bekliyor.

Diğer Linux X11 pencereleri: [port seçimi](docs/screenshots/platforms/linux-ports-select.png), [kompakt koyu mod](docs/screenshots/platforms/linux-ports-compact-dark.png) ve [gereksinim denetimi](docs/screenshots/platforms/linux-requirements.png). Yerel bir masaüstü derlemesini paketlemeden test etmek için iki platformdan birinde `bash scripts/check-unix-desktop.sh` komutunu çalıştırın.

---

## Özellikler

- **Üç platformda yerel masaüstü**
  - **Windows 11/10**: Fluent arka plan (`Auto` / `Mica` / `Mica Alt` / `Acrylic` / düz), sistem vurgu rengiyle eşitleme, yeniden doğrulamalı UAC yükseltmesi, arka plan hizmeti (`ProxyFilterService`).
  - **macOS**: yerel trafik ışığı düğmeli, sürüklenebilir başlık çubuğu, otomatik öne gelme, açık/koyu tepsi simgesi, geri döngü bağlantılarını süreçlerle ilişkilendirme.
  - **Linux**: StatusNotifier tepsisi, tek örneği soket üzerinden uyandırma, XDG veri dizinleri, X11 HiDPI ölçekleme.
  - **Üçünde de**: tepsi simgesi sistemin açık veya koyu temasını izler; uygulama aynı veri klasörüyle yeniden başlatılırsa çalışan pencere öne gelir.
- **Üç durumlu tema ve akıcı hareketler**: `Auto` (sistemi izler) / `Light` / `Dark`, dairesel dalga geçişi, kayan gezinti göstergesi ve sayfa, ayar bölümü ve sekme geçişleri (kapatılabilir).
- **14 dil + harici JSON paketleri**: Basitleştirilmiş Çince / Geleneksel Çince / İngilizce / İspanyolca / Almanca / Japonca / Korece / Fransızca / Rusça / Türkçe / Portekizce (Brezilya) / İbranice / Ukraynaca / Arapça. Uygulama varsayılan olarak sistem dilini izler. Çince, İngilizce ve Japonca dışındaki çeviriler makine tarafından üretilmiştir ve henüz ana dili konuşanlarca gözden geçirilmemiştir. İbranice ve Arapçada metin sağdan sola yazılır, ancak yerleşim aynalanmaz. Harici JSON paketleri çalışma sırasında yüklenir, eksik metinlerde İngilizce kullanılır; başlatma hatalarında, hatalı alanı tam olarak gösteren iki dilli bir tanılama penceresi açılır.
- **Yoğun tablolar ve kural motoru**: sanal listeler, yerel `.exe` simgeleri, satırın tamamını sürükleyerek öncelik belirleme, tek seferlik süreç anlık görüntüleri, **TOML / JSON / Clash YAML / Proxifier PPX** içe ve dışa aktarımlı profil yöneticisi.
- **Ayarlanabilir yerleşim**: tablo sütunlarını (sığdırmak için çift tıklayın) ve iletişim kutusu kenarlarını sürükleyerek yeniden boyutlandırın; boyutlar hatırlanır.
- **Ayrı UDP yolu**: tek bir kural UDP'yi TCP'den farklı bir eylemle, kendi düğümü ve çıkış ağ bağdaştırıcısıyla gönderebilir. Bağdaştırıcılar bir kart ızgarasından seçilir, üzerine gelince ayrıntılar görünür.
- **Küçük pencerede derli toplu görünüm**: genişlik 900'ün altına inince kenar çubuğu simge şeridine dönüşür, 760'ın altında araç düğmelerinde yalnızca simge kalır (ad için üzerine gelin); pencere 560×440'a kadar küçülür.
- **İçe/dışa aktarma ve taşıma**: düğümler sayfasından düğümler içe ve dışa aktarılır; Ayarlar → Yedekleme ve taşıma düğümleri, proxy gruplarını, zincirleri, kuralları, proxy portlarını, profilleri ve arayüz tercihlerini tek dosyada toplar. Dosyadaki proxy parolaları düz metindir, güvenli saklayın; otomatik başlatma, katı mod ve sistem proxy'si taşınmaz.
- **Birlikte çalışan motorlar**: aynı anda tek bir ana motor; yanında yerel Mixed portu (varsayılan olarak açık) ve Windows'ta WFP güvenlik duvarı kuralları çalışır.
- **Çökme sonrası temizlik**: geçici rotalar, güvenlik duvarı girdileri ve sistem proxy'si, uygulama beklenmedik şekilde sonlanır sonlanmaz kaldırılır; yeniden başlatma veya elektrik kesintisinden sonra ise bir sonraki oturum açılışında ya da uygulama açılışında. [Ayrıntılara](docs/ADVANCED_PROTECTION.md#异常退出后的清理) bakın (Çince).
- **Katı mod (Windows, varsayılan olarak kapalı)**: yönlendirmeyi atlayan giden bağlantıları bilgisayarın açılışından itibaren engeller ve uygulama yönetici olarak çalışırken engeli kaldırır. Sızıntıları önlemek için TUN kullanın. **Koruma** sayfasından ya da bir yönetici terminalinde `proxyfilter --strict-off` ile kapatın. [Ayrıntılara](docs/ADVANCED_PROTECTION.md#严格模式windows) bakın (Çince).
- **Eksik bağımlılıkları kurma (Linux)**: `iproute2`, `nftables` veya `tun` modülü eksikse **Proxy motorları** sayfası komutu gösterir ve sistemin yetkilendirme isteminden sonra kurulumu yapar.

---

## Motor matrisi

Tüm saydam modlar **enjeksiyonsuzdur** (DLL enjeksiyonu yok, Winsock LSP yok). Ana motorlar birlikte çalışmaz; Mixed portu ve WFP güvenlik duvarı kuralları bunlara eklenebilir:

| Motor | Platform | Gereksinimler | Notlar |
| :--- | :--- | :--- | :--- |
| **TUN bağdaştırıcısı** (`smoltcp`) | Win / Linux / macOS | yönetici / root; Win'de imzalı `wintun.dll` gerekir | Önerilen: tüm uygulamalar için çift yığınlı TCP/UDP, üst proxy'ler için yerleşik atlama |
| **WinDivert yakalama** | Windows | yönetici + `WinDivert.dll` / `WinDivert64.sys` | ProxyBridge tarzı kilitsiz port bit eşlemi + NAT aktarıcısı |
| **WFP callout yönlendirmesi** | Windows | yönetici + imzalı sürücü | Süreç ilişkilendirmesiyle çekirdekte geri döngüye yönlendirme |
| **nftables ile uygulama başına yönlendirme** | Linux | root + `nft` + `iproute2` | Kendine ait `inet proxyfilter` tablosu, durdurulunca otomatik temizlenir |
| **eBPF bağlantı kancaları** | Linux | root + cgroup v2 + çekirdek 5.14+ | Hedefleri çekirdek içinde yeniden yazar, güvenlik duvarını değiştirmez |
| **Network Extension** | macOS | imzalı uygulama paketi | Apple'ın desteklediği, uygulama başına saydam proxy, root gerekmez |
| **pf yönlendirmesi** | macOS | root | Ayrılmış pf çapası (anchor) + `DIOCNATLOOK` |
| **Windows WFP güvenlik duvarı** | Windows | yönetici (ek sürücü gerekmez) | Uygulama / CIDR / port bazında engelleme ve sızıntı koruması, çıkışta otomatik temizlik |
| **Sabit bağdaştırıcıdan çıkış** | Win / Linux / macOS | yönetici / root | Port açmadan ağ bağdaştırıcısına sabitleme; bağdaştırıcı kaybolursa doğrudan bağlantıya geçer veya engeller |
| **Yerel Mixed portu + sistem proxy'si** | tümü | **yönetici gerekmez** | Geri döngüde `HTTP` / `CONNECT` / `SOCKS5 TCP+UDP` / `SOCKS4(a)`, isteğe bağlı parola, tek tıkla sistem proxy'si, durdurulunca geri yüklenir |

---

## Dosya indirme ve paketleme

Sisteminiz için hangi dosyanın indirileceği, nasıl kurulacağı ve imzasız uygulamanın macOS'te ilk kez nasıl açılacağı için [İndirme ve kurulum](docs/INSTALL.md#english) sayfasına bakın.

[GitHub Releases](https://github.com/cniu6/proxyfilter-gui/releases) üzerindeki kararlı sürümleri denetlemek için **Ayarlar → Hakkında** bölümünü açın. GitHub'a ulaşılamıyorsa bu oturum için bir HTTP(S) iletme proxy'si girip yeniden deneyin. Sürümü inceleyin, indirmeyi onaylayın ve ilerlemesini izleyin. SHA-256 doğrulamasından sonra, yükleyiciyi açmak veya taşınabilir bir kopyayı yedeğini alarak değiştirmek için yeniden onay verin. İkincisi bir sonraki açılışta geçerli olur.

| Platform | Derleme | Çıktı |
| --- | --- | --- |
| Windows x64 | `powershell -File installer/build.ps1` | Taşınabilir EXE, kılavuz ve lisansları içeren ZIP ve NSIS 3 yükleyicisi. NSIS'i atlamak için `-PortableOnly` kullanın. Wintun ve WinDivert varsayılan olarak gömülüdür ve gerektiğinde çıkarılır |
| Linux ve macOS | [Yerel paketleme](docs/UNIX_PACKAGING.md) | x64 ve arm64 taşınabilir arşivler, güncelleme için ham ikili dosyalar, Linux için `.deb`, `.rpm` ve `.AppImage`, macOS için `.pkg` ve `.dmg` |
| GitHub Actions | [Derleme iş akışı](.github/workflows/ci.yml) | Elle başlatılan `build` veya gönderilen bir `v*` etiketi, altı hedefin tümünü (24 dosya) `SHA256SUMS.txt` ile paketler. Etiket ayrıca dosyaları, bir proje sorumlusunun yayımladığı taslak Release'e yükler. İmzasızdır |

Gezinmek için Tab veya Shift+Tab, denetimleri etkinleştirmek için Enter veya Boşluk tuşunu kullanın. Ekran okuyucu etiketleri gezintiyi, bölümlü seçenekleri ve güncelleme ilerlemesini kapsar. [Kapsama](docs/R12_WINDOW_ACCEPTANCE.md) bakın.

Aracı yazılımlar (agent), MCP sunucusu olmadan `proxyfilter --help` komutunu ve birlikte gelen [CLI kılavuzunu](agent-readme.md) kullanabilir. Verileri yalıtmak için `--data-dir <PATH>` kullanın. `--headless` seçili motoru hemen başlatır; boş bir klasörde bu TUN'u da kapsar. Kılavuzda sınırlandırılmış bir geri döngü örneği vardır.


---

## Kaynak koddan derleme

```powershell
cargo fmt --all -- --check
cargo clippy --offline --locked --workspace --no-default-features -- -D warnings
cargo clippy --offline --locked --workspace --all-targets -- -D warnings
cargo test --offline --locked --workspace --all-targets
cargo build --offline --locked --release -p proxyfilter
```

Belgeler: [Dizin](docs/INDEX.md) · [Mimari](docs/ARCHITECTURE.md) · [Motorlar ve yönlendirme](docs/ENGINES_AND_ROUTING.md) · [Arayüz tasarım sistemi](docs/UI_DESIGN_SYSTEM.md) · [Yerelleştirme ve tanılama](docs/LOCALIZATION_AND_DIAGNOSTICS.md) · [Testler](docs/TESTING.md)

## Kaynaklar

- [InterceptSuite/ProxyBridge](https://github.com/InterceptSuite/ProxyBridge): seçilen uygulamaların TCP ve UDP trafiğini proxy'ler üzerinden gönderen, platformlar arası bir araç. Windows'taki WinDivert yakalaması ve yerel aktarıcısı, Linux'taki epoll aktarıcılı eBPF bağlantı kancaları, port karar bit eşlemi ve çok sayıda bağlantıyı ele alışı, bu projenin saydam motorlarının başlıca kaynağıdır.
- [Ray-lea/Argus](https://github.com/Ray-lea/Argus): bir başka GPUI masaüstü uygulaması; arayüz stili (yoğun tablolar, genel bakış kartları, kenar çubuğu ve buzlu katmanlar) onu izler. [Stil incelemesine](docs/STYLE_STUDY_AND_REMAINING_WORK.md) bakın (Çince).

Diğer karşılaştırmalar: [proxy araçları kaynakları](docs/REFERENCES.md) (Çince).

## Lisans

[MIT](LICENSE) lisansıyla yayımlanmıştır.
