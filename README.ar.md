<div align="center">

<img src="crates/proxyfilter/resources/icons/logo-128.png" width="80" height="80" alt="ProxyFilterGUI Logo" />

# ProxyFilterGUI

**موجّه وكيل لسطح المكتب خفيف وحديث ومتعدد المنصات، مكتوب بلغة Rust الأصلية، مع تقسيم شفاف لحركة البيانات حسب التطبيق**

*مبني باستخدام GPUI Kit وTokio.*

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
  <a href="README.pt-BR.md"><img src="https://flagcdn.com/w20/br.png" alt="BR" /> Português (Brasil)</a> ·
  <a href="README.he.md"><img src="https://flagcdn.com/w20/il.png" alt="IL" /> עברית</a> ·
  <a href="README.uk.md"><img src="https://flagcdn.com/w20/ua.png" alt="UA" /> Українська</a> ·
  <a href="README.ar.md"><img src="https://flagcdn.com/w20/sa.png" alt="SA" /> <b>العربية</b></a>
</p>

[![Rust](https://img.shields.io/badge/Rust-stable-orange?logo=rust)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-GPUI%20Kit%201.1-6f42c1)](https://gpui-kit.com/)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20Linux%20%7C%20macOS-0078d4)](https://github.com/cniu6/proxyfilter-gui)
[![License](https://img.shields.io/badge/License-MIT-blue)](LICENSE)

[لقطات الشاشة](#لقطات-الشاشة) · [الميزات](#الميزات) · [مقارنة المحركات](#مقارنة-المحركات) · [التنزيل والتحزيم](#التنزيل-والتحزيم) · [البناء من المصدر](#البناء-من-المصدر)

</div>

---

<div dir="rtl">

*تُرجمت هذه الصفحة آليًا، والمرجع المعتمد هو [النسخة الإنجليزية](README.en.md).*

## مقدمة

يجمع **ProxyFilterGUI 0.01** بين نافذة سطح مكتب أصلية ومحرّك توجيه غير متزامن. شغّل `proxyfilter --version` لمعرفة إصدار نسختك. ولا يعني رقم الإصدار في الشيفرة المصدرية أن إصدارًا منشورًا يقابله.

- يكون TUN محددًا في الملف الشخصي الجديد لكنه يبقى متوقفًا، لذلك لا يفتح التشغيل الأول على سطح المكتب أي منفذ. أما تشغيل ملف شخصي جديد دون نافذة فيبدأ TUN. استخدم [مثال الاسترجاع المحلي](agent-readme.md) للاختبارات المحلية.
- يفتح تشغيل أي محرّك أيضًا منفذ Mixed المحلي `127.0.0.1:8765`. إذا كان المنفذ 8765 مشغولًا، يُستخدم في تلك المرة منفذ شاغر من 8761–8770 ويعرضه التطبيق. تنتقل القيمة الافتراضية القديمة `127.0.0.1:17890` إلى 8765 إذا لم تكن قد غيّرتها، لذا حدّث العملاء الذين يشيرون إلى المنفذ القديم.
- تُطبَّق القاعدة الافتراضية على الطلبات التي لا تطابق أي قاعدة. اختر «حظر» لمنع الاتصالات المباشرة للبيانات غير المطابقة.
- تبقى سجلات حركة البيانات المباشرة في ذاكرة مؤقتة حجمها 10 MiB. ولا يخزّن ملف التشخيص المحلي سوى الطابع الزمني والإصدار ونوع البناء ورمز الحدث.

---

## لقطات الشاشة

### الواجهة الحالية

نوافذ Linux حقيقية بواجهة باللغة الصينية المبسطة، بلقطة فاتحة وأخرى داكنة لكل صفحة، وكلها بالحجم الأصلي 2720×1720 (مقياس 2x). انقر على الصورة لعرضها بالحجم الكامل. العقد والقواعد وحركة البيانات بيانات تجريبية على عناوين الاسترجاع المحلي. لم تُلتقط بعد صور لهذا الإصدار من الواجهة على سطح مكتب Windows أو macOS.

#### نظرة عامة

السرعات المباشرة، ومخطط السرعة، والإجماليات لكل تطبيق ولكل عقدة، ومخطط مسارات التوجيه

<img src="docs/screenshots/overview-light.png" alt="نظرة عامة (المظهر الفاتح)" width="100%" />

<img src="docs/screenshots/overview-dark.png" alt="نظرة عامة (المظهر الداكن)" width="100%" />

#### الاتصالات

كل اتصال حسب البرنامج والبروتوكول والحالة

<img src="docs/screenshots/connections-light.png" alt="الاتصالات (المظهر الفاتح)" width="100%" />

<img src="docs/screenshots/connections-dark.png" alt="الاتصالات (المظهر الداكن)" width="100%" />

#### القواعد

إعادة الترتيب بالسحب، وعدد مرات التطابق، وقاعدة افتراضية لا يمكن حذفها

<img src="docs/screenshots/rules-light.png" alt="القواعد (المظهر الفاتح)" width="100%" />

<img src="docs/screenshots/rules-dark.png" alt="القواعد (المظهر الداكن)" width="100%" />

#### الوكلاء

العقد والمجموعات والسلاسل وزمن الاستجابة

<img src="docs/screenshots/proxies-light.png" alt="الوكلاء (المظهر الفاتح)" width="100%" />

<img src="docs/screenshots/proxies-dark.png" alt="الوكلاء (المظهر الداكن)" width="100%" />

#### الإعدادات

الفئات والبحث على اليسار

<img src="docs/screenshots/settings-light.png" alt="الإعدادات (المظهر الفاتح)" width="100%" />

<img src="docs/screenshots/settings-dark.png" alt="الإعدادات (المظهر الداكن)" width="100%" />

<details>
<summary><b>عرض الصفحات الأخرى: منافذ الوكيل، ومحرّكات الوكيل، والحماية، والأدوات</b></summary>

#### منافذ الوكيل

مستمعون مستقلون ووكيل النظام

<img src="docs/screenshots/ports-light.png" alt="منافذ الوكيل (المظهر الفاتح)" width="100%" />

<img src="docs/screenshots/ports-dark.png" alt="منافذ الوكيل (المظهر الداكن)" width="100%" />

#### محرّكات الوكيل

فحص الاعتماديات وتثبيتها، والأوضاع المتاحة

<img src="docs/screenshots/engines-light.png" alt="محرّكات الوكيل (المظهر الفاتح)" width="100%" />

<img src="docs/screenshots/engines-dark.png" alt="محرّكات الوكيل (المظهر الداكن)" width="100%" />

#### الحماية

اكتشاف الحلقات، وحدود UDP والاتصالات

<img src="docs/screenshots/protection-light.png" alt="الحماية (المظهر الفاتح)" width="100%" />

<img src="docs/screenshots/protection-dark.png" alt="الحماية (المظهر الداكن)" width="100%" />

#### الأدوات

أداة واحدة في كل علامة تبويب

<img src="docs/screenshots/tools-light.png" alt="الأدوات (المظهر الفاتح)" width="100%" />

<img src="docs/screenshots/tools-dark.png" alt="الأدوات (المظهر الداكن)" width="100%" />

</details>

### معاينات macOS وLinux

أزرار النافذة وقائمة علبة النظام في كل منصة، التُقطت في 2026-12-24.

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/macos-overview.png" alt="نظرة عامة على macOS (المظهر الفاتح)" /><br />
      <sub><b>النظرة العامة الفاتحة على macOS</b> — أزرار إشارة المرور الأصلية، نافذة حقيقية على جهاز macOS تابع لـ GitHub</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/macos-tray.png" alt="قائمة علبة النظام في macOS" /><br />
      <sub><b>قائمة علبة النظام في macOS</b> — أيقونة متكيّفة في شريط القوائم · فتح / إخفاء / خروج</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/linux-wayland-gnome.png" alt="Linux Wayland GNOME (Mutter)" /><br />
      <sub><b>Linux Wayland · GNOME</b> — نافذة Mutter 46.2 متداخلة بشريط عنوان يرسمه التطبيق</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/linux-kde-tray.png" alt="علبة StatusNotifier في Linux KDE" /><br />
      <sub><b>Linux KDE</b> — سطح مكتب Plasma 5.27، وأيقونة العلبة وقائمتها في أسفل اليمين</sub>
    </td>
  </tr>
</table>

> لم يُجرَ بعد التحقق على أجهزة فعلية من تغييرات 0.01 على macOS ومن Network Extension.

مزيد من نوافذ Linux X11: [اختيار المنافذ](docs/screenshots/platforms/linux-ports-select.png)، و[نافذة ضيقة بالمظهر الداكن](docs/screenshots/platforms/linux-ports-compact-dark.png)، و[فحص المتطلبات](docs/screenshots/platforms/linux-requirements.png). شغّل `bash scripts/check-unix-desktop.sh` على أي من المنصتين لاختبار بناء محلي لسطح المكتب دون تحزيم.

---

## الميزات

- **تطبيق أصلي على ثلاث منصات**
  - **Windows 11/10**: خلفية Fluent (`Auto` / `Mica` / `Mica Alt` / `Acrylic` / لون ثابت)، ومزامنة لون التمييز مع النظام، ورفع الصلاحيات عبر UAC مع إعادة التحقق، وخدمة في الخلفية (`ProxyFilterService`).
  - **macOS**: شريط عنوان قابل للسحب مع أزرار إشارة المرور الأصلية، وتنشيط تلقائي، وأيقونة علبة فاتحة/داكنة، وتحديد العملية المالكة لاتصالات الاسترجاع المحلي.
  - **Linux**: علبة StatusNotifier، وإظهار النسخة الوحيدة العاملة عبر مقبس، ومجلدات بيانات XDG، وتحجيم HiDPI على X11.
  - **المنصات الثلاث**: تتبع أيقونة العلبة مظهر النظام الفاتح أو الداكن، ويؤدي التشغيل مرة أخرى بمجلد البيانات نفسه إلى إظهار النافذة العاملة بالفعل.
- **ثلاثة أوضاع للمظهر وحركة سلسة**: `Auto` (اتباع النظام) / `Light` / `Dark`، وتبديل بتموّج دائري، ومؤشر تنقل منزلق، وانتقالات بين الصفحات وأقسام الإعدادات وعلامات التبويب (يمكن تعطيلها).
- **14 لغة + حزم JSON خارجية**: الصينية المبسطة / الصينية التقليدية / الإنجليزية / الإسبانية / الألمانية / اليابانية / الكورية / الفرنسية / الروسية / التركية / البرتغالية (البرازيل) / العبرية / الأوكرانية / العربية. يتبع التطبيق لغة النظام افتراضيًا. الترجمات إلى غير الصينية والإنجليزية واليابانية مولّدة آليًا ولم يراجعها بعد متحدثون أصليون. يُعرض نص العبرية والعربية من اليمين إلى اليسار، لكن تخطيط الواجهة لا ينعكس. تُحمَّل حزم JSON الخارجية أثناء التشغيل مع الرجوع إلى الإنجليزية عند نقص أي نص؛ وعند فشل بدء التشغيل تظهر نافذة تشخيص ثنائية اللغة تحدد الحقل المسبب للخطأ بدقة.
- **جداول مكثفة ومحرّك قواعد**: قوائم افتراضية، وأيقونات `.exe` أصلية، وتغيير الأولوية بسحب الصف كاملًا، ولقطات فورية للعمليات تُؤخذ مرة واحدة، ومدير ملفات شخصية يدعم استيراد **TOML / JSON / Clash YAML / Proxifier PPX** وتصديرها.
- **تخطيط قابل للتعديل**: اسحب أعمدة الجداول (انقر مرتين للملاءمة) وحواف مربعات الحوار لتغيير الحجم؛ وتُحفظ الأحجام.
- **مسار UDP منفصل**: يمكن لقاعدة واحدة أن تطبّق على UDP إجراءً مختلفًا عن TCP، بعقدة وبطاقة شبكة خروج خاصتين به. تُختار بطاقات الشبكة من شبكة بطاقات تظهر تفاصيلها عند تمرير المؤشر.
- **عرض مدمج في النوافذ الصغيرة**: عندما يقل العرض عن 900 يتحول الشريط الجانبي إلى أيقونات، وتحت 760 تكتفي أزرار الأدوات بالأيقونة (مرّر المؤشر لرؤية الاسم). يمكن تصغير النافذة حتى 560×440.
- **الاستيراد والتصدير ونقل الإعداد**: تستورد صفحة العقد العقدَ وتصدّرها؛ والإعدادات ← النسخ الاحتياطي والنقل يجمع العقد والمجموعات والسلاسل والقواعد ومنافذ الوكيل والملفات التعريفية وتفضيلات الواجهة في ملف واحد. كلمات مرور الوكيل فيه غير مشفّرة فاحفظه جيدًا؛ ولا يُنقل التشغيل التلقائي ولا الوضع الصارم ولا وكيل النظام.
- **تشغيل المحرّكات معًا**: محرّك رئيسي واحد في كل مرة، ويعمل إلى جانبه منفذ Mixed المحلي (مفعّل افتراضيًا) وقواعد جدار حماية WFP على Windows.
- **التنظيف بعد الانهيار**: تُزال المسارات المؤقتة وإدخالات جدار الحماية ووكيل النظام فور توقف التطبيق بشكل غير طبيعي؛ وبعد إعادة التشغيل أو انقطاع الكهرباء تُزال عند تسجيل الدخول أو التشغيل التالي. راجع [التفاصيل](docs/ADVANCED_PROTECTION.md#异常退出后的清理) (بالصينية).
- **الوضع الصارم (Windows، متوقف افتراضيًا)**: يحظر منذ إقلاع النظام الاتصالات الصادرة التي تتجاوز التوجيه، ويرفع الحظر ما دام التطبيق يعمل كمسؤول. استخدم TUN لتجنب التسريبات. أوقفه من صفحة «الحماية» أو بالأمر `proxyfilter --strict-off` من طرفية بصلاحيات المسؤول. راجع [التفاصيل](docs/ADVANCED_PROTECTION.md#严格模式windows) (بالصينية).
- **تثبيت الاعتماديات الناقصة (Linux)**: عند غياب `iproute2` أو `nftables` أو وحدة `tun`، تعرض صفحة «محرّكات الوكيل» الأمر وتثبّتها بعد موافقتك في نافذة التخويل الخاصة بالنظام.

---

## مقارنة المحركات

تعمل جميع الأوضاع الشفافة **دون حقن** (لا حقن DLL ولا Winsock LSP). لا تعمل المحرّكات الرئيسية معًا، ويمكن تشغيل منفذ Mixed وقواعد جدار حماية WFP إلى جانبها:

| المحرّك | المنصة | المتطلبات | ملاحظات |
| --- | --- | --- | --- |
| **محوّل TUN** (`smoltcp`) | Win / Linux / macOS | مسؤول / root؛ يحتاج Win إلى `wintun.dll` موقّع | موصى به: TCP/UDP بمكدس مزدوج لكل التطبيقات، مع تجاوز مدمج لاتصالات الوكلاء الأعلى |
| **اعتراض WinDivert** | Windows | مسؤول + `WinDivert.dll` / `WinDivert64.sys` | خريطة بتات للمنافذ بلا أقفال + مرحّل NAT على نهج ProxyBridge |
| **إعادة توجيه WFP callout** | Windows | مسؤول + برنامج تشغيل موقّع | إعادة توجيه في النواة إلى الاسترجاع المحلي مع تحديد العملية |
| **إعادة توجيه لكل تطبيق عبر nftables** | Linux | root + `nft` + `iproute2` | جدول `inet proxyfilter` خاص يُنظَّف تلقائيًا عند الإيقاف |
| **خطافات connect عبر eBPF** | Linux | root + cgroup v2 + نواة 5.14+ | يعيد كتابة الوجهات داخل النواة دون تغيير جدار الحماية |
| **Network Extension** | macOS | حزمة تطبيق موقّعة | وكيل شفاف لكل تطبيق تدعمه Apple، دون root |
| **إعادة التوجيه عبر pf** | macOS | root | مرساة pf مخصصة + `DIOCNATLOOK` |
| **جدار حماية Windows WFP** | Windows | مسؤول (دون برنامج تشغيل إضافي) | حظر حسب التطبيق / CIDR / المنفذ ومنع التسريبات، مع تنظيف تلقائي عند الخروج |
| **الخروج عبر بطاقة شبكة محددة** | Win / Linux / macOS | مسؤول / root | تثبيت بطاقة الشبكة دون فتح منافذ، والرجوع إلى المباشر أو الحظر عند اختفاء البطاقة |
| **منفذ Mixed المحلي + وكيل النظام** | الكل | **دون صلاحيات المسؤول** | `HTTP` / `CONNECT` / `SOCKS5 TCP+UDP` / `SOCKS4(a)` على الاسترجاع المحلي، وكلمة مرور اختيارية، ووكيل نظام بنقرة واحدة يُستعاد عند الإيقاف |

---

## التنزيل والتحزيم

لمعرفة الملف المناسب لنظامك وطريقة تثبيته وكيفية فتح التطبيق غير الموقّع على macOS أول مرة، راجع [التنزيل والتثبيت](docs/INSTALL.md#english).

افتح **الإعدادات ← حول** للتحقق من الإصدارات المستقرة في [GitHub Releases](https://github.com/cniu6/proxyfilter-gui/releases). إذا تعذّر الوصول إلى GitHub، فأدخل وكيل توجيه أمامي HTTP(S) لهذه الجلسة وأعد المحاولة. راجع الإصدار وأكّد التنزيل وتابع تقدمه. بعد التحقق من SHA-256، أكّد مرة أخرى لفتح المثبّت أو لاستبدال النسخة المحمولة مع الاحتفاظ بنسخة احتياطية. ويسري الاستبدال عند التشغيل التالي.

| المنصة | البناء | الناتج |
| --- | --- | --- |
| Windows x64 | `powershell -File installer/build.ps1` | ملف EXE محمول، وملف ZIP يضم الدليل والتراخيص، ومثبّت NSIS 3. استخدم `-PortableOnly` لتخطي NSIS. Wintun وWinDivert مضمّنان افتراضيًا ويُستخرجان عند الحاجة |
| Linux وmacOS | [التحزيم على النظام نفسه](docs/UNIX_PACKAGING.md) | أرشيفات محمولة لـ x64 وarm64، وملفات تنفيذية خام للتحديث، و`.deb` و`.rpm` و`.AppImage` لنظام Linux، و`.pkg` و`.dmg` لنظام macOS |
| GitHub Actions | [سير عمل البناء](.github/workflows/ci.yml) | يؤدي تشغيل `build` يدويًا أو دفع وسم `v*` إلى تحزيم الأهداف الستة كلها (24 ملفًا) مع `SHA256SUMS.txt`. ويرفعها الوسم أيضًا إلى مسودة Release ينشرها مشرف المشروع. غير موقّعة |

استخدم Tab أو Shift+Tab للتنقل وEnter أو Space لتفعيل عناصر التحكم. تشمل تسميات قارئ الشاشة التنقل والخيارات المقسّمة وتقدم التحديث. راجع [نطاق التغطية](docs/R12_WINDOW_ACCEPTANCE.md).

يمكن للوكلاء البرمجيين استخدام `proxyfilter --help` و[دليل CLI](agent-readme.md) المرفق دون خادم MCP. استخدم `--data-dir <PATH>` لعزل البيانات. يبدأ `--headless` المحرّك المحدد فورًا، بما في ذلك TUN في مجلد فارغ. ويتضمن الدليل مثالًا محدود المدة على الاسترجاع المحلي.


---

## البناء من المصدر

<div dir="ltr">

```powershell
cargo fmt --all -- --check
cargo clippy --offline --locked --workspace --no-default-features -- -D warnings
cargo clippy --offline --locked --workspace --all-targets -- -D warnings
cargo test --offline --locked --workspace --all-targets
cargo build --offline --locked --release -p proxyfilter
```

</div>

الوثائق: [الفهرس](docs/INDEX.md) · [البنية](docs/ARCHITECTURE.md) · [المحرّكات والتوجيه](docs/ENGINES_AND_ROUTING.md) · [نظام تصميم الواجهة](docs/UI_DESIGN_SYSTEM.md) · [الترجمة والتشخيص](docs/LOCALIZATION_AND_DIAGNOSTICS.md) · [الاختبار](docs/TESTING.md)

## المراجع

- [InterceptSuite/ProxyBridge](https://github.com/InterceptSuite/ProxyBridge): أداة متعددة المنصات ترسل بيانات TCP وUDP للتطبيقات المختارة عبر وكلاء. ويُعدّ اعتراض WinDivert والمرحّل المحلي فيها على Windows، وخطافات connect عبر eBPF مع مرحّل epoll على Linux، وخريطة البتات لقرارات المنافذ، وتعاملها مع أعداد كبيرة من الاتصالات، المرجع الرئيسي للمحرّكات الشفافة في هذا المشروع.
- [Ray-lea/Argus](https://github.com/Ray-lea/Argus): تطبيق سطح مكتب آخر مبني على GPUI؛ ويتبعه أسلوب الواجهة (الجداول المكثفة، وبطاقات النظرة العامة، والشريط الجانبي، والطبقات الضبابية). راجع [دراسة الأسلوب](docs/STYLE_STUDY_AND_REMAINING_WORK.md) (بالصينية).

مزيد من المقارنات: [مراجع أدوات الوكيل](docs/REFERENCES.md) (بالصينية).

## الترخيص

منشور بموجب ترخيص [MIT](LICENSE).

</div>
