<div align="center">

<img src="../../crates/proxyfilter/resources/icons/logo-128.png" width="88" height="88" alt="ProxyFilterGUI" />

# ProxyFilterGUI

### אתם מחליטים מאיפה יוצאת התעבורה של כל תוכנה

לקוח פרוקסי שולחני שמנתב לפי תוכנה, דומיין ו-IP · ‏Windows / Linux / macOS · ‏Rust מקורי · בלי הזרקה לתהליכים

[![Platform](https://img.shields.io/badge/Windows%20%7C%20Linux%20%7C%20macOS-0078d4)](#)
[![Rust](https://img.shields.io/badge/Rust-stable-orange?logo=rust)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-GPUI%20Kit%201.1-6f42c1)](https://gpui-kit.com/)
[![License](https://img.shields.io/badge/License-MIT-blue)](../../LICENSE)

**[תכונות](#תכונות) · [התחלה מהירה](#התחלה-מהירה) · [צילומי מסך](#צילומי-מסך) · [מנועים](#מנועים) · [שורת הפקודה](#שורת-הפקודה) · [תיעוד](#תיעוד)**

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
  <a href="README.he.md"><img src="https://flagcdn.com/w20/il.png" alt="IL" /> <b>עברית</b></a> ·
  <a href="README.uk.md"><img src="https://flagcdn.com/w20/ua.png" alt="UA" /> Українська</a> ·
  <a href="README.ar.md"><img src="https://flagcdn.com/w20/sa.png" alt="SA" /> العربية</a>
</sub></p>

</div>

<div dir="rtl">

<a href="../screenshots/overview-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/overview-dark.png" /><img src="../screenshots/overview-light.png" alt="סקירת תעבורה" width="100%" /></picture></a>

הדפדפן דרך הונג קונג, המוזיקה דרך טוקיו, רשת המשרד ישירות ודומייני פרסום חסומים. טבלת כללים אחת, בלי להגדיר פרוקסי בכל תוכנה.

| מה רוצים | הכלל |
| --- | --- |
| להצמיד את הדפדפן לצומת | תוכנה = `chrome.exe` ← פרוקסי |
| להשאיר את הרשת המקומית מחוץ לפרוקסי | יעד = `192.168.0.0/16` ← ישיר |
| לחסום פרסומות ועוקבים | דומיין = `*.ads.example.com` ← חסימה |
| להוציא מנהל הורדות מכרטיס הרשת השני | תוכנה = `downloader.exe` ← ממשק |

## תכונות

| | |
| :--- | :--- |
| **כללי ניתוב** | לפי תוכנה, דומיין, IP/CIDR, פורט ופרוטוקול; סידור בגרירה. יציאה: ישירה, צומת, קבוצה, שרשרת, ממשק או חסימה, עם בחירה נפרדת ל-UDP. מוני פגיעות ובדיקת כללים. |
| **צמתים** | SOCKS5, SOCKS4a, HTTP, HTTPS, Shadowsocks, [L2TP / L2TP+IPsec / PPTP VPN](../VPN_NODES.md). קבוצות, שרשראות, בדיקת השהיה ו-DNS לכל צומת. |
| **פורטי פרוקסי** | עד 32 כניסות HTTP/SOCKS עצמאיות, לכל אחת צומת, ממשק, סיסמה ורשימת לקוחות. לחיצה אחת הופכת לפרוקסי המערכת. |
| **כמה כרטיסי רשת** | האזנה בכמה ממשקים; ביציאה חיבור רוחב פס או גיבוי לפי עדיפות. |
| **תמונת מצב** | מהירות חיה, סיכומים לפי יישום וצומת, יומן חיבורים ומפת ניתוב. |
| **עלייה עם המחשב** | שירות שרץ לפני הכניסה למשתמש והרצת סקריפטים בהפעלה. |
| **ניקוי** | אחרי קריסה מוסרים הנתיבים, כללי חומת האש ופרוקסי המערכת שנוספו. ב-Windows יש מצב קפדני, כבוי כברירת מחדל. |
| **העברה** | ייבוא וייצוא כללים ב-TOML, JSON, Clash YAML או Proxifier PPX; כל ההגדרות בקובץ אחד. |
| **כלים** | פורטים תפוסים, חיבור מחדש ל-Wi-Fi, מידע IP, שאילתת DNS, בדיקת פורט, סקריפטים בהפעלה. |
| **ממשק** | ערכה בהירה וכהה לפי המערכת, סמל במגש, 14 שפות. |

## התחלה מהירה

### 1. בנייה

**גרסה 0.04** זמינה: [דף הגרסה `v0.04`](https://github.com/cniu6/proxyfilter-gui/releases/tag/v0.04). קובצי ההתקנה לא חתומים. אופן הפתיחה מוסבר ב[הורדה והתקנה](../INSTALL.md).

<!-- dl:direct:he -->

| מערכת | בדרך כלל מורידים | פורמטים אחרים (ניידים ועוד) |
| --- | --- | --- |
| Windows 10 / 11 (x64, ARM64); ב-Win7–8.1 מותקנת גרסת הווב | [windows-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) | [x64 .zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.zip) · [x64 .exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.exe) · [ARM64 .zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.zip) · [ARM64 .exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.exe) |
| Windows 7 64 סיביות (ההתקנה כוללת דפדפן) | [windows7-x64-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) | [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.zip) · [.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.exe) |
| Windows 7 32 סיביות (ההתקנה כוללת דפדפן) | [windows7-x86-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) | [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.zip) · [.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.exe) |
| macOS Apple Silicon | [macos-arm64.dmg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) | [.pkg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.pkg) · [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable.zip) · [קובץ הרצה יחיד](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable) |
| macOS Intel | [macos-x64.dmg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) | [.pkg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.pkg) · [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable.zip) · [קובץ הרצה יחיד](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable) |
| Linux x64 | [linux-x64.deb](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) | [.rpm](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.rpm) · [.AppImage](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.AppImage) · [.tar.gz](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable.tar.gz) · [קובץ הרצה יחיד](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable) |
| Linux arm64 | [linux-arm64.deb](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) | [.rpm](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.rpm) · [.AppImage](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.AppImage) · [.tar.gz](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable.tar.gz) · [קובץ הרצה יחיד](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable) |

סכומי ביקורת: [SHA256SUMS.txt](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/SHA256SUMS.txt). כל הקבצים נמצאים גם ב[דף הגרסה v0.04](https://github.com/cniu6/proxyfilter-gui/releases/tag/v0.04). הגרסאות הניידות ל-Windows 7 דורשות Chrome או Edge.

<!-- dl:end -->

<details>
<summary><b>הורדה דרך מראות GitHub לסין היבשתית</b></summary>

<!-- dl:mirror:he -->

אם GitHub איטי או לא נגיש, הורידו מהטבלה הזו. הקישורים עוברים דרך `gh-proxy.com`; אם קובץ ההתקנה הראשי לא יורד, נסו את גיבוי 2 (`gh-proxy.org`), 3 (`ghproxy.net`) או 4 (`ghfast.top`). בפורמטים אחרים החליפו את שם המתחם שבתחילת הקישור באחד מהם. אלה שרתי תיווך של צד שלישי, לכן ודאו תמיד את הקובץ מול [SHA256SUMS.txt](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/SHA256SUMS.txt) מ-GitHub.

| מערכת | בדרך כלל מורידים | פורמטים אחרים (ניידים ועוד) |
| --- | --- | --- |
| Windows 10 / 11 (x64, ARM64); ב-Win7–8.1 מותקנת גרסת הווב | [windows-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe)<br>גיבוי [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) | [x64 .zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.zip) · [x64 .exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.exe) · [ARM64 .zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.zip) · [ARM64 .exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.exe) |
| Windows 7 64 סיביות (ההתקנה כוללת דפדפן) | [windows7-x64-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe)<br>גיבוי [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) | [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.zip) · [.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.exe) |
| Windows 7 32 סיביות (ההתקנה כוללת דפדפן) | [windows7-x86-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe)<br>גיבוי [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) | [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.zip) · [.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.exe) |
| macOS Apple Silicon | [macos-arm64.dmg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg)<br>גיבוי [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) | [.pkg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.pkg) · [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable.zip) · [קובץ הרצה יחיד](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable) |
| macOS Intel | [macos-x64.dmg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg)<br>גיבוי [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) | [.pkg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.pkg) · [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable.zip) · [קובץ הרצה יחיד](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable) |
| Linux x64 | [linux-x64.deb](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb)<br>גיבוי [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) | [.rpm](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.rpm) · [.AppImage](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.AppImage) · [.tar.gz](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable.tar.gz) · [קובץ הרצה יחיד](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable) |
| Linux arm64 | [linux-arm64.deb](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb)<br>גיבוי [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) | [.rpm](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.rpm) · [.AppImage](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.AppImage) · [.tar.gz](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable.tar.gz) · [קובץ הרצה יחיד](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable) |

<!-- dl:end -->

</details>

אפשר גם לבנות מקוד המקור:

התקינו Rust stable עדכני (`rustup update stable`). ב-Windows נדרשים כלי MSVC, ב-macOS נדרש Xcode.

<div dir="ltr">

```bash
git clone https://github.com/cniu6/proxyfilter-gui.git
cd proxyfilter-gui
cargo build --locked --release -p proxyfilter
./target/release/proxyfilter        # Windows: .\target\release\proxyfilter.exe
```

</div>

כדי להשתמש ב-TUN או WinDivert ב-Windows, השתמשו בסקריפט האריזה שמוריד ומאמת את מנהלי ההתקן (`cargo build` רגיל אינו כולל אותם):

<div dir="ltr">

```powershell
powershell -File installer/build.ps1 -Arch x64 -PortableOnly
```

</div>

<details>
<summary>ספריות פיתוח ל-Linux ‏(Debian / Ubuntu)</summary>

<div dir="ltr">

```bash
sudo apt-get install -y build-essential pkg-config libfontconfig1-dev libfreetype6-dev \
  libsqlite3-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev \
  libxcb1-dev libxcb-render0-dev libxcb-shm0-dev libvulkan-dev libasound2-dev
```

</div>

</details>

### 2. שלושה צעדים

1. מוסיפים צומת בעמוד **הצמתים**.
2. מוסיפים כללים בעמוד **כללי הניתוב**. מה שלא תואם הולך לכלל ברירת המחדל, בתחילה ישיר.
3. בוחרים מצב בעמוד **המנועים** ומפעילים.

- **כל התוכנות:** ‏TUN. נדרשות הרשאות מנהל או root, ואין צורך בהגדרות בתוכנות.
- **בלי הרשאות מוגברות:** פורט פרוקסי מקומי, ומכוונים את התוכנות אל `127.0.0.1:8765` ‏(HTTP או SOCKS5).

בהפעלה הראשונה המנוע מושבת: לא נפתח פורט, ופרוקסי המערכת, הנתיבים וה-DNS לא משתנים.

## צילומי מסך

חלונות Linux אמיתיים (ממשק בסינית מפושטת), נתוני הדגמה, 2026-12-25. התמונות עוקבות אחרי ערכת הצבעים של GitHub; לחיצה פותחת את המקור 2720×1720.

<table>
  <tr>
    <td width="50%" align="center"><a href="../screenshots/rules-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/rules-dark.png" /><img src="../screenshots/rules-light.png" alt="כללי ניתוב" width="100%" /></picture></a><br /><b>כללי ניתוב</b></td>
    <td width="50%" align="center"><a href="../screenshots/connections-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/connections-dark.png" /><img src="../screenshots/connections-light.png" alt="חיבורים" width="100%" /></picture></a><br /><b>חיבורים</b></td>
  </tr>
  <tr>
    <td width="50%" align="center"><a href="../screenshots/proxies-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/proxies-dark.png" /><img src="../screenshots/proxies-light.png" alt="צמתים" width="100%" /></picture></a><br /><b>צמתים</b></td>
    <td width="50%" align="center"><a href="../screenshots/ports-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/ports-dark.png" /><img src="../screenshots/ports-light.png" alt="פורטי פרוקסי" width="100%" /></picture></a><br /><b>פורטי פרוקסי</b></td>
  </tr>
</table>

<details>
<summary><b>עמודים נוספים</b></summary>

#### מנועים

<a href="../screenshots/engines-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/engines-dark.png" /><img src="../screenshots/engines-light.png" alt="מנועים" width="100%" /></picture></a>

#### הגנה

<a href="../screenshots/protection-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/protection-dark.png" /><img src="../screenshots/protection-light.png" alt="הגנה" width="100%" /></picture></a>

#### הגדרות

<a href="../screenshots/settings-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/settings-dark.png" /><img src="../screenshots/settings-light.png" alt="הגדרות" width="100%" /></picture></a>

</details>

<details>
<summary><b>חלון ומגש ב-macOS וב-Linux</b></summary>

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

תמונות macOS צולמו במחשב macOS של GitHub ב-2026-12-24. חלונות Linux נוספים: [פורטי פרוקסי](../screenshots/platforms/linux-ports-select.png) · [פורטי פרוקסי (compact)](../screenshots/platforms/linux-ports-compact-dark.png) · [מנועים](../screenshots/platforms/linux-requirements.png)

</details>

## מנועים

בוחרים מנוע ראשי אחד; פורט הפרוקסי המקומי וכללי חומת האש של Windows יכולים לרוץ לצידו. אף מצב אינו טוען DLL לתוכנות אחרות או משתמש ב-Winsock LSP.

| מצב | מערכת | דרישות |
| :--- | :--- | :--- |
| **פורט פרוקסי מקומי** | Windows · Linux · macOS | ללא הרשאות מוגברות |
| **כרטיס TUN וירטואלי** (מומלץ) | Windows · Linux · macOS | מנהל/root. ב-Windows נדרש `wintun.dll` |
| יירוט WinDivert | Windows | מנהל ומנהל התקן WinDivert |
| הפניית nftables | Linux | root, ‏`nft` ו-`iproute2` |
| הפניית eBPF | Linux | root, ‏cgroup v2, ליבה 5.14+ |
| הפניית pf | macOS | root, ‏TCP בלבד |
| Network Extension | macOS | צריך לחתום ולארוז את הרחבת המערכת |
| כללי חומת אש | Windows | מנהל. חוסם או מתיר, לא מעביר |
| מנהל התקן סינון NDIS | Windows | מנהל; מנהל ההתקן WinpkFilter מצורף (לשימוש לא מסחרי בלבד) |
| שער רשת מקומית | Linux | root, ‏`nft` ו-`iproute2`. רק מכשירים אחרים שמשתמשים במחשב הזה כשער; כבוי עד שבוחרים בו |

מגבלות כל מצב: [מנועים וניתוב](../ENGINES_AND_ROUTING.md).

## שורת הפקודה

פקודות המשנה המובנות מדפיסות JSON ומסתירות סיסמאות; סקריפטים וסוכני AI יכולים לקרוא להן ישירות.

<div dir="ltr">

```bash
# הצגת מצב
proxyfilter status
# הוספת צומת
proxyfilter proxies add --name hk --protocol socks5 --host 127.0.0.1 --port 1080
# ניתוב תוכנה דרכו
proxyfilter rules add --action proxy:<ID> --process chrome.exe
# בדיקה איזה כלל יתפוס דומיין
proxyfilter rules test --domain api.github.com
# הרצה ללא חלון
proxyfilter --headless
```

</div>

תיעוד מלא: [מדריך לסוכנים](../../agent-readme.md).

## נתונים ואבטחה

- ההגדרות נמצאות ב-`%LOCALAPPDATA%\ProxyFilterGUI` ‏(Windows), ‏`~/.local/share/proxyfiltergui` ‏(Linux) או `~/Library/Application Support/ProxyFilterGUI` ‏(macOS). אפשר לשנות עם `--data-dir`.
- בתצורה נשמרות סיסמאות הצמתים; אפשר להפעיל הצפנה בהגדרות. קובצי העברה מיוצאים הם טקסט גלוי.
- החבילות אינן חתומות. פרטי הגרסה וסכום הביקורת נקראים מ-GitHub בלבד, ישירות או דרך הפרוקסי שלכם. אם ההורדה הישירה נכשלת, משתמשים במראות מובנות של צד שלישי והקובץ עדיין נבדק מול סכום הביקורת מ-GitHub. כדי להימנע ממראות, הקלידו `direct` או פרוקסי משלכם בשדה הפרוקסי בעמוד העדכון.

## מצב הפרויקט

גרסה 0.04, בפיתוח. יירוט WinDivert, הרחבת המערכת ל-macOS ותמיכה בכמה כרטיסי רשת לא אומתו על חומרה אמיתית. תרגומים מלבד סינית, אנגלית ויפנית נוצרו במכונה ולא הוגהו.

## תיעוד

[מפתח](../INDEX.md) · [הורדה והתקנה](../INSTALL.md) · [מנועים וניתוב](../ENGINES_AND_ROUTING.md) · [עמוד הכללים](../RULES_PAGE.md) · [פורטי פרוקסי](../PROXY_PORTS.md) · [כלים](../QUICK_TOOLS.md) · [ארכיטקטורה](../ARCHITECTURE.md) · [בנייה ובדיקות](../TESTING.md)

מסמכי הפרויקט כתובים בעיקר בסינית.

## תרומה לפרויקט

לפני commit קראו את [כללי הפיתוח](../../CLAUDE.md) והריצו:

<div dir="ltr">

```bash
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace --all-targets
```

</div>

<div dir="ltr">

```text
crates/proxyfilter-core     תצורה, מנוע כללים, פורמטים, סטטיסטיקה
crates/proxyfilter-engine   האזנה, העברה ומנועים לכל מערכת
crates/proxyfilter          ממשק, CLI, שירות
```

</div>

## קרדיטים ורישיון

המנועים השקופים נבנו בהשראת [ProxyBridge](https://github.com/InterceptSuite/ProxyBridge), והעיצוב בהשראת [Argus](https://github.com/Ray-lea/Argus).

רישיון [MIT](../../LICENSE).

</div>
