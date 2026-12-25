<div align="center">

<img src="crates/proxyfilter/resources/icons/logo-128.png" width="80" height="80" alt="ProxyFilterGUI Logo" />

# ProxyFilterGUI

**נתב פרוקסי שולחני קל, מודרני וחוצה פלטפורמות, כתוב ב-Rust מקורי, עם פיצול תעבורה שקוף לפי יישום**

*נבנה עם GPUI Kit ו-Tokio.*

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
  <a href="README.he.md"><img src="https://flagcdn.com/w20/il.png" alt="IL" /> <b>עברית</b></a> ·
  <a href="README.uk.md"><img src="https://flagcdn.com/w20/ua.png" alt="UA" /> Українська</a> ·
  <a href="README.ar.md"><img src="https://flagcdn.com/w20/sa.png" alt="SA" /> العربية</a>
</p>

[![Rust](https://img.shields.io/badge/Rust-stable-orange?logo=rust)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-GPUI%20Kit%201.1-6f42c1)](https://gpui-kit.com/)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20Linux%20%7C%20macOS-0078d4)](https://github.com/cniu6/proxyfilter-gui)
[![License](https://img.shields.io/badge/License-MIT-blue)](LICENSE)

[צילומי מסך](#צילומי-מסך) · [תכונות](#תכונות) · [השוואת המנועים](#השוואת-המנועים) · [הורדה ואריזה](#הורדה-ואריזה) · [בנייה מקוד המקור](#בנייה-מקוד-המקור)

</div>

---

<div dir="rtl">

*דף זה תורגם בתרגום מכונה; הנוסח הקובע הוא [הגרסה האנגלית](README.en.md).*

## מבוא

**ProxyFilterGUI 0.01** משלב חלון שולחן עבודה מקורי עם מנוע ניתוב אסינכרוני. הריצו `proxyfilter --version` כדי לבדוק את הגרסה שברשותכם. מספר הגרסה בקוד המקור אינו מעיד שפורסמה מהדורה כזו.

- בפרופיל חדש נבחר TUN אך הוא נשאר עצור, ולכן ההפעלה הראשונה בשולחן העבודה אינה פותחת שום פורט. הפעלת פרופיל חדש ללא חלון מפעילה את TUN. לבדיקות מקומיות השתמשו ב[דוגמת הלולאה המקומית](agent-readme.md).
- הפעלת מנוע פותחת גם את פורט Mixed המקומי `127.0.0.1:8765`. אם 8765 תפוס, אותה הפעלה משתמשת בפורט פנוי מתוך 8761–8770 והיישום מציג אותו. ברירת המחדל הישנה `127.0.0.1:17890`, אם לא שונתה, עוברת ל-8765, ולכן עדכנו לקוחות שמצביעים על הפורט הישן.
- על בקשות שאינן תואמות לאף כלל חל כלל ברירת המחדל. בחרו ״חסימה״ כדי למנוע חיבורים ישירים של תעבורה שאינה תואמת.
- רשומות התעבורה החיה נשמרות במאגר זיכרון של 10 MiB. קובץ האבחון המקומי שומר רק חותמת זמן, גרסה, סוג בנייה וקוד אירוע.

---

## צילומי מסך

### הממשק הנוכחי

חלונות Linux אמיתיים עם ממשק בסינית מפושטת, צילום בהיר וצילום כהה לכל דף, כולם במקור בגודל 2720×1720 (קנה מידה 2x). לחצו על תמונה כדי לראות אותה בגודל מלא. הצמתים, הכללים והתעבורה הם נתוני הדגמה בכתובות לולאה מקומית. גרסה זו של הממשק עדיין לא צולמה בשולחן עבודה של Windows או macOS.

#### סקירה

קצבים בזמן אמת, תרשים קצב, סיכומים לפי יישום ולפי צומת, תרשים מסלולי הניתוב

<img src="docs/screenshots/overview-light.png" alt="סקירה (ערכת נושא בהירה)" width="100%" />

<img src="docs/screenshots/overview-dark.png" alt="סקירה (ערכת נושא כהה)" width="100%" />

#### חיבורים

כל חיבור לפי תוכנה, פרוטוקול ומצב

<img src="docs/screenshots/connections-light.png" alt="חיבורים (ערכת נושא בהירה)" width="100%" />

<img src="docs/screenshots/connections-dark.png" alt="חיבורים (ערכת נושא כהה)" width="100%" />

#### כללים

גרירה לשינוי הסדר, מוני התאמות, כלל ברירת מחדל שאינו ניתן למחיקה

<img src="docs/screenshots/rules-light.png" alt="כללים (ערכת נושא בהירה)" width="100%" />

<img src="docs/screenshots/rules-dark.png" alt="כללים (ערכת נושא כהה)" width="100%" />

#### שרתי פרוקסי

צמתים, קבוצות, שרשראות והשהיה

<img src="docs/screenshots/proxies-light.png" alt="שרתי פרוקסי (ערכת נושא בהירה)" width="100%" />

<img src="docs/screenshots/proxies-dark.png" alt="שרתי פרוקסי (ערכת נושא כהה)" width="100%" />

#### הגדרות

קטגוריות וחיפוש בצד שמאל

<img src="docs/screenshots/settings-light.png" alt="הגדרות (ערכת נושא בהירה)" width="100%" />

<img src="docs/screenshots/settings-dark.png" alt="הגדרות (ערכת נושא כהה)" width="100%" />

<details>
<summary><b>הצגת שאר הדפים: פורטים של פרוקסי, מנועי פרוקסי, הגנה, כלים</b></summary>

#### פורטים של פרוקסי

מאזינים עצמאיים ופרוקסי מערכת

<img src="docs/screenshots/ports-light.png" alt="פורטים של פרוקסי (ערכת נושא בהירה)" width="100%" />

<img src="docs/screenshots/ports-dark.png" alt="פורטים של פרוקסי (ערכת נושא כהה)" width="100%" />

#### מנועי פרוקסי

בדיקת תלויות והתקנתן, מצבים זמינים

<img src="docs/screenshots/engines-light.png" alt="מנועי פרוקסי (ערכת נושא בהירה)" width="100%" />

<img src="docs/screenshots/engines-dark.png" alt="מנועי פרוקסי (ערכת נושא כהה)" width="100%" />

#### הגנה

זיהוי לולאות, מגבלות UDP וחיבורים

<img src="docs/screenshots/protection-light.png" alt="הגנה (ערכת נושא בהירה)" width="100%" />

<img src="docs/screenshots/protection-dark.png" alt="הגנה (ערכת נושא כהה)" width="100%" />

#### כלים

כלי אחד בכל לשונית

<img src="docs/screenshots/tools-light.png" alt="כלים (ערכת נושא בהירה)" width="100%" />

<img src="docs/screenshots/tools-dark.png" alt="כלים (ערכת נושא כהה)" width="100%" />

</details>

### תצוגה מקדימה ב-macOS וב-Linux

לחצני החלון ותפריט המגש בכל פלטפורמה, צולם ב-2026-12-24.

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/macos-overview.png" alt="סקירה ב-macOS (ערכת נושא בהירה)" /><br />
      <sub><b>סקירה בהירה ב-macOS</b> — לחצני הרמזור המקוריים, חלון אמיתי במחשב macOS של GitHub</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/macos-tray.png" alt="תפריט המגש ב-macOS" /><br />
      <sub><b>תפריט המגש ב-macOS</b> — סמל מסתגל בשורת התפריטים · פתיחה / הסתרה / יציאה</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/linux-wayland-gnome.png" alt="Linux Wayland GNOME (Mutter)" /><br />
      <sub><b>Linux Wayland · GNOME</b> — חלון Mutter 46.2 מקונן עם שורת כותרת שהיישום מצייר</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/linux-kde-tray.png" alt="מגש StatusNotifier ב-Linux KDE" /><br />
      <sub><b>Linux KDE</b> — שולחן עבודה Plasma 5.27, סמל המגש והתפריט בפינה הימנית התחתונה</sub>
    </td>
  </tr>
</table>

> אימות על חומרה אמיתית של שינויי 0.01 ב-macOS ושל Network Extension עדיין לא נעשה.

חלונות Linux X11 נוספים: [בחירת פורטים](docs/screenshots/platforms/linux-ports-select.png), [חלון צר במצב כהה](docs/screenshots/platforms/linux-ports-compact-dark.png) ו[בדיקת דרישות](docs/screenshots/platforms/linux-requirements.png). הריצו `bash scripts/check-unix-desktop.sh` בכל אחת משתי הפלטפורמות כדי לבדוק בנייה שולחנית מקומית ללא אריזה.

---

## תכונות

- **יישום מקורי בשלוש פלטפורמות**
  - **Windows 11/10**: חומר חלון Fluent (`Auto` / `Mica` / `Mica Alt` / `Acrylic` / אחיד), סנכרון צבע ההדגשה של המערכת, העלאת הרשאות דרך UAC עם אימות חוזר, שירות רקע (`ProxyFilterService`).
  - **macOS**: שורת כותרת לגרירה עם לחצני הרמזור המקוריים, הפעלה אוטומטית בחזית, סמל מגש בהיר/כהה, שיוך תהליכים בלולאה המקומית.
  - **Linux**: מגש StatusNotifier, הערת המופע היחיד דרך socket, תיקיות נתונים לפי XDG, התאמת קנה מידה ל-HiDPI ב-X11.
  - **שלושתן**: סמל המגש עוקב אחר ערכת הנושא הבהירה או הכהה של המערכת, והפעלה נוספת עם אותה תיקיית נתונים מציגה את החלון שכבר פועל.
- **ערכת נושא בשלושה מצבים ותנועה חלקה**: `Auto` (לפי המערכת) / `Light` / `Dark`, מעבר באדווה מעגלית, מחוון ניווט מחליק, ומעברים בין דפים, מקטעי הגדרות ולשוניות (ניתן לכבות).
- **14 שפות + חבילות JSON חיצוניות**: סינית מפושטת / סינית מסורתית / אנגלית / ספרדית / גרמנית / יפנית / קוריאנית / צרפתית / רוסית / טורקית / פורטוגזית (ברזיל) / עברית / אוקראינית / ערבית. כברירת מחדל היישום פועל בשפת המערכת. כל התרגומים מלבד סינית, אנגלית ויפנית נוצרו במכונה ועדיין לא הוגהו בידי דוברי שפת אם. בעברית ובערבית הטקסט מוצג מימין לשמאל, אך הפריסה אינה הפוכה. חבילות JSON חיצוניות נטענות תוך כדי ריצה, ומחרוזות חסרות מוצגות באנגלית; בכשל בהפעלה מוצג חלון אבחון דו-לשוני עם השדה המדויק שנכשל.
- **טבלאות צפופות ומנוע כללים**: רשימות וירטואליות, סמלי `.exe` מקוריים, קביעת עדיפות בגרירת השורה כולה, תצלומי מצב חד-פעמיים של תהליכים, מנהל פרופילים עם ייבוא וייצוא של **TOML / JSON / Clash YAML / Proxifier PPX**.
- **פריסה מתכווננת**: גררו עמודות בטבלה (לחיצה כפולה להתאמה) ואת שולי תיבות הדו-שיח כדי לשנות גודל; הגדלים נשמרים.
- **נתיב UDP נפרד**: כלל אחד יכול להחיל על UDP פעולה שונה מזו של TCP, עם צומת וכרטיס רשת יוצא משלו. כרטיסי הרשת נבחרים מרשת של כרטיסיות, והפרטים מוצגים בריחוף.
- **תצוגה קומפקטית בחלון קטן**: ברוחב קטן מ־900 סרגל הצד הופך לעמודת סמלים, ומתחת ל־760 כפתורי הכלים מציגים סמל בלבד (השם מופיע בריחוף). אפשר להקטין את החלון עד 560×440.
- **ייבוא, ייצוא והעברה**: בדף הצמתים אפשר לייבא ולייצא צמתים; הגדרות ← גיבוי והעברה אורז צמתים, קבוצות פרוקסי, שרשראות, כללים, יציאות פרוקסי, פרופילים והעדפות ממשק לקובץ אחד. סיסמאות הפרוקסי בקובץ אינן מוצפנות, שמרו עליו; הפעלה אוטומטית, מצב קפדני ופרוקסי המערכת אינם מועברים.
- **הפעלת מנועים במקביל**: מנוע ראשי אחד בכל פעם, ולצידו פורט Mixed המקומי (פועל כברירת מחדל) וב-Windows גם כללי חומת האש WFP.
- **ניקוי לאחר קריסה**: מסלולים זמניים, רשומות חומת אש ופרוקסי המערכת מוסרים מיד כשהיישום קורס; לאחר הפעלה מחדש או הפסקת חשמל, בכניסה למערכת או בהפעלה הבאה. ראו [פרטים](docs/ADVANCED_PROTECTION.md#异常退出后的清理) (בסינית).
- **מצב קפדני (Windows, כבוי כברירת מחדל)**: חוסם מרגע האתחול חיבורים יוצאים שעוקפים את הניתוב, ומסיר את החסימה כל עוד היישום פועל כמנהל מערכת. השתמשו ב-TUN כדי למנוע דליפות. כבו אותו בדף ״הגנה״ או באמצעות `proxyfilter --strict-off` ממסוף של מנהל מערכת. ראו [פרטים](docs/ADVANCED_PROTECTION.md#严格模式windows) (בסינית).
- **התקנת תלויות חסרות (Linux)**: כאשר `iproute2`, `nftables` או המודול `tun` חסרים, דף ״מנועי פרוקסי״ מציג את הפקודה ומתקין אותם לאחר אישור בבקשת ההרשאה של המערכת.

---

## השוואת המנועים

כל המצבים השקופים פועלים **ללא הזרקה** (ללא הזרקת DLL וללא Winsock LSP). המנועים הראשיים אינם פועלים יחד; פורט Mixed וכללי חומת האש WFP יכולים לפעול לצידם:

| מנוע | פלטפורמה | דרישות | הערות |
| --- | --- | --- | --- |
| **מתאם TUN** (`smoltcp`) | Win / Linux / macOS | מנהל מערכת / root; ב-Win דרוש `wintun.dll` חתום | מומלץ: TCP/UDP במחסנית כפולה לכל היישומים, עקיפה מובנית עבור שרתי המעלה |
| **יירוט WinDivert** | Windows | מנהל מערכת + `WinDivert.dll` / `WinDivert64.sys` | מפת סיביות של פורטים ללא נעילות + ממסר NAT בסגנון ProxyBridge |
| **ניתוב מחדש ב-WFP callout** | Windows | מנהל מערכת + מנהל התקן חתום | ניתוב מחדש בליבה אל הלולאה המקומית עם שיוך לתהליך |
| **ניתוב מחדש לפי יישום ב-nftables** | Linux | root + `nft` + `iproute2` | טבלת `inet proxyfilter` נפרדת, מתנקה אוטומטית בעצירה |
| **ווי connect ב-eBPF** | Linux | root + cgroup v2 + ליבה 5.14+ | משכתב יעדים בתוך הליבה, ללא שינויים בחומת האש |
| **Network Extension** | macOS | חבילת יישום חתומה | פרוקסי שקוף לפי יישום בתמיכת Apple, ללא root |
| **ניתוב מחדש ב-pf** | macOS | root | עוגן pf ייעודי + `DIOCNATLOOK` |
| **חומת האש WFP של Windows** | Windows | מנהל מערכת (ללא מנהל התקן נוסף) | חסימה לפי יישום / CIDR / פורט והגנה מדליפות, ניקוי אוטומטי ביציאה |
| **יציאה דרך כרטיס רשת קבוע** | Win / Linux / macOS | מנהל מערכת / root | קיבוע לכרטיס רשת ללא פתיחת פורטים, מעבר לחיבור ישיר או חסימה כשהכרטיס נעלם |
| **פורט Mixed מקומי + פרוקסי מערכת** | הכול | **ללא הרשאות מנהל מערכת** | `HTTP` / `CONNECT` / `SOCKS5 TCP+UDP` / `SOCKS4(a)` בלולאה המקומית, סיסמה אופציונלית, פרוקסי מערכת בלחיצה אחת עם שחזור בעצירה |

---

## הורדה ואריזה

איזה קובץ להוריד למערכת שלכם, איך להתקין אותו ואיך לפתוח בפעם הראשונה את היישום הלא חתום ב-macOS: ראו [הורדה והתקנה](docs/INSTALL.md#english).

פתחו את **הגדרות ← אודות** כדי לבדוק אם יש גרסאות יציבות ב-[GitHub Releases](https://github.com/cniu6/proxyfilter-gui/releases). אם אין גישה ל-GitHub, הזינו פרוקסי העברה מסוג HTTP(S) להפעלה זו ונסו שוב. עיינו במהדורה, אשרו את ההורדה ועקבו אחר ההתקדמות. לאחר אימות SHA-256 אשרו שוב כדי לפתוח את המתקין או להחליף עותק נייד תוך שמירת גיבוי. ההחלפה נכנסת לתוקף בהפעלה הבאה.

| פלטפורמה | בנייה | תוצר |
| --- | --- | --- |
| Windows x64 | `powershell -File installer/build.ps1` | קובץ EXE נייד, ZIP עם מדריך ורישיונות ומתקין NSIS 3. השתמשו ב-`-PortableOnly` כדי לדלג על NSIS. Wintun ו-WinDivert מוטמעים כברירת מחדל ומחולצים לפי הצורך |
| Linux ו-macOS | [אריזה מקומית](docs/UNIX_PACKAGING.md) | ארכיונים ניידים ל-x64 ול-arm64, קובצי הפעלה גולמיים לעדכון, `.deb`, `.rpm` ו-`.AppImage` ל-Linux, `.pkg` ו-`.dmg` ל-macOS |
| GitHub Actions | [תהליך הבנייה](.github/workflows/ci.yml) | הרצה ידנית של `build` או דחיפת תגית `v*` אורזת את כל ששת היעדים (24 קבצים) עם `SHA256SUMS.txt`. תגית גם מעלה אותם לטיוטת Release שמתחזק הפרויקט מפרסם. ללא חתימה |

השתמשו ב-Tab או ב-Shift+Tab לניווט וב-Enter או במקש הרווח להפעלת פקדים. תוויות לקורא מסך קיימות בניווט, בבחירות המקוטעות ובהתקדמות העדכון. ראו [היקף הכיסוי](docs/R12_WINDOW_ACCEPTANCE.md).

סוכנים יכולים להשתמש ב-`proxyfilter --help` וב[מדריך ה-CLI](agent-readme.md) המצורף ללא שרת MCP. השתמשו ב-`--data-dir <PATH>` כדי לבודד נתונים. `--headless` מפעיל מיד את המנוע שנבחר, כולל TUN בתיקייה ריקה. המדריך כולל דוגמת לולאה מקומית מוגבלת בזמן.


---

## בנייה מקוד המקור

<div dir="ltr">

```powershell
cargo fmt --all -- --check
cargo clippy --offline --locked --workspace --no-default-features -- -D warnings
cargo clippy --offline --locked --workspace --all-targets -- -D warnings
cargo test --offline --locked --workspace --all-targets
cargo build --offline --locked --release -p proxyfilter
```

</div>

תיעוד: [אינדקס](docs/INDEX.md) · [ארכיטקטורה](docs/ARCHITECTURE.md) · [מנועים וניתוב](docs/ENGINES_AND_ROUTING.md) · [מערכת עיצוב הממשק](docs/UI_DESIGN_SYSTEM.md) · [לוקליזציה ואבחון](docs/LOCALIZATION_AND_DIAGNOSTICS.md) · [בדיקות](docs/TESTING.md)

## מקורות

- [InterceptSuite/ProxyBridge](https://github.com/InterceptSuite/ProxyBridge): כלי חוצה פלטפורמות ששולח TCP ו-UDP של יישומים נבחרים דרך שרתי פרוקסי. יירוט WinDivert והממסר המקומי שלו ב-Windows, ווי ה-connect ב-eBPF עם ממסר epoll ב-Linux, מפת הסיביות להחלטות לפי פורט והטיפול במספר גדול של חיבורים הם מקור ההשראה העיקרי למנועים השקופים של פרויקט זה.
- [Ray-lea/Argus](https://github.com/Ray-lea/Argus): יישום שולחני נוסף מבוסס GPUI; סגנון הממשק (טבלאות צפופות, כרטיסי סקירה, סרגל צד ושכבות חלביות) הולך בעקבותיו. ראו [מחקר הסגנון](docs/STYLE_STUDY_AND_REMAINING_WORK.md) (בסינית).

השוואות נוספות: [חומר עזר על כלי פרוקסי](docs/REFERENCES.md) (בסינית).

## רישיון

מופץ תחת רישיון [MIT](LICENSE).

</div>
