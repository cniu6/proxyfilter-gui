; ProxyFilterGUI per-user installer (NSIS 3, Modern UI 2).
;
; Build through installer\build.ps1, which reads both version formats from Cargo.toml.
;
; The installer asks for no administrator rights: everything goes under the
; current user (%LOCALAPPDATA%\Programs, HKCU, the user's Start Menu). Starting
; with Windows is an HKCU Run entry that passes --minimized, the same value the
; Settings page toggles, so the two stay in sync.

Unicode true
ManifestDPIAware true
SetCompressor /SOLID lzma
; Every run verifies the installer's own checksum, and "force" keeps /NCRC from
; skipping it: a truncated or damaged download stops with NSIS's built-in
; "integrity check has failed" message (English only). This detects accidental
; damage, not tampering; releases list SHA-256 values for that.
CRCCheck force

!ifndef VERSION
  !error "Pass VERSION from the workspace manifest"
!endif
!ifndef NUMERIC_VERSION
  !error "Pass NUMERIC_VERSION from the workspace manifest"
!endif
; x64 or arm64. The arm64 installer refuses other machines; the x64 one also
; runs on Windows 11 on Arm through emulation.
!ifndef ARCH
  !define ARCH "x64"
!endif
!if "${ARCH}" != "x64"
!if "${ARCH}" != "arm64"
  !error "ARCH must be x64 or arm64"
!endif
!endif
!ifndef EXE_PATH
  !error "Pass EXE_PATH from installer\build.ps1"
!endif
!ifndef OUT_FILE
  !define OUT_FILE "..\dist\ProxyFilterGUI-${VERSION}-windows-${ARCH}-setup.exe"
!endif

!define APP_NAME "ProxyFilterGUI"
!define APP_EXE "proxyfilter.exe"
!define RUN_KEY "Software\Microsoft\Windows\CurrentVersion\Run"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP_NAME}"
!define APP_KEY "Software\${APP_NAME}"
; The window needs IDWriteFactory5 and icuuc.dll: Windows 10 1703 (build 15063).
!define MIN_BUILD 15063

Name "${APP_NAME}"
OutFile "${OUT_FILE}"
InstallDir "$LOCALAPPDATA\Programs\${APP_NAME}"
InstallDirRegKey HKCU "${APP_KEY}" "InstallDir"
RequestExecutionLevel user
BrandingText "${APP_NAME} ${VERSION}"

VIProductVersion "${NUMERIC_VERSION}.0"
VIAddVersionKey "ProductName" "${APP_NAME}"
VIAddVersionKey "LegalCopyright" "Copyright (c) ProxyFilterGUI Contributors"
VIAddVersionKey "FileDescription" "${APP_NAME} Setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"

!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "nsDialogs.nsh"
!include "FileFunc.nsh"
!include "x64.nsh"
!include "WinVer.nsh"

!define MUI_ABORTWARNING
!define MUI_ICON "..\crates\proxyfilter\resources\icons\icon.ico"
!define MUI_UNICON "..\crates\proxyfilter\resources\icons\icon.ico"

; The first run asks for a language, preselecting the Windows one. The choice is
; remembered for upgrades and used by the uninstaller.
!define MUI_LANGDLL_ALLLANGUAGES
!define MUI_LANGDLL_REGISTRY_ROOT "HKCU"
!define MUI_LANGDLL_REGISTRY_KEY "${APP_KEY}"
!define MUI_LANGDLL_REGISTRY_VALUENAME "InstallerLanguage"

!insertmacro MUI_PAGE_WELCOME
; The MIT permission notice accompanies every copy of the software.
!insertmacro MUI_PAGE_LICENSE "..\LICENSE"
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\${APP_EXE}"
!define MUI_FINISHPAGE_RUN_TEXT "$(RUN_NOW)"
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

; The first language is the fallback; MUI picks the user's language when it is listed.
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "SimpChinese"
!insertmacro MUI_LANGUAGE "TradChinese"
!insertmacro MUI_LANGUAGE "Japanese"
!insertmacro MUI_LANGUAGE "Spanish"
!insertmacro MUI_LANGUAGE "German"
!insertmacro MUI_LANGUAGE "Korean"
!insertmacro MUI_LANGUAGE "French"
!insertmacro MUI_LANGUAGE "Russian"
!insertmacro MUI_LANGUAGE "Turkish"
!insertmacro MUI_LANGUAGE "PortugueseBR"
!insertmacro MUI_LANGUAGE "Hebrew"
!insertmacro MUI_LANGUAGE "Ukrainian"
!insertmacro MUI_LANGUAGE "Arabic"
!insertmacro MUI_RESERVEFILE_LANGDLL

LangString SEC_CORE ${LANG_ENGLISH} "ProxyFilterGUI (required)"
LangString SEC_CORE ${LANG_SIMPCHINESE} "ProxyFilterGUI（必需）"
LangString SEC_CORE ${LANG_TRADCHINESE} "ProxyFilterGUI（必選）"
LangString SEC_CORE ${LANG_JAPANESE} "ProxyFilterGUI（必須）"
LangString SEC_CORE ${LANG_SPANISH} "ProxyFilterGUI (obligatorio)"
LangString SEC_CORE ${LANG_GERMAN} "ProxyFilterGUI (erforderlich)"
LangString SEC_CORE ${LANG_KOREAN} "ProxyFilterGUI(필수)"
LangString SEC_CORE ${LANG_FRENCH} "ProxyFilterGUI (obligatoire)"
LangString SEC_CORE ${LANG_RUSSIAN} "ProxyFilterGUI (обязательно)"
LangString SEC_CORE ${LANG_TURKISH} "ProxyFilterGUI (gerekli)"
LangString SEC_CORE ${LANG_PORTUGUESEBR} "ProxyFilterGUI (obrigatório)"
LangString SEC_CORE ${LANG_HEBREW} "ProxyFilterGUI (חובה)"
LangString SEC_CORE ${LANG_UKRAINIAN} "ProxyFilterGUI (обов’язково)"
LangString SEC_CORE ${LANG_ARABIC} "ProxyFilterGUI (مطلوب)"
LangString SEC_DESKTOP ${LANG_ENGLISH} "Desktop shortcut"
LangString SEC_DESKTOP ${LANG_SIMPCHINESE} "桌面快捷方式"
LangString SEC_DESKTOP ${LANG_TRADCHINESE} "桌面捷徑"
LangString SEC_DESKTOP ${LANG_JAPANESE} "デスクトップショートカット"
LangString SEC_DESKTOP ${LANG_SPANISH} "Acceso directo en el escritorio"
LangString SEC_DESKTOP ${LANG_GERMAN} "Desktopverknüpfung"
LangString SEC_DESKTOP ${LANG_KOREAN} "바탕 화면 바로 가기"
LangString SEC_DESKTOP ${LANG_FRENCH} "Raccourci sur le bureau"
LangString SEC_DESKTOP ${LANG_RUSSIAN} "Ярлык на рабочем столе"
LangString SEC_DESKTOP ${LANG_TURKISH} "Masaüstü kısayolu"
LangString SEC_DESKTOP ${LANG_PORTUGUESEBR} "Atalho na área de trabalho"
LangString SEC_DESKTOP ${LANG_HEBREW} "קיצור דרך בשולחן העבודה"
LangString SEC_DESKTOP ${LANG_UKRAINIAN} "Ярлик на робочому столі"
LangString SEC_DESKTOP ${LANG_ARABIC} "اختصار على سطح المكتب"
LangString SEC_START ${LANG_ENGLISH} "Start menu shortcut"
LangString SEC_START ${LANG_SIMPCHINESE} "开始菜单快捷方式"
LangString SEC_START ${LANG_TRADCHINESE} "開始功能表捷徑"
LangString SEC_START ${LANG_JAPANESE} "スタートメニューショートカット"
LangString SEC_START ${LANG_SPANISH} "Acceso directo en el menú Inicio"
LangString SEC_START ${LANG_GERMAN} "Verknüpfung im Startmenü"
LangString SEC_START ${LANG_KOREAN} "시작 메뉴 바로 가기"
LangString SEC_START ${LANG_FRENCH} "Raccourci dans le menu Démarrer"
LangString SEC_START ${LANG_RUSSIAN} "Ярлык в меню «Пуск»"
LangString SEC_START ${LANG_TURKISH} "Başlat menüsü kısayolu"
LangString SEC_START ${LANG_PORTUGUESEBR} "Atalho no menu Iniciar"
LangString SEC_START ${LANG_HEBREW} "קיצור דרך בתפריט התחל"
LangString SEC_START ${LANG_UKRAINIAN} "Ярлик у меню «Пуск»"
LangString SEC_START ${LANG_ARABIC} "اختصار في قائمة ابدأ"
LangString SEC_AUTORUN ${LANG_ENGLISH} "Start with Windows (minimized)"
LangString SEC_AUTORUN ${LANG_SIMPCHINESE} "开机自动启动（最小化）"
LangString SEC_AUTORUN ${LANG_TRADCHINESE} "隨 Windows 自動啟動（最小化）"
LangString SEC_AUTORUN ${LANG_JAPANESE} "Windows 起動時に自動開始（最小化）"
LangString SEC_AUTORUN ${LANG_SPANISH} "Iniciar con Windows (minimizado)"
LangString SEC_AUTORUN ${LANG_GERMAN} "Mit Windows starten (minimiert)"
LangString SEC_AUTORUN ${LANG_KOREAN} "Windows 시작 시 실행(최소화)"
LangString SEC_AUTORUN ${LANG_FRENCH} "Lancer avec Windows (réduit)"
LangString SEC_AUTORUN ${LANG_RUSSIAN} "Запуск вместе с Windows (свёрнуто)"
LangString SEC_AUTORUN ${LANG_TURKISH} "Windows ile başlat (simge durumunda)"
LangString SEC_AUTORUN ${LANG_PORTUGUESEBR} "Iniciar com o Windows (minimizado)"
LangString SEC_AUTORUN ${LANG_HEBREW} "הפעלה עם Windows (ממוזער)"
LangString SEC_AUTORUN ${LANG_UKRAINIAN} "Запуск разом із Windows (згорнуто)"
LangString SEC_AUTORUN ${LANG_ARABIC} "التشغيل مع Windows (مصغّرًا)"
LangString DESC_CORE ${LANG_ENGLISH} "The application. Settings and logs stay in %LOCALAPPDATA%\ProxyFilterGUI."
LangString DESC_CORE ${LANG_SIMPCHINESE} "应用程序本体。设置与日志保存在 %LOCALAPPDATA%\ProxyFilterGUI。"
LangString DESC_CORE ${LANG_TRADCHINESE} "應用程式本體。設定與記錄儲存在 %LOCALAPPDATA%\ProxyFilterGUI。"
LangString DESC_CORE ${LANG_JAPANESE} "アプリケーション本体です。設定とログは %LOCALAPPDATA%\ProxyFilterGUI に保存されます。"
LangString DESC_CORE ${LANG_SPANISH} "La aplicación. La configuración y los registros se guardan en %LOCALAPPDATA%\ProxyFilterGUI."
LangString DESC_CORE ${LANG_GERMAN} "Die Anwendung. Einstellungen und Protokolle bleiben in %LOCALAPPDATA%\ProxyFilterGUI."
LangString DESC_CORE ${LANG_KOREAN} "애플리케이션 본체입니다. 설정과 로그는 %LOCALAPPDATA%\ProxyFilterGUI에 보관됩니다."
LangString DESC_CORE ${LANG_FRENCH} "L’application. Les réglages et les journaux restent dans %LOCALAPPDATA%\ProxyFilterGUI."
LangString DESC_CORE ${LANG_RUSSIAN} "Само приложение. Настройки и журналы хранятся в %LOCALAPPDATA%\ProxyFilterGUI."
LangString DESC_CORE ${LANG_TURKISH} "Uygulamanın kendisi. Ayarlar ve günlükler %LOCALAPPDATA%\ProxyFilterGUI içinde kalır."
LangString DESC_CORE ${LANG_PORTUGUESEBR} "O aplicativo. As configurações e os registros ficam em %LOCALAPPDATA%\ProxyFilterGUI."
LangString DESC_CORE ${LANG_HEBREW} "היישום עצמו. ההגדרות והיומנים נשמרים ב-%LOCALAPPDATA%\ProxyFilterGUI."
LangString DESC_CORE ${LANG_UKRAINIAN} "Сам застосунок. Налаштування та журнали зберігаються в %LOCALAPPDATA%\ProxyFilterGUI."
LangString DESC_CORE ${LANG_ARABIC} "التطبيق نفسه. تبقى الإعدادات والسجلات في %LOCALAPPDATA%\ProxyFilterGUI."
LangString DESC_DESKTOP ${LANG_ENGLISH} "Create a shortcut on the desktop."
LangString DESC_DESKTOP ${LANG_SIMPCHINESE} "在桌面创建快捷方式。"
LangString DESC_DESKTOP ${LANG_TRADCHINESE} "在桌面建立捷徑。"
LangString DESC_DESKTOP ${LANG_JAPANESE} "デスクトップにショートカットを作成します。"
LangString DESC_DESKTOP ${LANG_SPANISH} "Crear un acceso directo en el escritorio."
LangString DESC_DESKTOP ${LANG_GERMAN} "Eine Verknüpfung auf dem Desktop anlegen."
LangString DESC_DESKTOP ${LANG_KOREAN} "바탕 화면에 바로 가기를 만듭니다."
LangString DESC_DESKTOP ${LANG_FRENCH} "Créer un raccourci sur le bureau."
LangString DESC_DESKTOP ${LANG_RUSSIAN} "Создать ярлык на рабочем столе."
LangString DESC_DESKTOP ${LANG_TURKISH} "Masaüstünde bir kısayol oluştur."
LangString DESC_DESKTOP ${LANG_PORTUGUESEBR} "Criar um atalho na área de trabalho."
LangString DESC_DESKTOP ${LANG_HEBREW} "יצירת קיצור דרך בשולחן העבודה."
LangString DESC_DESKTOP ${LANG_UKRAINIAN} "Створити ярлик на робочому столі."
LangString DESC_DESKTOP ${LANG_ARABIC} "إنشاء اختصار على سطح المكتب."
LangString DESC_START ${LANG_ENGLISH} "Create a shortcut in the Start menu."
LangString DESC_START ${LANG_SIMPCHINESE} "在开始菜单创建快捷方式。"
LangString DESC_START ${LANG_TRADCHINESE} "在開始功能表建立捷徑。"
LangString DESC_START ${LANG_JAPANESE} "スタートメニューにショートカットを作成します。"
LangString DESC_START ${LANG_SPANISH} "Crear un acceso directo en el menú Inicio."
LangString DESC_START ${LANG_GERMAN} "Eine Verknüpfung im Startmenü anlegen."
LangString DESC_START ${LANG_KOREAN} "시작 메뉴에 바로 가기를 만듭니다."
LangString DESC_START ${LANG_FRENCH} "Créer un raccourci dans le menu Démarrer."
LangString DESC_START ${LANG_RUSSIAN} "Создать ярлык в меню «Пуск»."
LangString DESC_START ${LANG_TURKISH} "Başlat menüsünde bir kısayol oluştur."
LangString DESC_START ${LANG_PORTUGUESEBR} "Criar um atalho no menu Iniciar."
LangString DESC_START ${LANG_HEBREW} "יצירת קיצור דרך בתפריט התחל."
LangString DESC_START ${LANG_UKRAINIAN} "Створити ярлик у меню «Пуск»."
LangString DESC_START ${LANG_ARABIC} "إنشاء اختصار في قائمة ابدأ."
LangString DESC_AUTORUN ${LANG_ENGLISH} "Launch minimized when you sign in. You can change this later in Settings."
LangString DESC_AUTORUN ${LANG_SIMPCHINESE} "登录 Windows 后自动以最小化方式启动，之后可在设置中修改。"
LangString DESC_AUTORUN ${LANG_TRADCHINESE} "登入 Windows 後自動以最小化方式啟動，之後可在「設定」中變更。"
LangString DESC_AUTORUN ${LANG_JAPANESE} "サインイン時に最小化状態で自動起動します（設定で後から変更できます）。"
LangString DESC_AUTORUN ${LANG_SPANISH} "Se inicia minimizada al iniciar sesión. Puedes cambiarlo después en Ajustes."
LangString DESC_AUTORUN ${LANG_GERMAN} "Startet bei der Anmeldung minimiert. Später in den Einstellungen änderbar."
LangString DESC_AUTORUN ${LANG_KOREAN} "로그인하면 최소화된 상태로 실행됩니다. 나중에 설정에서 바꿀 수 있습니다."
LangString DESC_AUTORUN ${LANG_FRENCH} "Se lance réduite à l’ouverture de session. Modifiable ensuite dans les Paramètres."
LangString DESC_AUTORUN ${LANG_RUSSIAN} "Запускается свёрнутым при входе в систему. Позже это можно изменить в настройках."
LangString DESC_AUTORUN ${LANG_TURKISH} "Oturum açtığınızda simge durumunda başlar. Sonradan Ayarlar’dan değiştirebilirsiniz."
LangString DESC_AUTORUN ${LANG_PORTUGUESEBR} "Abre minimizado quando você entra. Depois é possível mudar nas Configurações."
LangString DESC_AUTORUN ${LANG_HEBREW} "מופעל ממוזער בעת הכניסה למערכת. אפשר לשנות זאת בהמשך בהגדרות."
LangString DESC_AUTORUN ${LANG_UKRAINIAN} "Запускається згорнутим після входу в систему. Пізніше це можна змінити в налаштуваннях."
LangString DESC_AUTORUN ${LANG_ARABIC} "يبدأ مصغّرًا عند تسجيل الدخول. يمكنك تغيير ذلك لاحقًا من الإعدادات."
LangString RUN_NOW ${LANG_ENGLISH} "Run ProxyFilterGUI now"
LangString RUN_NOW ${LANG_SIMPCHINESE} "立即运行 ProxyFilterGUI"
LangString RUN_NOW ${LANG_TRADCHINESE} "立即執行 ProxyFilterGUI"
LangString RUN_NOW ${LANG_JAPANESE} "ProxyFilterGUI を今すぐ起動"
LangString RUN_NOW ${LANG_SPANISH} "Ejecutar ProxyFilterGUI ahora"
LangString RUN_NOW ${LANG_GERMAN} "ProxyFilterGUI jetzt starten"
LangString RUN_NOW ${LANG_KOREAN} "지금 ProxyFilterGUI 실행"
LangString RUN_NOW ${LANG_FRENCH} "Lancer ProxyFilterGUI maintenant"
LangString RUN_NOW ${LANG_RUSSIAN} "Запустить ProxyFilterGUI сейчас"
LangString RUN_NOW ${LANG_TURKISH} "ProxyFilterGUI’yi şimdi çalıştır"
LangString RUN_NOW ${LANG_PORTUGUESEBR} "Executar o ProxyFilterGUI agora"
LangString RUN_NOW ${LANG_HEBREW} "הפעלת ProxyFilterGUI כעת"
LangString RUN_NOW ${LANG_UKRAINIAN} "Запустити ProxyFilterGUI зараз"
LangString RUN_NOW ${LANG_ARABIC} "تشغيل ProxyFilterGUI الآن"
LangString RUNNING ${LANG_ENGLISH} "ProxyFilterGUI is running. Close it, then try again."
LangString RUNNING ${LANG_SIMPCHINESE} "ProxyFilterGUI 正在运行，请先退出后重试。"
LangString RUNNING ${LANG_TRADCHINESE} "ProxyFilterGUI 正在執行中，請先結束後重試。"
LangString RUNNING ${LANG_JAPANESE} "ProxyFilterGUI は現在実行中です。終了してから再試行してください。"
LangString RUNNING ${LANG_SPANISH} "ProxyFilterGUI se está ejecutando. Ciérralo e inténtalo de nuevo."
LangString RUNNING ${LANG_GERMAN} "ProxyFilterGUI läuft. Bitte beenden und erneut versuchen."
LangString RUNNING ${LANG_KOREAN} "ProxyFilterGUI가 실행 중입니다. 종료한 뒤 다시 시도하세요."
LangString RUNNING ${LANG_FRENCH} "ProxyFilterGUI est en cours d’exécution. Fermez-le puis réessayez."
LangString RUNNING ${LANG_RUSSIAN} "ProxyFilterGUI запущен. Закройте его и повторите попытку."
LangString RUNNING ${LANG_TURKISH} "ProxyFilterGUI çalışıyor. Kapatıp yeniden deneyin."
LangString RUNNING ${LANG_PORTUGUESEBR} "O ProxyFilterGUI está em execução. Feche-o e tente de novo."
LangString RUNNING ${LANG_HEBREW} "ProxyFilterGUI פועל. סגרו אותו ונסו שוב."
LangString RUNNING ${LANG_UKRAINIAN} "ProxyFilterGUI працює. Закрийте його та спробуйте ще раз."
LangString RUNNING ${LANG_ARABIC} "ProxyFilterGUI قيد التشغيل. أغلقه ثم أعد المحاولة."
LangString WRONG_ARCH ${LANG_ENGLISH} "This installer is for Windows on Arm (ARM64). Use the x64 installer on this computer."
LangString WRONG_ARCH ${LANG_SIMPCHINESE} "此安装程序仅适用于 Windows on Arm（ARM64）。这台电脑请使用 x64 安装程序。"
LangString WRONG_ARCH ${LANG_TRADCHINESE} "此安裝程式僅適用於 Windows on Arm（ARM64）。這台電腦請使用 x64 安裝程式。"
LangString WRONG_ARCH ${LANG_JAPANESE} "このインストーラーは Windows on Arm（ARM64）専用です。このコンピューターでは x64 版のインストーラーを使ってください。"
LangString WRONG_ARCH ${LANG_SPANISH} "Este instalador es para Windows en Arm (ARM64). En este equipo usa el instalador x64."
LangString WRONG_ARCH ${LANG_GERMAN} "Dieses Installationsprogramm ist für Windows on Arm (ARM64). Verwenden Sie auf diesem Computer das x64-Installationsprogramm."
LangString WRONG_ARCH ${LANG_KOREAN} "이 설치 프로그램은 Windows on Arm(ARM64)용입니다. 이 컴퓨터에서는 x64 설치 프로그램을 사용하세요."
LangString WRONG_ARCH ${LANG_FRENCH} "Ce programme d’installation est destiné à Windows on Arm (ARM64). Sur cet ordinateur, utilisez la version x64."
LangString WRONG_ARCH ${LANG_RUSSIAN} "Этот установщик предназначен для Windows on Arm (ARM64). На этом компьютере используйте установщик x64."
LangString WRONG_ARCH ${LANG_TURKISH} "Bu yükleyici Arm üzerinde Windows (ARM64) içindir. Bu bilgisayarda x64 yükleyiciyi kullanın."
LangString WRONG_ARCH ${LANG_PORTUGUESEBR} "Este instalador é para Windows on Arm (ARM64). Neste computador, use o instalador x64."
LangString WRONG_ARCH ${LANG_HEBREW} "תוכנית התקנה זו מיועדת ל-Windows on Arm (ARM64). במחשב זה השתמשו בתוכנית ההתקנה x64."
LangString WRONG_ARCH ${LANG_UKRAINIAN} "Цей інсталятор призначений для Windows on Arm (ARM64). На цьому комп’ютері скористайтеся інсталятором x64."
LangString WRONG_ARCH ${LANG_ARABIC} "هذا المثبّت مخصص لنظام Windows on Arm (ARM64). استخدم مثبّت x64 على هذا الكمبيوتر."
LangString KEEP_DATA ${LANG_ENGLISH} "Also delete settings and diagnostic logs in %LOCALAPPDATA%\ProxyFilterGUI?"
LangString KEEP_DATA ${LANG_SIMPCHINESE} "是否同时删除 %LOCALAPPDATA%\ProxyFilterGUI 中的设置与诊断日志？"
LangString KEEP_DATA ${LANG_TRADCHINESE} "是否一併刪除 %LOCALAPPDATA%\ProxyFilterGUI 中的設定與診斷記錄？"
LangString KEEP_DATA ${LANG_JAPANESE} "%LOCALAPPDATA%\ProxyFilterGUI 内の設定と診断ログも削除しますか？"
LangString KEEP_DATA ${LANG_SPANISH} "¿Eliminar también la configuración y los registros de diagnóstico de %LOCALAPPDATA%\ProxyFilterGUI?"
LangString KEEP_DATA ${LANG_GERMAN} "Auch Einstellungen und Diagnoseprotokolle in %LOCALAPPDATA%\ProxyFilterGUI löschen?"
LangString KEEP_DATA ${LANG_KOREAN} "%LOCALAPPDATA%\ProxyFilterGUI의 설정과 진단 로그도 삭제할까요?"
LangString KEEP_DATA ${LANG_FRENCH} "Supprimer aussi les réglages et les journaux de diagnostic dans %LOCALAPPDATA%\ProxyFilterGUI ?"
LangString KEEP_DATA ${LANG_RUSSIAN} "Также удалить настройки и журналы диагностики из %LOCALAPPDATA%\ProxyFilterGUI?"
LangString KEEP_DATA ${LANG_TURKISH} "%LOCALAPPDATA%\ProxyFilterGUI içindeki ayarlar ve tanılama günlükleri de silinsin mi?"
LangString KEEP_DATA ${LANG_PORTUGUESEBR} "Excluir também as configurações e os registros de diagnóstico em %LOCALAPPDATA%\ProxyFilterGUI?"
LangString KEEP_DATA ${LANG_HEBREW} "למחוק גם את ההגדרות ויומני האבחון ב-%LOCALAPPDATA%\ProxyFilterGUI?"
LangString KEEP_DATA ${LANG_UKRAINIAN} "Також видалити налаштування та журнали діагностики з %LOCALAPPDATA%\ProxyFilterGUI?"
LangString KEEP_DATA ${LANG_ARABIC} "هل تريد أيضًا حذف الإعدادات وسجلات التشخيص من %LOCALAPPDATA%\ProxyFilterGUI؟"

LangString OLD_WINDOWS ${LANG_ENGLISH} "ProxyFilterGUI needs Windows 10 version 1703 or later. On Windows 7 or 8.1, use the command-line portable package (its name contains windows7), which has no window."
LangString OLD_WINDOWS ${LANG_SIMPCHINESE} "ProxyFilterGUI 需要 Windows 10 1703 或更高版本。Windows 7、8.1 请使用命令行便携版（文件名含 windows7），它没有图形界面。"
LangString OLD_WINDOWS ${LANG_TRADCHINESE} "ProxyFilterGUI 需要 Windows 10 1703 或更新版本。Windows 7、8.1 請使用命令列可攜版（檔名含 windows7），它沒有圖形介面。"
LangString OLD_WINDOWS ${LANG_JAPANESE} "ProxyFilterGUI には Windows 10 バージョン 1703 以降が必要です。Windows 7 / 8.1 では、コマンドライン版のポータブルパッケージ（ファイル名に windows7 を含むもの）を使ってください。画面はありません。"
LangString OLD_WINDOWS ${LANG_SPANISH} "ProxyFilterGUI necesita Windows 10 versión 1703 o posterior. En Windows 7 u 8.1 usa el paquete portátil de línea de comandos (su nombre contiene windows7), que no tiene ventana."
LangString OLD_WINDOWS ${LANG_GERMAN} "ProxyFilterGUI benötigt Windows 10 Version 1703 oder neuer. Unter Windows 7 oder 8.1 verwenden Sie das portable Befehlszeilenpaket (Dateiname enthält windows7); es hat kein Fenster."
LangString OLD_WINDOWS ${LANG_KOREAN} "ProxyFilterGUI에는 Windows 10 버전 1703 이상이 필요합니다. Windows 7 또는 8.1에서는 명령줄 휴대용 패키지(파일 이름에 windows7 포함)를 사용하세요. 창은 없습니다."
LangString OLD_WINDOWS ${LANG_FRENCH} "ProxyFilterGUI nécessite Windows 10 version 1703 ou ultérieure. Sous Windows 7 ou 8.1, utilisez le paquet portable en ligne de commande (son nom contient windows7), sans fenêtre."
LangString OLD_WINDOWS ${LANG_RUSSIAN} "Для ProxyFilterGUI нужна Windows 10 версии 1703 или новее. В Windows 7 и 8.1 используйте портативный пакет командной строки (в имени есть windows7), у него нет окна."
LangString OLD_WINDOWS ${LANG_TURKISH} "ProxyFilterGUI için Windows 10 sürüm 1703 veya üzeri gerekir. Windows 7 veya 8.1’de komut satırı taşınabilir paketini (adında windows7 geçer) kullanın; penceresi yoktur."
LangString OLD_WINDOWS ${LANG_PORTUGUESEBR} "O ProxyFilterGUI exige o Windows 10 versão 1703 ou posterior. No Windows 7 ou 8.1, use o pacote portátil de linha de comando (o nome contém windows7), que não tem janela."
LangString OLD_WINDOWS ${LANG_HEBREW} "ProxyFilterGUI דורש את Windows 10 בגרסה 1703 ומעלה. ב-Windows 7 או 8.1 השתמשו בחבילה הניידת לשורת הפקודה (בשמה מופיע windows7), ללא חלון."
LangString OLD_WINDOWS ${LANG_UKRAINIAN} "Для ProxyFilterGUI потрібна Windows 10 версії 1703 або новішої. У Windows 7 та 8.1 скористайтеся портативним пакетом командного рядка (у назві є windows7), він не має вікна."
LangString OLD_WINDOWS ${LANG_ARABIC} "يتطلب ProxyFilterGUI نظام Windows 10 الإصدار 1703 أو أحدث. على Windows 7 أو 8.1 استخدم الحزمة المحمولة لسطر الأوامر (يتضمن اسمها windows7)، وهي بلا نافذة."
LangString NEED_64BIT ${LANG_ENGLISH} "This computer runs 32-bit Windows, which cannot run the ProxyFilterGUI window. Use the 32-bit command-line portable package (its name contains windows7-x86)."
LangString NEED_64BIT ${LANG_SIMPCHINESE} "这台电脑是 32 位 Windows，无法运行 ProxyFilterGUI 图形界面。请使用 32 位命令行便携版（文件名含 windows7-x86）。"
LangString NEED_64BIT ${LANG_TRADCHINESE} "這台電腦是 32 位元 Windows，無法執行 ProxyFilterGUI 圖形介面。請使用 32 位元命令列可攜版（檔名含 windows7-x86）。"
LangString NEED_64BIT ${LANG_JAPANESE} "このコンピューターは 32 ビット版 Windows のため、ProxyFilterGUI の画面は動作しません。32 ビットのコマンドライン版ポータブルパッケージ（ファイル名に windows7-x86 を含むもの）を使ってください。"
LangString NEED_64BIT ${LANG_SPANISH} "Este equipo usa Windows de 32 bits, que no puede ejecutar la ventana de ProxyFilterGUI. Usa el paquete portátil de línea de comandos de 32 bits (su nombre contiene windows7-x86)."
LangString NEED_64BIT ${LANG_GERMAN} "Auf diesem Computer läuft 32-Bit-Windows; das Fenster von ProxyFilterGUI funktioniert darauf nicht. Verwenden Sie das portable 32-Bit-Befehlszeilenpaket (Dateiname enthält windows7-x86)."
LangString NEED_64BIT ${LANG_KOREAN} "이 컴퓨터는 32비트 Windows이므로 ProxyFilterGUI 창을 실행할 수 없습니다. 32비트 명령줄 휴대용 패키지(파일 이름에 windows7-x86 포함)를 사용하세요."
LangString NEED_64BIT ${LANG_FRENCH} "Cet ordinateur utilise Windows 32 bits, qui ne peut pas exécuter la fenêtre de ProxyFilterGUI. Utilisez le paquet portable 32 bits en ligne de commande (son nom contient windows7-x86)."
LangString NEED_64BIT ${LANG_RUSSIAN} "На этом компьютере 32-разрядная Windows, окно ProxyFilterGUI на ней не работает. Используйте 32-разрядный портативный пакет командной строки (в имени есть windows7-x86)."
LangString NEED_64BIT ${LANG_TURKISH} "Bu bilgisayarda 32 bit Windows çalışıyor; ProxyFilterGUI penceresi bunda çalışmaz. 32 bit komut satırı taşınabilir paketini (adında windows7-x86 geçer) kullanın."
LangString NEED_64BIT ${LANG_PORTUGUESEBR} "Este computador usa Windows de 32 bits, que não executa a janela do ProxyFilterGUI. Use o pacote portátil de linha de comando de 32 bits (o nome contém windows7-x86)."
LangString NEED_64BIT ${LANG_HEBREW} "במחשב זה פועלת Windows 32 סיביות, שאינה יכולה להפעיל את החלון של ProxyFilterGUI. השתמשו בחבילה הניידת לשורת הפקודה ב-32 סיביות (בשמה מופיע windows7-x86)."
LangString NEED_64BIT ${LANG_UKRAINIAN} "На цьому комп’ютері 32-розрядна Windows, вікно ProxyFilterGUI на ній не працює. Скористайтеся 32-розрядним портативним пакетом командного рядка (у назві є windows7-x86)."
LangString NEED_64BIT ${LANG_ARABIC} "يعمل هذا الكمبيوتر بنظام Windows 32 بت، ولا يمكنه تشغيل نافذة ProxyFilterGUI. استخدم حزمة سطر الأوامر المحمولة 32 بت (يتضمن اسمها windows7-x86)."
LangString ARM_NEEDS_11 ${LANG_ENGLISH} "Windows 10 on Arm cannot run x64 programs. Use the ARM64 installer on this computer."
LangString ARM_NEEDS_11 ${LANG_SIMPCHINESE} "Windows 10 on Arm 无法运行 x64 程序。这台电脑请使用 ARM64 安装程序。"
LangString ARM_NEEDS_11 ${LANG_TRADCHINESE} "Windows 10 on Arm 無法執行 x64 程式。這台電腦請使用 ARM64 安裝程式。"
LangString ARM_NEEDS_11 ${LANG_JAPANESE} "Windows 10 on Arm では x64 プログラムを実行できません。このコンピューターでは ARM64 版のインストーラーを使ってください。"
LangString ARM_NEEDS_11 ${LANG_SPANISH} "Windows 10 en Arm no puede ejecutar programas x64. En este equipo usa el instalador ARM64."
LangString ARM_NEEDS_11 ${LANG_GERMAN} "Windows 10 on Arm kann keine x64-Programme ausführen. Verwenden Sie auf diesem Computer das ARM64-Installationsprogramm."
LangString ARM_NEEDS_11 ${LANG_KOREAN} "Windows 10 on Arm에서는 x64 프로그램을 실행할 수 없습니다. 이 컴퓨터에서는 ARM64 설치 프로그램을 사용하세요."
LangString ARM_NEEDS_11 ${LANG_FRENCH} "Windows 10 on Arm ne peut pas exécuter les programmes x64. Sur cet ordinateur, utilisez le programme d’installation ARM64."
LangString ARM_NEEDS_11 ${LANG_RUSSIAN} "Windows 10 on Arm не запускает программы x64. На этом компьютере используйте установщик ARM64."
LangString ARM_NEEDS_11 ${LANG_TURKISH} "Arm üzerinde Windows 10, x64 programlarını çalıştıramaz. Bu bilgisayarda ARM64 yükleyiciyi kullanın."
LangString ARM_NEEDS_11 ${LANG_PORTUGUESEBR} "O Windows 10 on Arm não executa programas x64. Neste computador, use o instalador ARM64."
LangString ARM_NEEDS_11 ${LANG_HEBREW} "Windows 10 on Arm אינה יכולה להריץ תוכניות x64. במחשב זה השתמשו בתוכנית ההתקנה ARM64."
LangString ARM_NEEDS_11 ${LANG_UKRAINIAN} "Windows 10 on Arm не запускає програми x64. На цьому комп’ютері скористайтеся інсталятором ARM64."
LangString ARM_NEEDS_11 ${LANG_ARABIC} "لا يمكن لنظام Windows 10 on Arm تشغيل برامج x64. استخدم مثبّت ARM64 على هذا الكمبيوتر."
LangString STRICT_ON ${LANG_ENGLISH} "Strict mode is still on, so uninstalling would leave this computer offline. Turn it off and run the uninstaller again."
LangString STRICT_ON ${LANG_SIMPCHINESE} "严格模式仍在开启，此时卸载会让电脑一直断网。请先关闭严格模式再卸载。"
LangString STRICT_ON ${LANG_TRADCHINESE} "嚴格模式仍在開啟，此時解除安裝會讓電腦一直無法連網。請先關閉嚴格模式再解除安裝。"
LangString STRICT_ON ${LANG_JAPANESE} "厳格モードがまだオンです。このままアンインストールすると、このコンピューターはネットワークに接続できないままになります。オフにしてから、もう一度アンインストールしてください。"
LangString STRICT_ON ${LANG_SPANISH} "El modo estricto sigue activado; si desinstalas ahora, este equipo se quedará sin conexión. Desactívalo y vuelve a ejecutar el desinstalador."
LangString STRICT_ON ${LANG_GERMAN} "Der strikte Modus ist noch aktiv; eine Deinstallation würde diesen Computer offline lassen. Schalten Sie ihn aus und starten Sie die Deinstallation erneut."
LangString STRICT_ON ${LANG_KOREAN} "엄격 모드가 아직 켜져 있어 지금 제거하면 이 컴퓨터의 네트워크가 끊긴 상태로 남습니다. 끈 다음 제거 프로그램을 다시 실행하세요."
LangString STRICT_ON ${LANG_FRENCH} "Le mode strict est encore actif : désinstaller maintenant laisserait cet ordinateur hors ligne. Désactivez-le puis relancez la désinstallation."
LangString STRICT_ON ${LANG_RUSSIAN} "Строгий режим всё ещё включён: после удаления компьютер останется без сети. Отключите его и запустите удаление снова."
LangString STRICT_ON ${LANG_TURKISH} "Katı mod hâlâ açık; şimdi kaldırmak bu bilgisayarı çevrimdışı bırakır. Kapatıp kaldırıcıyı yeniden çalıştırın."
LangString STRICT_ON ${LANG_PORTUGUESEBR} "O modo estrito ainda está ativado; desinstalar agora deixaria este computador sem conexão. Desative-o e execute o desinstalador de novo."
LangString STRICT_ON ${LANG_HEBREW} "המצב המחמיר עדיין פעיל, ולכן הסרה עכשיו תשאיר את המחשב ללא רשת. כבו אותו והפעילו שוב את תוכנית ההסרה."
LangString STRICT_ON ${LANG_UKRAINIAN} "Суворий режим досі ввімкнено: після видалення комп’ютер залишиться без мережі. Вимкніть його та запустіть видалення ще раз."
LangString STRICT_ON ${LANG_ARABIC} "ما زال الوضع الصارم مفعّلًا، وإلغاء التثبيت الآن سيترك هذا الكمبيوتر بلا اتصال. أوقفه ثم شغّل أداة إلغاء التثبيت مرة أخرى."

; Refuse to replace or remove a running copy rather than killing a live proxy.
!macro RefuseIfRunning
  nsExec::ExecToStack 'cmd /c tasklist /FI "IMAGENAME eq ${APP_EXE}" /NH | find /I "${APP_EXE}"'
  Pop $0
  Pop $1
  ${If} $0 == 0
    MessageBox MB_OK|MB_ICONEXCLAMATION "$(RUNNING)" /SD IDOK
    Abort
  ${EndIf}
!macroend

; Stop with a reason instead of installing a program that cannot start. NSIS has
; already picked the Windows display language, so these need no language dialog.
!macro Refuse MESSAGE
  MessageBox MB_OK|MB_ICONSTOP "${MESSAGE}" /SD IDOK
  SetErrorLevel 2
  Quit
!macroend

Function .onInit
  ${IfNot} ${AtLeastBuild} ${MIN_BUILD}
    !insertmacro Refuse "$(OLD_WINDOWS)"
  ${EndIf}
!if "${ARCH}" == "arm64"
  ${IfNot} ${IsNativeARM64}
    !insertmacro Refuse "$(WRONG_ARCH)"
  ${EndIf}
!else
  ${IfNot} ${RunningX64}
    !insertmacro Refuse "$(NEED_64BIT)"
  ${EndIf}
  ; x64 emulation on Arm arrived with Windows 11 (build 22000).
  ${If} ${IsNativeARM64}
  ${AndIfNot} ${AtLeastBuild} 22000
    !insertmacro Refuse "$(ARM_NEEDS_11)"
  ${EndIf}
!endif
  !insertmacro MUI_LANGDLL_DISPLAY
  ; A confirmed update starts the wizard and then shuts down gracefully. Never kill the listener.
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/WAITPID=" $1
  ${IfNot} ${Errors}
    System::Call 'kernel32::OpenProcess(i 0x00100000, i 0, i r1) p.r2'
    ${If} $2 != 0
      System::Call 'kernel32::WaitForSingleObject(p r2, i 30000)'
      System::Call 'kernel32::CloseHandle(p r2)'
    ${EndIf}
  ${EndIf}
  !insertmacro RefuseIfRunning
FunctionEnd

Function un.onInit
  !insertmacro MUI_UNGETLANGUAGE
  ; Stop the background service before checking for running proxyfilter.exe
  ; instances so the service (same executable image) does not block uninstall.
  nsExec::ExecToStack '"$SYSDIR\sc.exe" stop ProxyFilterService'
  Pop $0
  Pop $1
  ${If} $0 == 0
    Sleep 1000
  ${EndIf}
  !insertmacro RefuseIfRunning
FunctionEnd

Section "$(SEC_CORE)" SecCore
  SectionIn RO
  SetOutPath "$INSTDIR"
  File "/oname=${APP_EXE}" "${EXE_PATH}"
  File "..\agent-readme.md"
  File "/oname=LICENSE.txt" "..\LICENSE"
; x64 embeds its verified drivers in the executable, so only their licenses
; ship. WinDivert has no ARM64 build: arm64 ships Wintun beside the app.
!ifdef DRIVER_LICENSES
  File "${DRIVER_LICENSES}\Wintun-LICENSE.txt"
!if "${ARCH}" == "x64"
  File "${DRIVER_LICENSES}\WinDivert-LICENSE.txt"
!else
  SetOutPath "$INSTDIR\drivers\arm64"
  File "${DRIVER_LICENSES}\wintun.dll"
  SetOutPath "$INSTDIR"
!endif
!endif
  WriteUninstaller "$INSTDIR\Uninstall.exe"

  WriteRegStr HKCU "${APP_KEY}" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${APP_NAME}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "ProxyFilterGUI Contributors"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\${APP_EXE}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
SectionEnd

Section "$(SEC_START)" SecStart
  CreateShortcut "$SMPROGRAMS\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}"
SectionEnd

Section /o "$(SEC_DESKTOP)" SecDesktop
  CreateShortcut "$DESKTOP\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}"
SectionEnd

Section /o "$(SEC_AUTORUN)" SecAutorun
  WriteRegStr HKCU "${RUN_KEY}" "${APP_NAME}" '"$INSTDIR\${APP_EXE}" --minimized'
SectionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${SecCore} "$(DESC_CORE)"
  !insertmacro MUI_DESCRIPTION_TEXT ${SecStart} "$(DESC_START)"
  !insertmacro MUI_DESCRIPTION_TEXT ${SecDesktop} "$(DESC_DESKTOP)"
  !insertmacro MUI_DESCRIPTION_TEXT ${SecAutorun} "$(DESC_AUTORUN)"
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Section "Uninstall"
  ; Strict mode filters outlive the program; remove them before it is gone.
  ReadEnvStr $0 "ProgramData"
  ${If} ${FileExists} "$0\ProxyFilterGUI\strict-mode.on"
    ExecShellWait "runas" "$INSTDIR\${APP_EXE}" "--strict-off"
    ${If} ${FileExists} "$0\ProxyFilterGUI\strict-mode.on"
      MessageBox MB_OK|MB_ICONSTOP "$(STRICT_ON)" /SD IDOK
      Abort
    ${EndIf}
  ${EndIf}
  ; Best-effort service cleanup when an elevated uninstall removes an installed service.
  nsExec::ExecToStack '"$SYSDIR\sc.exe" stop ProxyFilterService'
  Pop $0
  Pop $1
  nsExec::ExecToStack '"$SYSDIR\sc.exe" delete ProxyFilterService'
  Pop $0
  Pop $1
  Delete "$INSTDIR\${APP_EXE}"
  Delete "$INSTDIR\drivers\amd64\wintun.dll"
  Delete "$INSTDIR\drivers\amd64\WinDivert.dll"
  Delete "$INSTDIR\drivers\amd64\WinDivert64.sys"
  RMDir "$INSTDIR\drivers\amd64"
  Delete "$INSTDIR\drivers\arm64\wintun.dll"
  RMDir "$INSTDIR\drivers\arm64"
  RMDir "$INSTDIR\drivers"
  Delete "$INSTDIR\agent-readme.md"
  Delete "$INSTDIR\Wintun-LICENSE.txt"
  Delete "$INSTDIR\WinDivert-LICENSE.txt"
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\${APP_NAME}.lnk"
  Delete "$DESKTOP\${APP_NAME}.lnk"
  DeleteRegValue HKCU "${RUN_KEY}" "${APP_NAME}"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
  DeleteRegKey HKCU "${APP_KEY}"

  ; User data survives by default; a silent uninstall never deletes it.
  ${IfNot} ${Silent}
    MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "$(KEEP_DATA)" IDNO keep
    RMDir /r "$LOCALAPPDATA\ProxyFilterGUI"
    keep:
  ${EndIf}
SectionEnd
