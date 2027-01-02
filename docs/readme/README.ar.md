<div align="center">

<img src="../../crates/proxyfilter/resources/icons/logo-128.png" width="88" height="88" alt="ProxyFilterGUI" />

# ProxyFilterGUI

### أنت تقرر من أين تخرج حركة كل برنامج

عميل بروكسي لسطح المكتب يوجّه حسب البرنامج والنطاق وعنوان IP · ‏Windows / Linux / macOS · ‏Rust أصلي · دون حقن في العمليات

[![Platform](https://img.shields.io/badge/Windows%20%7C%20Linux%20%7C%20macOS-0078d4)](#)
[![Rust](https://img.shields.io/badge/Rust-stable-orange?logo=rust)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-GPUI%20Kit%201.1-6f42c1)](https://gpui-kit.com/)
[![License](https://img.shields.io/badge/License-MIT-blue)](../../LICENSE)

**[الميزات](#الميزات) · [البدء السريع](#البدء-السريع) · [لقطات الشاشة](#لقطات-الشاشة) · [المحركات](#المحركات) · [سطر الأوامر](#سطر-الأوامر) · [الوثائق](#الوثائق)**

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
  <a href="README.pt-BR.md"><img src="https://flagcdn.com/w20/br.png" alt="BR" /> Português (Brasil)</a> ·
  <a href="README.he.md"><img src="https://flagcdn.com/w20/il.png" alt="IL" /> עברית</a> ·
  <a href="README.uk.md"><img src="https://flagcdn.com/w20/ua.png" alt="UA" /> Українська</a> ·
  <a href="README.ar.md"><img src="https://flagcdn.com/w20/sa.png" alt="SA" /> <b>العربية</b></a>
</sub></p>

</div>

<div dir="rtl">

<a href="../screenshots/overview-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/overview-dark.png" /><img src="../screenshots/overview-light.png" alt="نظرة عامة على الحركة" width="100%" /></picture></a>

المتصفح عبر هونغ كونغ، والموسيقى عبر طوكيو، وشبكة المكتب مباشرة، ونطاقات الإعلانات محظورة. جدول قواعد واحد دون ضبط البروكسي في كل برنامج.

| ما تريده | القاعدة |
| --- | --- |
| تثبيت المتصفح على عقدة | البرنامج = `chrome.exe` ← بروكسي |
| إبقاء الشبكة المحلية خارج البروكسي | الهدف = `192.168.0.0/16` ← مباشر |
| حظر الإعلانات والمتتبعات | النطاق = `*.ads.example.com` ← حظر |
| إخراج برنامج التنزيل من بطاقة الشبكة الثانية | البرنامج = `downloader.exe` ← واجهة |

## الميزات

| | |
| :--- | :--- |
| **قواعد التوجيه** | حسب البرنامج والنطاق وIP/CIDR والمنفذ والبروتوكول، مع الترتيب بالسحب. المخرج: مباشر أو عقدة أو مجموعة أو سلسلة أو واجهة أو حظر، مع خيار منفصل لـ UDP. عدّاد إصابات ومجرّب قواعد. |
| **العقد** | SOCKS5 وSOCKS4a وHTTP وHTTPS وShadowsocks, [L2TP / L2TP+IPsec / PPTP VPN](../VPN_NODES.md). مجموعات وسلاسل وقياس التأخير وDNS لكل عقدة. |
| **منافذ البروكسي** | حتى 32 مدخل HTTP/SOCKS مستقلاً، لكل منها عقدة وواجهة وكلمة مرور وقائمة عملاء. بنقرة يصبح بروكسي النظام. |
| **عدة بطاقات شبكة** | استماع على عدة واجهات، وفي الخروج دمج أو احتياط حسب الأولوية. |
| **الرؤية** | سرعة لحظية ومجاميع لكل تطبيق وعقدة وسجل اتصالات ومخطط التوجيه. |
| **التشغيل مع الإقلاع** | خدمة تعمل قبل تسجيل الدخول وتشغيل نصوصك البرمجية عند البدء. |
| **التنظيف** | بعد الانهيار تُزال المسارات وقواعد الجدار الناري وبروكسي النظام التي أضافها. في Windows وضع صارم معطّل افتراضياً. |
| **النقل** | استيراد وتصدير القواعد بصيغ TOML وJSON وClash YAML وProxifier PPX، وكل الإعدادات في ملف واحد. |
| **الأدوات** | المنافذ المستخدمة وإعادة الاتصال بـ Wi-Fi ومعلومات IP واستعلام DNS وفحص المنفذ ونصوص البدء. |
| **الواجهة** | سمة فاتحة وداكنة حسب النظام وأيقونة في علبة النظام و14 لغة. |

## البدء السريع

### 1. البناء

**الإصدار 0.04** متاح: [صفحة الإصدار `v0.04`](https://github.com/cniu6/proxyfilter-gui/releases/tag/v0.04). المثبّتات غير موقّعة. يشرح [التنزيل والتثبيت](../INSTALL.md) طريقة فتحها.

<!-- dl:direct:ar -->

| النظام | يختار معظم المستخدمين | صيغ أخرى (محمولة وغيرها) |
| --- | --- | --- |
| Windows 10 / 11 (x64 وARM64)؛ يحصل Win7–8.1 على نسخة الويب | [windows-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) | [x64 .zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.zip) · [x64 .exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.exe) · [ARM64 .zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.zip) · [ARM64 .exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.exe) |
| Windows 7 بنظام 64 بت (المثبّت يتضمن متصفحًا) | [windows7-x64-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) | [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.zip) · [.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.exe) |
| Windows 7 بنظام 32 بت (المثبّت يتضمن متصفحًا) | [windows7-x86-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) | [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.zip) · [.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.exe) |
| macOS Apple Silicon | [macos-arm64.dmg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) | [.pkg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.pkg) · [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable.zip) · [ملف تنفيذي منفرد](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable) |
| macOS Intel | [macos-x64.dmg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) | [.pkg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.pkg) · [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable.zip) · [ملف تنفيذي منفرد](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable) |
| Linux x64 | [linux-x64.deb](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) | [.rpm](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.rpm) · [.AppImage](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.AppImage) · [.tar.gz](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable.tar.gz) · [ملف تنفيذي منفرد](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable) |
| Linux arm64 | [linux-arm64.deb](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) | [.rpm](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.rpm) · [.AppImage](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.AppImage) · [.tar.gz](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable.tar.gz) · [ملف تنفيذي منفرد](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable) |

ملف التحقق: [SHA256SUMS.txt](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/SHA256SUMS.txt). جميع الملفات موجودة أيضًا في [صفحة الإصدار v0.04](https://github.com/cniu6/proxyfilter-gui/releases/tag/v0.04). تحتاج النسخ المحمولة لنظام Windows 7 إلى Chrome أو Edge.

<!-- dl:end -->

<details>
<summary><b>التنزيل عبر مرايا GitHub للبر الرئيسي الصيني</b></summary>

<!-- dl:mirror:ar -->

إذا كان GitHub بطيئًا أو لا يفتح فنزّل من هذا الجدول. تمر الروابط عبر `gh-proxy.com`؛ وإذا تعذر تنزيل المثبّت الرئيسي فجرّب البديل 2 (`gh-proxy.org`) أو 3 (`ghproxy.net`) أو 4 (`ghfast.top`). وللصيغ الأخرى استبدل بالنطاق في أول الرابط أحد هذه النطاقات. هذه وسائط تابعة لجهات خارجية، فتحقق دائمًا من الملف باستخدام [SHA256SUMS.txt](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/SHA256SUMS.txt) من GitHub.

| النظام | يختار معظم المستخدمين | صيغ أخرى (محمولة وغيرها) |
| --- | --- | --- |
| Windows 10 / 11 (x64 وARM64)؛ يحصل Win7–8.1 على نسخة الويب | [windows-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe)<br>بديل [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) | [x64 .zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.zip) · [x64 .exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.exe) · [ARM64 .zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.zip) · [ARM64 .exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.exe) |
| Windows 7 بنظام 64 بت (المثبّت يتضمن متصفحًا) | [windows7-x64-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe)<br>بديل [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) | [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.zip) · [.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.exe) |
| Windows 7 بنظام 32 بت (المثبّت يتضمن متصفحًا) | [windows7-x86-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe)<br>بديل [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) | [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.zip) · [.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.exe) |
| macOS Apple Silicon | [macos-arm64.dmg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg)<br>بديل [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) | [.pkg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.pkg) · [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable.zip) · [ملف تنفيذي منفرد](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable) |
| macOS Intel | [macos-x64.dmg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg)<br>بديل [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) | [.pkg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.pkg) · [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable.zip) · [ملف تنفيذي منفرد](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable) |
| Linux x64 | [linux-x64.deb](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb)<br>بديل [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) | [.rpm](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.rpm) · [.AppImage](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.AppImage) · [.tar.gz](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable.tar.gz) · [ملف تنفيذي منفرد](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable) |
| Linux arm64 | [linux-arm64.deb](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb)<br>بديل [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) | [.rpm](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.rpm) · [.AppImage](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.AppImage) · [.tar.gz](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable.tar.gz) · [ملف تنفيذي منفرد](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable) |

<!-- dl:end -->

</details>

ويمكنك أيضًا البناء من المصدر:

ثبّت أحدث إصدار stable من Rust ‏(`rustup update stable`). يحتاج Windows أدوات MSVC ويحتاج macOS برنامج Xcode.

<div dir="ltr">

```bash
git clone https://github.com/cniu6/proxyfilter-gui.git
cd proxyfilter-gui
cargo build --locked --release -p proxyfilter
./target/release/proxyfilter        # Windows: .\target\release\proxyfilter.exe
```

</div>

لاستخدام TUN أو WinDivert على Windows استعمل نص التحزيم الذي ينزّل المشغّلات ويتحقق منها (`cargo build` العادي لا يتضمنها):

<div dir="ltr">

```powershell
powershell -File installer/build.ps1 -Arch x64 -PortableOnly
```

</div>

<details>
<summary>مكتبات التطوير على Linux ‏(Debian / Ubuntu)</summary>

<div dir="ltr">

```bash
sudo apt-get install -y build-essential pkg-config libfontconfig1-dev libfreetype6-dev \
  libsqlite3-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev \
  libxcb1-dev libxcb-render0-dev libxcb-shm0-dev libvulkan-dev libasound2-dev
```

</div>

</details>

### 2. ثلاث خطوات

1. أضف عقدتك في صفحة **العقد**.
2. أضف القواعد في صفحة **قواعد التوجيه**. ما لا يطابق يتبع القاعدة الافتراضية الأخيرة، وهي مباشرة في البداية.
3. اختر وضعاً في صفحة **المحركات** وشغّله.

- **كل البرامج:** استخدم TUN. يتطلب صلاحية المدير أو root، ولا تحتاج البرامج إلى إعداد.
- **دون رفع الصلاحيات:** استخدم منفذ البروكسي المحلي ووجّه البرامج إلى `127.0.0.1:8765` ‏(HTTP أو SOCKS5).

عند أول تشغيل يكون المحرك متوقفاً: لا يُفتح منفذ ولا يتغير بروكسي النظام أو المسارات أو DNS.

## لقطات الشاشة

نوافذ Linux حقيقية (واجهة بالصينية المبسطة) ببيانات تجريبية، بتاريخ 2026-12-25. تتبع الصور سمة GitHub، وانقر لعرض الأصل بقياس 2720×1720.

<table>
  <tr>
    <td width="50%" align="center"><a href="../screenshots/rules-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/rules-dark.png" /><img src="../screenshots/rules-light.png" alt="قواعد التوجيه" width="100%" /></picture></a><br /><b>قواعد التوجيه</b></td>
    <td width="50%" align="center"><a href="../screenshots/connections-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/connections-dark.png" /><img src="../screenshots/connections-light.png" alt="الاتصالات" width="100%" /></picture></a><br /><b>الاتصالات</b></td>
  </tr>
  <tr>
    <td width="50%" align="center"><a href="../screenshots/proxies-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/proxies-dark.png" /><img src="../screenshots/proxies-light.png" alt="العقد" width="100%" /></picture></a><br /><b>العقد</b></td>
    <td width="50%" align="center"><a href="../screenshots/ports-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/ports-dark.png" /><img src="../screenshots/ports-light.png" alt="منافذ البروكسي" width="100%" /></picture></a><br /><b>منافذ البروكسي</b></td>
  </tr>
</table>

<details>
<summary><b>صفحات أخرى</b></summary>

#### المحركات

<a href="../screenshots/engines-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/engines-dark.png" /><img src="../screenshots/engines-light.png" alt="المحركات" width="100%" /></picture></a>

#### الحماية

<a href="../screenshots/protection-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/protection-dark.png" /><img src="../screenshots/protection-light.png" alt="الحماية" width="100%" /></picture></a>

#### الإعدادات

<a href="../screenshots/settings-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/settings-dark.png" /><img src="../screenshots/settings-light.png" alt="الإعدادات" width="100%" /></picture></a>

</details>

<details>
<summary><b>النافذة وعلبة النظام على macOS وLinux</b></summary>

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

صور macOS من جهاز macOS لدى GitHub بتاريخ 2026-12-24. نوافذ Linux أخرى: [منافذ البروكسي](../screenshots/platforms/linux-ports-select.png) · [منافذ البروكسي (compact)](../screenshots/platforms/linux-ports-compact-dark.png) · [المحركات](../screenshots/platforms/linux-requirements.png)

</details>

## المحركات

تختار محركاً رئيسياً واحداً، ويمكن تشغيل منفذ البروكسي المحلي وقواعد جدار Windows الناري معه. لا يحمّل أي وضع مكتبة DLL في برامج أخرى ولا يستخدم Winsock LSP.

| الوضع | النظام | المتطلبات |
| :--- | :--- | :--- |
| **منفذ البروكسي المحلي** | Windows · Linux · macOS | دون رفع الصلاحيات |
| **بطاقة TUN الافتراضية** (موصى به) | Windows · Linux · macOS | مدير/root. يحتاج Windows إلى `wintun.dll` |
| اعتراض WinDivert | Windows | مدير ومشغّل WinDivert |
| إعادة توجيه nftables | Linux | root و`nft` و`iproute2` |
| إعادة توجيه eBPF | Linux | root وcgroup v2 ونواة 5.14+ |
| إعادة توجيه pf | macOS | root، لـ TCP فقط |
| Network Extension | macOS | عليك توقيع امتداد النظام وتحزيمه |
| قواعد الجدار الناري | Windows | مدير. يحظر أو يسمح ولا يمرّر |
| برنامج تشغيل ترشيح NDIS | Windows | مسؤول؛ برنامج التشغيل WinpkFilter مرفق (للاستخدام غير التجاري فقط) |
| بوابة الشبكة المحلية | Linux | root و`nft` و`iproute2`. للأجهزة الأخرى التي تتخذ هذا الجهاز بوابةً فقط، ولا تعمل حتى تختارها |

حدود كل وضع: [المحركات والتوجيه](../ENGINES_AND_ROUTING.md).

## سطر الأوامر

الأوامر الفرعية المدمجة تطبع JSON وتخفي كلمات المرور، ويمكن للنصوص البرمجية ووكلاء الذكاء الاصطناعي استدعاؤها مباشرة.

<div dir="ltr">

```bash
# عرض الحالة
proxyfilter status
# إضافة عقدة
proxyfilter proxies add --name hk --protocol socks5 --host 127.0.0.1 --port 1080
# توجيه برنامج عبرها
proxyfilter rules add --action proxy:<ID> --process chrome.exe
# اختبار القاعدة التي يصيبها نطاق
proxyfilter rules test --domain api.github.com
# التشغيل دون نافذة
proxyfilter --headless
```

</div>

المرجع الكامل: [دليل الوكلاء](../../agent-readme.md).

## البيانات والأمان

- تُحفظ الإعدادات في `%LOCALAPPDATA%\ProxyFilterGUI` ‏(Windows) أو `~/.local/share/proxyfiltergui` ‏(Linux) أو `~/Library/Application Support/ProxyFilterGUI` ‏(macOS). يمكن تغييرها بـ `--data-dir`.
- تحتوي الإعدادات على كلمات مرور العقد، ويمكن تفعيل التشفير من الإعدادات. ملفات النقل المصدّرة نص مكشوف.
- الحزم غير موقّعة. تُقرأ معلومات الإصدار والمجموع الاختباري من GitHub وحده، مباشرةً أو عبر البروكسي الذي تكتبه. إذا تعذّر تنزيل الحزمة مباشرة استُخدمت مرايا مدمجة تابعة لطرف ثالث، ويبقى الملف خاضعاً للتحقق بالمجموع الوارد من GitHub. لتجنّب المرايا اكتب `direct` أو بروكسي خاصاً بك في خانة البروكسي بصفحة التحديث.

## الحالة

الإصدار 0.04 قيد التطوير. لم يُتحقق على أجهزة حقيقية من اعتراض WinDivert وامتداد نظام macOS ودعم تعدد البطاقات. الترجمات غير الصينية والإنجليزية واليابانية آلية ولم تُراجع.

## الوثائق

[الفهرس](../INDEX.md) · [التنزيل والتثبيت](../INSTALL.md) · [المحركات والتوجيه](../ENGINES_AND_ROUTING.md) · [صفحة القواعد](../RULES_PAGE.md) · [منافذ البروكسي](../PROXY_PORTS.md) · [الأدوات](../QUICK_TOOLS.md) · [البنية](../ARCHITECTURE.md) · [البناء والاختبار](../TESTING.md)

وثائق المشروع بالصينية في معظمها.

## المساهمة

اقرأ [قواعد التطوير](../../CLAUDE.md) قبل الإيداع ثم شغّل:

<div dir="ltr">

```bash
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace --all-targets
```

</div>

<div dir="ltr">

```text
crates/proxyfilter-core     نموذج الإعدادات ومحرك القواعد والصيغ والإحصاءات
crates/proxyfilter-engine   الاستماع والتمرير ومحركات كل نظام
crates/proxyfilter          الواجهة وسطر الأوامر والخدمة
```

</div>

## المراجع والترخيص

استُلهمت المحركات الشفافة من [ProxyBridge](https://github.com/InterceptSuite/ProxyBridge) والمظهر من [Argus](https://github.com/Ray-lea/Argus).

ترخيص [MIT](../../LICENSE).

</div>
