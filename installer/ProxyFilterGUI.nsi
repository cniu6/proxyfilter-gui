; ProxyFilterGUI per-user installer (NSIS 3, Modern UI 2).
;
; One installer for every Windows computer: it detects the system and installs the
; program that runs there. installer/build-setup.sh makes the release file with all
; four payloads; installer\build.ps1 makes a one-architecture installer for local use.
; Payload defines, each a directory whose whole content is installed:
;   GUI_X64, GUI_ARM64  the graphical app (Windows 10 1803 or later)
;   CLI_X64, CLI_X86    the version whose window is a Chrome or Edge window
;                       (Windows 7, 8, 8.1, older Windows 10)
; installer\build-win7-setup.sh makes the other installers: WIN7_BROWSER=x86 or
; x64 carries that one CLI payload with a browser in its browser\ folder, and
; installs it whatever the Windows version.
;
; Run over an installed copy, it asks only whether to upgrade or uninstall and
; reuses the folder and shortcuts chosen before. The program's own updater
; passes /UPDATE: no questions, and the program is opened again at the end.
;
; The installer asks for no administrator rights: everything goes under the
; current user (%LOCALAPPDATA%\Programs, HKCU, the user's Start Menu). Installing
; over an earlier version removes that version's program files first and keeps
; the user's data. Starting
; with Windows is set up by the program itself (Settings); uninstalling removes
; what it wrote.

Unicode true
ManifestDPIAware true
SetCompressor /SOLID lzma
; The four programs each embed the same web page (about 8 MB). The default 8 MB
; window cannot see the previous copy; 64 MB stores it once.
SetCompressorDictSize 64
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
!ifndef WIN7_BROWSER
!ifndef GUI_X64
!ifndef GUI_ARM64
  !error "Pass at least GUI_X64 or GUI_ARM64"
!endif
!endif
!endif
!ifndef OUT_FILE
  !error "Pass OUT_FILE"
!endif

!define APP_NAME "ProxyFilterGUI"
!define APP_EXE "proxyfilter.exe"
!define RUN_KEY "Software\Microsoft\Windows\CurrentVersion\Run"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP_NAME}"
!define SERVICE_KEY "SYSTEM\CurrentControlSet\Services\ProxyFilterService"
!define APP_KEY "Software\${APP_NAME}"
; The window needs IDXGIFactory6: Windows 10 1803 (build 17134).
!define GUI_MIN_BUILD 17134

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
!include "Sections.nsh"

; "gui-x64", "gui-arm64", "cli-x64" or "cli-x86", chosen in .onInit.
Var Payload
Var IsCli
; An installed copy was found, and its version.
Var Existing
Var ExistingVersion
Var MaintKeep
Var MaintRemove
; Started by the program to update itself, and what to bring back.
Var IsUpdate
Var UpdateAdmin
Var UpdateEngine
Var UpdateDataDir

!define MUI_ABORTWARNING
!define MUI_CUSTOMFUNCTION_ABORT RelaunchOnAbort
!define MUI_WELCOMEFINISHPAGE_BITMAP "welcome.bmp"
!define MUI_ICON "..\crates\proxyfilter\resources\icons\icon.ico"
!define MUI_UNICON "..\crates\proxyfilter\resources\icons\icon.ico"

; The first run asks for a language, preselecting the Windows one, and asks in
; that language. The choice is remembered for upgrades and used by the uninstaller.
!define MUI_LANGDLL_ALLLANGUAGES
Var LangTitle
Var LangInfo
!define MUI_LANGDLL_WINDOWTITLE "$LangTitle"
!define MUI_LANGDLL_INFO "$LangInfo"
!define LANGDLL_TITLE_TRADCHINESE "安裝語言"
!define LANGDLL_INFO_TRADCHINESE "請選擇語言："
!define MUI_CUSTOMFUNCTION_GUIINIT OldWindowsNotice
!define MUI_LANGDLL_REGISTRY_ROOT "HKCU"
!define MUI_LANGDLL_REGISTRY_KEY "${APP_KEY}"
!define MUI_LANGDLL_REGISTRY_VALUENAME "InstallerLanguage"

; Over an installed copy there is one question, and none of the first-time pages.
Page custom MaintenancePage MaintenanceLeave
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipWhenInstalled
!insertmacro MUI_PAGE_WELCOME
; The MIT permission notice accompanies every copy of the software.
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipWhenInstalled
!insertmacro MUI_PAGE_LICENSE "..\LICENSE"
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipWhenInstalled
!insertmacro MUI_PAGE_COMPONENTS
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipWhenInstalled
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipInUpdate
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_FUNCTION LaunchApp
!define MUI_FINISHPAGE_RUN_TEXT "$(RUN_NOW)"
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
; Whether settings and logs go too is a box on this page, off by default.
!insertmacro MUI_UNPAGE_COMPONENTS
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

; The default dialog font draws Chinese, Japanese and Korean as jagged bitmaps.
SetFont /LANG=${LANG_ENGLISH} "Segoe UI" 9
SetFont /LANG=${LANG_SIMPCHINESE} "Microsoft YaHei" 9
SetFont /LANG=${LANG_TRADCHINESE} "Microsoft JhengHei" 9
SetFont /LANG=${LANG_JAPANESE} "Meiryo UI" 9
SetFont /LANG=${LANG_SPANISH} "Segoe UI" 9
SetFont /LANG=${LANG_GERMAN} "Segoe UI" 9
SetFont /LANG=${LANG_KOREAN} "Malgun Gothic" 9
SetFont /LANG=${LANG_FRENCH} "Segoe UI" 9
SetFont /LANG=${LANG_RUSSIAN} "Segoe UI" 9
SetFont /LANG=${LANG_TURKISH} "Segoe UI" 9
SetFont /LANG=${LANG_PORTUGUESEBR} "Segoe UI" 9
SetFont /LANG=${LANG_HEBREW} "Segoe UI" 9
SetFont /LANG=${LANG_UKRAINIAN} "Segoe UI" 9
SetFont /LANG=${LANG_ARABIC} "Segoe UI" 9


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

LangString CLOSE_RUNNING ${LANG_ENGLISH} "ProxyFilterGUI is running. Choose OK to close it and continue. Proxy settings are restored first."
LangString CLOSE_RUNNING ${LANG_SIMPCHINESE} "ProxyFilterGUI 正在运行。点“确定”自动关闭它并继续（会先还原代理设置）。"
LangString CLOSE_RUNNING ${LANG_TRADCHINESE} "ProxyFilterGUI 正在執行中。按「確定」自動結束它並繼續（會先還原代理設定）。"
LangString CLOSE_RUNNING ${LANG_JAPANESE} "ProxyFilterGUI は実行中です。「OK」を押すと終了して続行します（先にプロキシ設定を元に戻します）。"
LangString CLOSE_RUNNING ${LANG_SPANISH} "ProxyFilterGUI se está ejecutando. Pulsa Aceptar para cerrarlo y continuar. Antes se restaura la configuración del proxy."
LangString CLOSE_RUNNING ${LANG_GERMAN} "ProxyFilterGUI läuft. Mit OK wird es beendet und es geht weiter. Vorher werden die Proxyeinstellungen wiederhergestellt."
LangString CLOSE_RUNNING ${LANG_KOREAN} "ProxyFilterGUI가 실행 중입니다. 확인을 누르면 종료하고 계속합니다(먼저 프록시 설정을 복원합니다)."
LangString CLOSE_RUNNING ${LANG_FRENCH} "ProxyFilterGUI est en cours d’exécution. Cliquez sur OK pour le fermer et continuer. Les réglages du proxy sont d’abord rétablis."
LangString CLOSE_RUNNING ${LANG_RUSSIAN} "ProxyFilterGUI запущен. Нажмите «ОК», чтобы закрыть его и продолжить. Сначала будут восстановлены настройки прокси."
LangString CLOSE_RUNNING ${LANG_TURKISH} "ProxyFilterGUI çalışıyor. Kapatıp devam etmek için Tamam’ı seçin. Önce proxy ayarları geri yüklenir."
LangString CLOSE_RUNNING ${LANG_PORTUGUESEBR} "O ProxyFilterGUI está em execução. Clique em OK para fechá-lo e continuar. Antes, as configurações de proxy são restauradas."
LangString CLOSE_RUNNING ${LANG_HEBREW} "ProxyFilterGUI פועל. לחצו על אישור כדי לסגור אותו ולהמשיך. הגדרות ה-proxy ישוחזרו קודם."
LangString CLOSE_RUNNING ${LANG_UKRAINIAN} "ProxyFilterGUI працює. Натисніть «OK», щоб закрити його й продовжити. Спершу буде відновлено налаштування проксі."
LangString CLOSE_RUNNING ${LANG_ARABIC} "ProxyFilterGUI قيد التشغيل. اضغط موافق لإغلاقه والمتابعة. ستُستعاد إعدادات الوكيل أولاً."

LangString MAINT_TITLE ${LANG_ENGLISH} "Already installed"
LangString MAINT_TITLE ${LANG_SIMPCHINESE} "已经安装过"
LangString MAINT_TITLE ${LANG_TRADCHINESE} "已經安裝過"
LangString MAINT_TITLE ${LANG_JAPANESE} "インストール済み"
LangString MAINT_TITLE ${LANG_SPANISH} "Ya está instalado"
LangString MAINT_TITLE ${LANG_GERMAN} "Bereits installiert"
LangString MAINT_TITLE ${LANG_KOREAN} "이미 설치되어 있음"
LangString MAINT_TITLE ${LANG_FRENCH} "Déjà installé"
LangString MAINT_TITLE ${LANG_RUSSIAN} "Уже установлено"
LangString MAINT_TITLE ${LANG_TURKISH} "Zaten kurulu"
LangString MAINT_TITLE ${LANG_PORTUGUESEBR} "Já instalado"
LangString MAINT_TITLE ${LANG_HEBREW} "כבר מותקן"
LangString MAINT_TITLE ${LANG_UKRAINIAN} "Уже встановлено"
LangString MAINT_TITLE ${LANG_ARABIC} "مثبَّت بالفعل"
LangString MAINT_SUB ${LANG_ENGLISH} "Upgrade it or remove it."
LangString MAINT_SUB ${LANG_SIMPCHINESE} "选择升级或卸载。"
LangString MAINT_SUB ${LANG_TRADCHINESE} "選擇升級或解除安裝。"
LangString MAINT_SUB ${LANG_JAPANESE} "更新またはアンインストールを選びます。"
LangString MAINT_SUB ${LANG_SPANISH} "Actualízalo o desinstálalo."
LangString MAINT_SUB ${LANG_GERMAN} "Aktualisieren oder entfernen."
LangString MAINT_SUB ${LANG_KOREAN} "업그레이드하거나 제거합니다."
LangString MAINT_SUB ${LANG_FRENCH} "Mettre à niveau ou désinstaller."
LangString MAINT_SUB ${LANG_RUSSIAN} "Обновить или удалить."
LangString MAINT_SUB ${LANG_TURKISH} "Yükseltin veya kaldırın."
LangString MAINT_SUB ${LANG_PORTUGUESEBR} "Atualize ou remova."
LangString MAINT_SUB ${LANG_HEBREW} "שדרוג או הסרה."
LangString MAINT_SUB ${LANG_UKRAINIAN} "Оновити або видалити."
LangString MAINT_SUB ${LANG_ARABIC} "الترقية أو الإزالة."
LangString MAINT_FOUND ${LANG_ENGLISH} "ProxyFilterGUI $ExistingVersion is installed in:"
LangString MAINT_FOUND ${LANG_SIMPCHINESE} "已安装 ProxyFilterGUI $ExistingVersion，位置："
LangString MAINT_FOUND ${LANG_TRADCHINESE} "已安裝 ProxyFilterGUI $ExistingVersion，位置："
LangString MAINT_FOUND ${LANG_JAPANESE} "ProxyFilterGUI $ExistingVersion のインストール先："
LangString MAINT_FOUND ${LANG_SPANISH} "ProxyFilterGUI $ExistingVersion está instalado en:"
LangString MAINT_FOUND ${LANG_GERMAN} "ProxyFilterGUI $ExistingVersion ist installiert in:"
LangString MAINT_FOUND ${LANG_KOREAN} "ProxyFilterGUI $ExistingVersion 설치 위치:"
LangString MAINT_FOUND ${LANG_FRENCH} "ProxyFilterGUI $ExistingVersion est installé dans :"
LangString MAINT_FOUND ${LANG_RUSSIAN} "ProxyFilterGUI $ExistingVersion установлен в:"
LangString MAINT_FOUND ${LANG_TURKISH} "ProxyFilterGUI $ExistingVersion şu konuma kurulu:"
LangString MAINT_FOUND ${LANG_PORTUGUESEBR} "O ProxyFilterGUI $ExistingVersion está instalado em:"
LangString MAINT_FOUND ${LANG_HEBREW} "ProxyFilterGUI $ExistingVersion מותקן ב:"
LangString MAINT_FOUND ${LANG_UKRAINIAN} "ProxyFilterGUI $ExistingVersion встановлено в:"
LangString MAINT_FOUND ${LANG_ARABIC} "ProxyFilterGUI $ExistingVersion مثبَّت في:"
LangString MAINT_UPGRADE ${LANG_ENGLISH} "Upgrade to ${VERSION}, keeping the folder and shortcuts"
LangString MAINT_UPGRADE ${LANG_SIMPCHINESE} "升级到 ${VERSION}（沿用原来的位置和快捷方式）"
LangString MAINT_UPGRADE ${LANG_TRADCHINESE} "升級到 ${VERSION}（沿用原來的位置和捷徑）"
LangString MAINT_UPGRADE ${LANG_JAPANESE} "${VERSION} に更新（場所とショートカットはそのまま）"
LangString MAINT_UPGRADE ${LANG_SPANISH} "Actualizar a ${VERSION} con la misma carpeta y accesos directos"
LangString MAINT_UPGRADE ${LANG_GERMAN} "Auf ${VERSION} aktualisieren, Ordner und Verknüpfungen bleiben"
LangString MAINT_UPGRADE ${LANG_KOREAN} "${VERSION}(으)로 업그레이드(위치와 바로 가기 유지)"
LangString MAINT_UPGRADE ${LANG_FRENCH} "Passer à la version ${VERSION} sans changer de dossier ni de raccourcis"
LangString MAINT_UPGRADE ${LANG_RUSSIAN} "Обновить до ${VERSION}, сохранив папку и ярлыки"
LangString MAINT_UPGRADE ${LANG_TURKISH} "${VERSION} sürümüne yükselt (klasör ve kısayollar aynı kalır)"
LangString MAINT_UPGRADE ${LANG_PORTUGUESEBR} "Atualizar para ${VERSION}, mantendo a pasta e os atalhos"
LangString MAINT_UPGRADE ${LANG_HEBREW} "שדרוג ל-${VERSION} באותה תיקייה ועם אותם קיצורי דרך"
LangString MAINT_UPGRADE ${LANG_UKRAINIAN} "Оновити до ${VERSION}, зберігши теку та ярлики"
LangString MAINT_UPGRADE ${LANG_ARABIC} "الترقية إلى ${VERSION} مع إبقاء المجلد والاختصارات"
LangString MAINT_REPAIR ${LANG_ENGLISH} "Install ${VERSION} again over this copy"
LangString MAINT_REPAIR ${LANG_SIMPCHINESE} "重新安装当前版本 ${VERSION}"
LangString MAINT_REPAIR ${LANG_TRADCHINESE} "重新安裝目前版本 ${VERSION}"
LangString MAINT_REPAIR ${LANG_JAPANESE} "${VERSION} を上書きして再インストール"
LangString MAINT_REPAIR ${LANG_SPANISH} "Volver a instalar ${VERSION} sobre esta copia"
LangString MAINT_REPAIR ${LANG_GERMAN} "${VERSION} erneut darüber installieren"
LangString MAINT_REPAIR ${LANG_KOREAN} "${VERSION}을(를) 다시 설치"
LangString MAINT_REPAIR ${LANG_FRENCH} "Réinstaller la version ${VERSION}"
LangString MAINT_REPAIR ${LANG_RUSSIAN} "Переустановить ${VERSION} поверх этой копии"
LangString MAINT_REPAIR ${LANG_TURKISH} "${VERSION} sürümünü yeniden kur"
LangString MAINT_REPAIR ${LANG_PORTUGUESEBR} "Reinstalar a versão ${VERSION}"
LangString MAINT_REPAIR ${LANG_HEBREW} "התקנה מחדש של ${VERSION}"
LangString MAINT_REPAIR ${LANG_UKRAINIAN} "Перевстановити ${VERSION} поверх цієї копії"
LangString MAINT_REPAIR ${LANG_ARABIC} "إعادة تثبيت ${VERSION}"
LangString MAINT_REMOVE ${LANG_ENGLISH} "Uninstall"
LangString MAINT_REMOVE ${LANG_SIMPCHINESE} "卸载"
LangString MAINT_REMOVE ${LANG_TRADCHINESE} "解除安裝"
LangString MAINT_REMOVE ${LANG_JAPANESE} "アンインストール"
LangString MAINT_REMOVE ${LANG_SPANISH} "Desinstalar"
LangString MAINT_REMOVE ${LANG_GERMAN} "Deinstallieren"
LangString MAINT_REMOVE ${LANG_KOREAN} "제거"
LangString MAINT_REMOVE ${LANG_FRENCH} "Désinstaller"
LangString MAINT_REMOVE ${LANG_RUSSIAN} "Удалить"
LangString MAINT_REMOVE ${LANG_TURKISH} "Kaldır"
LangString MAINT_REMOVE ${LANG_PORTUGUESEBR} "Desinstalar"
LangString MAINT_REMOVE ${LANG_HEBREW} "הסרה"
LangString MAINT_REMOVE ${LANG_UKRAINIAN} "Видалити"
LangString MAINT_REMOVE ${LANG_ARABIC} "إلغاء التثبيت"
LangString UN_PROGRAM ${LANG_ENGLISH} "ProxyFilterGUI (the program)"
LangString UN_PROGRAM ${LANG_SIMPCHINESE} "ProxyFilterGUI 程序"
LangString UN_PROGRAM ${LANG_TRADCHINESE} "ProxyFilterGUI 程式"
LangString UN_PROGRAM ${LANG_JAPANESE} "ProxyFilterGUI 本体"
LangString UN_PROGRAM ${LANG_SPANISH} "El programa ProxyFilterGUI"
LangString UN_PROGRAM ${LANG_GERMAN} "Das Programm ProxyFilterGUI"
LangString UN_PROGRAM ${LANG_KOREAN} "ProxyFilterGUI 프로그램"
LangString UN_PROGRAM ${LANG_FRENCH} "Le programme ProxyFilterGUI"
LangString UN_PROGRAM ${LANG_RUSSIAN} "Программа ProxyFilterGUI"
LangString UN_PROGRAM ${LANG_TURKISH} "ProxyFilterGUI programı"
LangString UN_PROGRAM ${LANG_PORTUGUESEBR} "O programa ProxyFilterGUI"
LangString UN_PROGRAM ${LANG_HEBREW} "התוכנה ProxyFilterGUI"
LangString UN_PROGRAM ${LANG_UKRAINIAN} "Програма ProxyFilterGUI"
LangString UN_PROGRAM ${LANG_ARABIC} "برنامج ProxyFilterGUI"
LangString UN_DATA ${LANG_ENGLISH} "Also delete settings and logs"
LangString UN_DATA ${LANG_SIMPCHINESE} "同时删除设置和诊断日志"
LangString UN_DATA ${LANG_TRADCHINESE} "一併刪除設定與診斷記錄"
LangString UN_DATA ${LANG_JAPANESE} "設定と診断ログも削除する"
LangString UN_DATA ${LANG_SPANISH} "Eliminar también la configuración y los registros"
LangString UN_DATA ${LANG_GERMAN} "Auch Einstellungen und Protokolle löschen"
LangString UN_DATA ${LANG_KOREAN} "설정과 로그도 삭제"
LangString UN_DATA ${LANG_FRENCH} "Supprimer aussi les réglages et les journaux"
LangString UN_DATA ${LANG_RUSSIAN} "Удалить также настройки и журналы"
LangString UN_DATA ${LANG_TURKISH} "Ayarları ve günlükleri de sil"
LangString UN_DATA ${LANG_PORTUGUESEBR} "Excluir também configurações e registros"
LangString UN_DATA ${LANG_HEBREW} "מחיקת ההגדרות והיומנים"
LangString UN_DATA ${LANG_UKRAINIAN} "Видалити також налаштування та журнали"
LangString UN_DATA ${LANG_ARABIC} "حذف الإعدادات والسجلات أيضًا"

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
LangString SERVICE_LEFT ${LANG_ENGLISH} "The background service is still installed and would keep running after this. Allow the administrator prompt to remove it, and run the uninstaller again."
LangString NDIS_LEFT ${LANG_ENGLISH} "The WinpkFilter network driver that ProxyFilterGUI installed is still there. You can remove it under Apps & features: Windows Packet Filter."
LangString SERVICE_LEFT ${LANG_SIMPCHINESE} "后台服务还没有移除，继续卸载的话它仍会在后台运行。请重新运行卸载程序，并允许管理员权限提示。"
LangString NDIS_LEFT ${LANG_SIMPCHINESE} "ProxyFilterGUI 装的 WinpkFilter 网络驱动没有卸掉。可以到“应用和功能”里卸载 Windows Packet Filter。"
LangString SERVICE_LEFT ${LANG_TRADCHINESE} "背景服務尚未移除，繼續解除安裝的話它仍會在背景執行。請重新執行解除安裝程式，並允許系統管理員權限提示。"
LangString NDIS_LEFT ${LANG_TRADCHINESE} "ProxyFilterGUI 安裝的 WinpkFilter 網路驅動程式尚未移除。可到「應用程式與功能」解除安裝 Windows Packet Filter。"
LangString SERVICE_LEFT ${LANG_JAPANESE} "バックグラウンドサービスがまだ残っており、このままでは動作し続けます。アンインストーラーをもう一度実行し、管理者権限の確認を許可してください。"
LangString NDIS_LEFT ${LANG_JAPANESE} "ProxyFilterGUI がインストールした WinpkFilter ネットワークドライバーが残っています。「アプリと機能」から Windows Packet Filter を削除できます。"
LangString SERVICE_LEFT ${LANG_SPANISH} "El servicio en segundo plano sigue instalado y continuaría funcionando. Vuelve a ejecutar el desinstalador y acepta la solicitud de administrador."
LangString NDIS_LEFT ${LANG_SPANISH} "El controlador de red WinpkFilter que instaló ProxyFilterGUI sigue instalado. Puedes quitarlo en Aplicaciones y características: Windows Packet Filter."
LangString SERVICE_LEFT ${LANG_GERMAN} "Der Hintergrunddienst ist noch installiert und würde weiterlaufen. Starten Sie die Deinstallation erneut und bestätigen Sie die Administratorabfrage."
LangString NDIS_LEFT ${LANG_GERMAN} "Der von ProxyFilterGUI installierte Netzwerktreiber WinpkFilter ist noch vorhanden. Sie können ihn unter Apps & Features entfernen: Windows Packet Filter."
LangString SERVICE_LEFT ${LANG_KOREAN} "백그라운드 서비스가 아직 설치되어 있어 계속 실행됩니다. 제거 프로그램을 다시 실행하고 관리자 권한 요청을 허용하세요."
LangString NDIS_LEFT ${LANG_KOREAN} "ProxyFilterGUI가 설치한 WinpkFilter 네트워크 드라이버가 남아 있습니다. '앱 및 기능'에서 Windows Packet Filter를 제거할 수 있습니다."
LangString SERVICE_LEFT ${LANG_FRENCH} "Le service d’arrière-plan est toujours installé et continuerait de fonctionner. Relancez la désinstallation et acceptez la demande d’administrateur."
LangString NDIS_LEFT ${LANG_FRENCH} "Le pilote réseau WinpkFilter installé par ProxyFilterGUI est toujours là. Vous pouvez le supprimer dans Applications et fonctionnalités : Windows Packet Filter."
LangString SERVICE_LEFT ${LANG_RUSSIAN} "Фоновая служба всё ещё установлена и продолжит работать. Запустите удаление снова и разрешите запрос прав администратора."
LangString NDIS_LEFT ${LANG_RUSSIAN} "Сетевой драйвер WinpkFilter, установленный ProxyFilterGUI, остался в системе. Его можно удалить в «Приложения и возможности»: Windows Packet Filter."
LangString SERVICE_LEFT ${LANG_TURKISH} "Arka plan hizmeti hâlâ yüklü ve çalışmaya devam eder. Kaldırıcıyı yeniden çalıştırıp yönetici iznini onaylayın."
LangString NDIS_LEFT ${LANG_TURKISH} "ProxyFilterGUI'nin kurduğu WinpkFilter ağ sürücüsü hâlâ duruyor. Uygulamalar ve özellikler bölümünden kaldırabilirsiniz: Windows Packet Filter."
LangString SERVICE_LEFT ${LANG_PORTUGUESEBR} "O serviço em segundo plano ainda está instalado e continuaria em execução. Execute o desinstalador de novo e aceite a solicitação de administrador."
LangString NDIS_LEFT ${LANG_PORTUGUESEBR} "O driver de rede WinpkFilter instalado pelo ProxyFilterGUI continua no sistema. Você pode removê-lo em Aplicativos e recursos: Windows Packet Filter."
LangString SERVICE_LEFT ${LANG_HEBREW} "שירות הרקע עדיין מותקן וימשיך לפעול. הפעילו שוב את תוכנית ההסרה ואשרו את בקשת הרשאות המנהל."
LangString NDIS_LEFT ${LANG_HEBREW} "מנהל התקן הרשת WinpkFilter שהתקינה ProxyFilterGUI עדיין מותקן. אפשר להסיר אותו ב'אפליקציות ותכונות': Windows Packet Filter."
LangString SERVICE_LEFT ${LANG_UKRAINIAN} "Фонова служба досі встановлена й працюватиме далі. Запустіть видалення ще раз і дозвольте запит прав адміністратора."
LangString NDIS_LEFT ${LANG_UKRAINIAN} "Мережевий драйвер WinpkFilter, встановлений ProxyFilterGUI, залишився в системі. Його можна видалити в «Програми та засоби»: Windows Packet Filter."
LangString SERVICE_LEFT ${LANG_ARABIC} "ما زالت خدمة الخلفية مثبّتة وستستمر في العمل. شغّل أداة إلغاء التثبيت مرة أخرى واسمح بطلب صلاحيات المسؤول."
LangString NDIS_LEFT ${LANG_ARABIC} "ما زال برنامج تشغيل الشبكة WinpkFilter الذي ثبّته ProxyFilterGUI موجودًا. يمكنك إزالته من «التطبيقات والميزات»: Windows Packet Filter."

LangString SERVICE_OLD ${LANG_ENGLISH} "The background service still runs the previous version. Run this installer again and allow the administrator prompt, or turn “Start with the computer” off and on again in Settings."
LangString SERVICE_OLD ${LANG_SIMPCHINESE} "后台服务仍在运行旧版本。请重新运行安装程序并允许管理员权限提示，或在设置里把“开机自动启动”关掉再打开。"
LangString SERVICE_OLD ${LANG_TRADCHINESE} "背景服務仍在執行舊版本。請重新執行安裝程式並允許系統管理員權限提示，或在設定中將「開機自動啟動」關閉後再開啟。"
LangString SERVICE_OLD ${LANG_JAPANESE} "バックグラウンドサービスは以前のバージョンのまま動作しています。インストーラーをもう一度実行して管理者権限の確認を許可するか、設定で自動起動を一度オフにしてからオンにしてください。"
LangString SERVICE_OLD ${LANG_SPANISH} "El servicio en segundo plano sigue ejecutando la versión anterior. Vuelve a ejecutar el instalador y acepta la solicitud de administrador, o desactiva y activa el inicio con el equipo en Ajustes."
LangString SERVICE_OLD ${LANG_GERMAN} "Der Hintergrunddienst führt noch die vorherige Version aus. Starten Sie das Setup erneut und bestätigen Sie die Administratorabfrage, oder schalten Sie den Autostart in den Einstellungen aus und wieder ein."
LangString SERVICE_OLD ${LANG_KOREAN} "백그라운드 서비스가 아직 이전 버전으로 실행 중입니다. 설치 프로그램을 다시 실행해 관리자 권한 요청을 허용하거나, 설정에서 자동 시작을 껐다가 다시 켜세요."
LangString SERVICE_OLD ${LANG_FRENCH} "Le service d’arrière-plan exécute encore la version précédente. Relancez l’installation et acceptez la demande d’administrateur, ou désactivez puis réactivez le démarrage automatique dans les réglages."
LangString SERVICE_OLD ${LANG_RUSSIAN} "Фоновая служба всё ещё работает на прежней версии. Запустите установщик снова и разрешите запрос прав администратора или выключите и снова включите автозапуск в настройках."
LangString SERVICE_OLD ${LANG_TURKISH} "Arka plan hizmeti hâlâ önceki sürümü çalıştırıyor. Yükleyiciyi yeniden çalıştırıp yönetici iznini onaylayın veya Ayarlar’da otomatik başlatmayı kapatıp yeniden açın."
LangString SERVICE_OLD ${LANG_PORTUGUESEBR} "O serviço em segundo plano ainda executa a versão anterior. Execute o instalador de novo e aceite a solicitação de administrador, ou desative e reative o início automático nas Configurações."
LangString SERVICE_OLD ${LANG_HEBREW} "שירות הרקע עדיין מריץ את הגרסה הקודמת. הפעילו שוב את תוכנית ההתקנה ואשרו את בקשת הרשאות המנהל, או כבו והפעילו מחדש את ההפעלה האוטומטית בהגדרות."
LangString SERVICE_OLD ${LANG_UKRAINIAN} "Фонова служба досі виконує попередню версію. Запустіть інсталятор ще раз і дозвольте запит прав адміністратора або вимкніть і знову ввімкніть автозапуск у налаштуваннях."
LangString SERVICE_OLD ${LANG_ARABIC} "ما زالت خدمة الخلفية تشغّل الإصدار السابق. شغّل برنامج التثبيت مرة أخرى واسمح بطلب صلاحيات المسؤول، أو أوقف التشغيل التلقائي من الإعدادات ثم أعد تفعيله."

LangString SERVICE_STOP_TIMEOUT ${LANG_ENGLISH} "The background service did not stop in time. Some files could not be replaced until it stops."
LangString SERVICE_STOP_TIMEOUT ${LANG_SIMPCHINESE} "后台服务未能在限定时间内停止，相关文件可能暂时无法替换。"
LangString SERVICE_STOP_TIMEOUT ${LANG_TRADCHINESE} "背景服務未能在限定時間內停止，相關檔案可能暫時無法替換。"
LangString SERVICE_STOP_TIMEOUT ${LANG_JAPANESE} "バックグラウンドサービスが時間内に停止しませんでした。停止するまで一部のファイルを置き換えられない場合があります。"
LangString SERVICE_STOP_TIMEOUT ${LANG_SPANISH} "El servicio en segundo plano no se detuvo a tiempo. Algunos archivos podrían no reemplazarse hasta que se detenga."
LangString SERVICE_STOP_TIMEOUT ${LANG_GERMAN} "Der Hintergrunddienst wurde nicht rechtzeitig beendet. Einige Dateien können erst danach ersetzt werden."
LangString SERVICE_STOP_TIMEOUT ${LANG_KOREAN} "백그라운드 서비스가 시간 내에 중지되지 않았습니다. 중지되기 전까지 일부 파일을 교체하지 못할 수 있습니다."
LangString SERVICE_STOP_TIMEOUT ${LANG_FRENCH} "Le service d’arrière-plan ne s’est pas arrêté à temps. Certains fichiers risquent de ne pas pouvoir être remplacés."
LangString SERVICE_STOP_TIMEOUT ${LANG_RUSSIAN} "Фоновая служба не остановилась вовремя. Некоторые файлы могут не обновиться, пока она работает."
LangString SERVICE_STOP_TIMEOUT ${LANG_TURKISH} "Arka plan hizmeti zamanında durmadı. Durdurulana kadar bazı dosyalar değiştirilemeyebilir."
LangString SERVICE_STOP_TIMEOUT ${LANG_PORTUGUESEBR} "O serviço em segundo plano não parou a tempo. Alguns arquivos podem não ser substituídos até que ele pare."
LangString SERVICE_STOP_TIMEOUT ${LANG_HEBREW} "שירות הרקע לא נעצר בזמן. ייתכן שחלק מהקבצים לא יוחלפו עד שייעצר."
LangString SERVICE_STOP_TIMEOUT ${LANG_UKRAINIAN} "Фонова служба не зупинилася вчасно. Деякі файли можуть не оновитися, доки вона працює."
LangString SERVICE_STOP_TIMEOUT ${LANG_ARABIC} "لم تتوقف خدمة الخلفية في الوقت المحدد. قد يتعذّر استبدال بعض الملفات حتى تتوقف."

LangString SERVICE_START_FAILED ${LANG_ENGLISH} "The background service could not be restarted after installation. You can restart it in Services or turn “Start with the computer” off and on again in Settings."
LangString SERVICE_START_FAILED ${LANG_SIMPCHINESE} "安装完成后未能重新启动后台服务。请在“服务”中手动启动，或在设置里把“开机自动启动”关掉再打开。"
LangString SERVICE_START_FAILED ${LANG_TRADCHINESE} "安裝完成後未能重新啟動背景服務。請在「服務」中手動啟動，或在設定中將「開機自動啟動」關閉後再開啟。"
LangString SERVICE_START_FAILED ${LANG_JAPANESE} "インストール後にバックグラウンドサービスを再起動できませんでした。「サービス」から手動で起動するか、設定で自動起動を一度オフにしてからオンにしてください。"
LangString SERVICE_START_FAILED ${LANG_SPANISH} "No se pudo reiniciar el servicio en segundo plano tras la instalación. Puedes iniciarlo en Servicios o desactivar y activar el inicio con el equipo en Ajustes."
LangString SERVICE_START_FAILED ${LANG_GERMAN} "Der Hintergrunddienst konnte nach der Installation nicht neu gestartet werden. Starten Sie ihn unter Dienste oder schalten Sie den Autostart in den Einstellungen aus und wieder ein."
LangString SERVICE_START_FAILED ${LANG_KOREAN} "설치 후 백그라운드 서비스를 다시 시작하지 못했습니다. 서비스에서 수동으로 시작하거나 설정에서 자동 시작을 껐다가 다시 켜세요."
LangString SERVICE_START_FAILED ${LANG_FRENCH} "Le service d’arrière-plan n’a pas pu redémarrer après l’installation. Vous pouvez le démarrer dans Services ou désactiver puis réactiver le démarrage automatique dans les réglages."
LangString SERVICE_START_FAILED ${LANG_RUSSIAN} "Не удалось перезапустить фоновую службу после установки. Запустите её в «Службах» или выключите и снова включите автозапуск в настройках."
LangString SERVICE_START_FAILED ${LANG_TURKISH} "Kurulumdan sonra arka plan hizmeti yeniden başlatılamadı. Hizmetler’den başlatabilir veya Ayarlar’da otomatik başlatmayı kapatıp yeniden açabilirsiniz."
LangString SERVICE_START_FAILED ${LANG_PORTUGUESEBR} "Não foi possível reiniciar o serviço em segundo plano após a instalação. Você pode iniciá-lo em Serviços ou desativar e reativar o início automático nas Configurações."
LangString SERVICE_START_FAILED ${LANG_HEBREW} "לא ניתן היה להפעיל מחדש את שירות הרקע לאחר ההתקנה. אפשר להפעיל אותו בשירותים או לכבות ולהפעיל מחדש את ההפעלה האוטומטית בהגדרות."
LangString SERVICE_START_FAILED ${LANG_UKRAINIAN} "Не вдалося перезапустити фонову службу після встановлення. Запустіть її в «Службах» або вимкніть і знову ввімкніть автозапуск у налаштуваннях."
LangString SERVICE_START_FAILED ${LANG_ARABIC} "تعذّرت إعادة تشغيل خدمة الخلفية بعد التثبيت. يمكنك تشغيلها من «الخدمات» أو إيقاف التشغيل التلقائي من الإعدادات ثم إعادة تفعيله."

LangString OLD_WINDOWS ${LANG_ENGLISH} "ProxyFilterGUI needs Windows 7 or later."
LangString OLD_WINDOWS ${LANG_SIMPCHINESE} "ProxyFilterGUI 需要 Windows 7 或更高版本。"
LangString OLD_WINDOWS ${LANG_TRADCHINESE} "ProxyFilterGUI 需要 Windows 7 或更新版本。"
LangString OLD_WINDOWS ${LANG_JAPANESE} "ProxyFilterGUI には Windows 7 以降が必要です。"
LangString OLD_WINDOWS ${LANG_SPANISH} "ProxyFilterGUI necesita Windows 7 o posterior."
LangString OLD_WINDOWS ${LANG_GERMAN} "ProxyFilterGUI benötigt Windows 7 oder neuer."
LangString OLD_WINDOWS ${LANG_KOREAN} "ProxyFilterGUI에는 Windows 7 이상이 필요합니다."
LangString OLD_WINDOWS ${LANG_FRENCH} "ProxyFilterGUI nécessite Windows 7 ou une version ultérieure."
LangString OLD_WINDOWS ${LANG_RUSSIAN} "Для ProxyFilterGUI нужна Windows 7 или новее."
LangString OLD_WINDOWS ${LANG_TURKISH} "ProxyFilterGUI için Windows 7 veya üzeri gerekir."
LangString OLD_WINDOWS ${LANG_PORTUGUESEBR} "O ProxyFilterGUI exige o Windows 7 ou posterior."
LangString OLD_WINDOWS ${LANG_HEBREW} "ProxyFilterGUI דורש את Windows 7 ומעלה."
LangString OLD_WINDOWS ${LANG_UKRAINIAN} "Для ProxyFilterGUI потрібна Windows 7 або новіша."
LangString OLD_WINDOWS ${LANG_ARABIC} "يتطلب ProxyFilterGUI نظام Windows 7 أو أحدث."
LangString CLI_ONLY ${LANG_ENGLISH} "The ProxyFilterGUI window needs Windows 10 version 1803 or later. On this computer the same interface opens in Google Chrome or Microsoft Edge (on Windows 7 and 8, install version 109)."
LangString CLI_ONLY ${LANG_SIMPCHINESE} "ProxyFilterGUI 的原生窗口需要 Windows 10 1803 或更高版本。这台电脑上，同样的界面会在 Google Chrome 或 Microsoft Edge 里打开（Windows 7/8 请装 109 版）。"
LangString CLI_ONLY ${LANG_TRADCHINESE} "ProxyFilterGUI 的原生視窗需要 Windows 10 1803 或更新版本。這台電腦上，同樣的介面會在 Google Chrome 或 Microsoft Edge 中開啟（Windows 7/8 請安裝 109 版）。"
LangString CLI_ONLY ${LANG_JAPANESE} "ProxyFilterGUI のウィンドウには Windows 10 バージョン 1803 以降が必要です。このコンピューターでは、同じ画面が Google Chrome または Microsoft Edge で開きます（Windows 7/8 はバージョン 109 をインストールしてください）。"
LangString CLI_ONLY ${LANG_SPANISH} "La ventana de ProxyFilterGUI necesita Windows 10 versión 1803 o posterior. En este equipo la misma interfaz se abre en Google Chrome o Microsoft Edge (en Windows 7 y 8, instale la versión 109)."
LangString CLI_ONLY ${LANG_GERMAN} "Das Fenster von ProxyFilterGUI benötigt Windows 10 Version 1803 oder neuer. Auf diesem Computer öffnet sich dieselbe Oberfläche in Google Chrome oder Microsoft Edge (unter Windows 7 und 8 Version 109 installieren)."
LangString CLI_ONLY ${LANG_KOREAN} "ProxyFilterGUI 창에는 Windows 10 버전 1803 이상이 필요합니다. 이 컴퓨터에서는 같은 화면이 Google Chrome 또는 Microsoft Edge에서 열립니다(Windows 7/8에는 109 버전을 설치하세요)."
LangString CLI_ONLY ${LANG_FRENCH} "La fenêtre de ProxyFilterGUI nécessite Windows 10 version 1803 ou ultérieure. Sur cet ordinateur, la même interface s’ouvre dans Google Chrome ou Microsoft Edge (sous Windows 7 et 8, installez la version 109)."
LangString CLI_ONLY ${LANG_RUSSIAN} "Окну ProxyFilterGUI нужна Windows 10 версии 1803 или новее. На этом компьютере тот же интерфейс открывается в Google Chrome или Microsoft Edge (в Windows 7 и 8 установите версию 109)."
LangString CLI_ONLY ${LANG_TURKISH} "ProxyFilterGUI penceresi için Windows 10 sürüm 1803 veya üzeri gerekir. Bu bilgisayarda aynı arayüz Google Chrome ya da Microsoft Edge içinde açılır (Windows 7 ve 8’de 109 sürümünü kurun)."
LangString CLI_ONLY ${LANG_PORTUGUESEBR} "A janela do ProxyFilterGUI exige o Windows 10 versão 1803 ou posterior. Neste computador a mesma interface abre no Google Chrome ou no Microsoft Edge (no Windows 7 e 8, instale a versão 109)."
LangString CLI_ONLY ${LANG_HEBREW} "החלון של ProxyFilterGUI דורש את Windows 10 בגרסה 1803 ומעלה. במחשב זה אותו ממשק נפתח ב-Google Chrome או ב-Microsoft Edge (ב-Windows 7 ו-8 התקינו את גרסה 109)."
LangString CLI_ONLY ${LANG_UKRAINIAN} "Вікну ProxyFilterGUI потрібна Windows 10 версії 1803 або новішої. На цьому комп’ютері той самий інтерфейс відкривається в Google Chrome або Microsoft Edge (у Windows 7 і 8 установіть версію 109)."
LangString CLI_ONLY ${LANG_ARABIC} "تتطلب نافذة ProxyFilterGUI نظام Windows 10 الإصدار 1803 أو أحدث. على هذا الكمبيوتر تُفتح الواجهة نفسها في Google Chrome أو Microsoft Edge (على Windows 7 و8 ثبّت الإصدار 109)."
LangString NOT_INCLUDED ${LANG_ENGLISH} "This installer has no build for this computer. Download the full Windows installer from the release page."
LangString NOT_INCLUDED ${LANG_SIMPCHINESE} "这个安装包不含适合本机的程序。请到发布页下载完整的 Windows 安装包。"
LangString NOT_INCLUDED ${LANG_TRADCHINESE} "這個安裝包不含適合本機的程式。請到發布頁下載完整的 Windows 安裝程式。"
LangString NOT_INCLUDED ${LANG_JAPANESE} "このインストーラーには、このコンピューター向けのプログラムが含まれていません。リリースページから完全版の Windows インストーラーを入手してください。"
LangString NOT_INCLUDED ${LANG_SPANISH} "Este instalador no incluye una versión para este equipo. Descarga el instalador completo de Windows desde la página de versiones."
LangString NOT_INCLUDED ${LANG_GERMAN} "Dieses Installationsprogramm enthält keine Version für diesen Computer. Laden Sie das vollständige Windows-Installationsprogramm von der Release-Seite herunter."
LangString NOT_INCLUDED ${LANG_KOREAN} "이 설치 프로그램에는 이 컴퓨터용 프로그램이 없습니다. 릴리스 페이지에서 전체 Windows 설치 프로그램을 내려받으세요."
LangString NOT_INCLUDED ${LANG_FRENCH} "Ce programme d’installation ne contient pas de version pour cet ordinateur. Téléchargez le programme d’installation Windows complet sur la page des versions."
LangString NOT_INCLUDED ${LANG_RUSSIAN} "В этом установщике нет сборки для этого компьютера. Скачайте полный установщик для Windows со страницы выпусков."
LangString NOT_INCLUDED ${LANG_TURKISH} "Bu yükleyicide bu bilgisayara uygun bir sürüm yok. Sürüm sayfasından tam Windows yükleyicisini indirin."
LangString NOT_INCLUDED ${LANG_PORTUGUESEBR} "Este instalador não tem uma versão para este computador. Baixe o instalador completo do Windows na página de versões."
LangString NOT_INCLUDED ${LANG_HEBREW} "תוכנית התקנה זו אינה כוללת גרסה למחשב זה. הורידו את תוכנית ההתקנה המלאה ל-Windows מדף הגרסאות."
LangString NOT_INCLUDED ${LANG_UKRAINIAN} "У цьому інсталяторі немає збірки для цього комп’ютера. Завантажте повний інсталятор Windows зі сторінки випусків."
LangString NOT_INCLUDED ${LANG_ARABIC} "لا يحتوي هذا المثبّت على إصدار لهذا الكمبيوتر. نزّل مثبّت Windows الكامل من صفحة الإصدارات."
LangString LANGDLL_TITLE ${LANG_ENGLISH} "Language"
LangString LANGDLL_TITLE ${LANG_SIMPCHINESE} "安装语言"
LangString LANGDLL_TITLE ${LANG_TRADCHINESE} "${LANGDLL_TITLE_TRADCHINESE}"
LangString LANGDLL_TITLE ${LANG_JAPANESE} "言語"
LangString LANGDLL_TITLE ${LANG_SPANISH} "Idioma"
LangString LANGDLL_TITLE ${LANG_GERMAN} "Sprache"
LangString LANGDLL_TITLE ${LANG_KOREAN} "언어"
LangString LANGDLL_TITLE ${LANG_FRENCH} "Langue"
LangString LANGDLL_TITLE ${LANG_RUSSIAN} "Язык"
LangString LANGDLL_TITLE ${LANG_TURKISH} "Dil"
LangString LANGDLL_TITLE ${LANG_PORTUGUESEBR} "Idioma"
LangString LANGDLL_TITLE ${LANG_HEBREW} "שפה"
LangString LANGDLL_TITLE ${LANG_UKRAINIAN} "Мова"
LangString LANGDLL_TITLE ${LANG_ARABIC} "اللغة"
LangString LANGDLL_INFO ${LANG_ENGLISH} "Choose a language:"
LangString LANGDLL_INFO ${LANG_SIMPCHINESE} "请选择语言："
LangString LANGDLL_INFO ${LANG_TRADCHINESE} "${LANGDLL_INFO_TRADCHINESE}"
LangString LANGDLL_INFO ${LANG_JAPANESE} "言語を選んでください："
LangString LANGDLL_INFO ${LANG_SPANISH} "Seleccione un idioma:"
LangString LANGDLL_INFO ${LANG_GERMAN} "Bitte eine Sprache wählen:"
LangString LANGDLL_INFO ${LANG_KOREAN} "언어를 선택하세요:"
LangString LANGDLL_INFO ${LANG_FRENCH} "Choisissez une langue :"
LangString LANGDLL_INFO ${LANG_RUSSIAN} "Выберите язык:"
LangString LANGDLL_INFO ${LANG_TURKISH} "Bir dil seçin:"
LangString LANGDLL_INFO ${LANG_PORTUGUESEBR} "Escolha um idioma:"
LangString LANGDLL_INFO ${LANG_HEBREW} "בחרו שפה:"
LangString LANGDLL_INFO ${LANG_UKRAINIAN} "Виберіть мову:"
LangString LANGDLL_INFO ${LANG_ARABIC} "اختر لغة:"

Var WasServiceRunning

Var QuitHelper
Var WasRunning

; Exit code of the program's --quit-installed: 0 nothing from that file is running,
; anything else it still is. "cannot" when the helper itself did not start.
!macro AskHelper DIR ARGS
  ClearErrors
  ExecWait '"$QuitHelper" --quit-installed "${DIR}\${APP_EXE}" ${ARGS}' $0
  ${If} ${Errors}
    StrCpy $0 "cannot"
  ${EndIf}
!macroend

; The fallback when the helper cannot run: refuse rather than end a live proxy
; blindly. Full System32 paths, so that nothing beside the installer stands in,
; and Session 0 (the boot service's protected copy) does not count.
!macro RefuseIfRunning
  nsExec::ExecToStack '"$SYSDIR\cmd.exe" /d /s /c ""$SYSDIR\tasklist.exe" /FI "IMAGENAME eq ${APP_EXE}" /FI "SESSION ne 0" /NH | "$SYSDIR\find.exe" /I "${APP_EXE}""'
  Pop $0
  Pop $1
  ${If} $0 == 0
    MessageBox MB_OK|MB_ICONEXCLAMATION "$(RUNNING)" /SD IDOK
    Abort
  ${EndIf}
!macroend

; Close the copy running from DIR before its files are replaced or removed. The
; program does the closing, so that it restores system settings on the way out.
; A silent run closes it too, but never raises an administrator prompt.
!macro CloseRunning DIR
  !insertmacro AskHelper "${DIR}" "--check"
  ${If} $0 == "cannot"
    !insertmacro RefuseIfRunning
  ${ElseIf} $0 != 0
    MessageBox MB_OKCANCEL|MB_ICONEXCLAMATION "$(CLOSE_RUNNING)" /SD IDOK IDOK +2
    Abort
    StrCpy $WasRunning 1
    !insertmacro AskHelper "${DIR}" ""
    ${If} $0 != 0
    ${AndIfNot} ${Silent}
      ; A copy run as administrator only listens to another one.
      ExecShellWait "runas" "$QuitHelper" '--quit-installed "${DIR}\${APP_EXE}"'
      !insertmacro AskHelper "${DIR}" "--check"
    ${EndIf}
    ${If} $0 != 0
      MessageBox MB_OK|MB_ICONEXCLAMATION "$(RUNNING)" /SD IDOK
      Abort
    ${EndIf}
  ${EndIf}
!macroend

; Stop ProxyFilterService when elevated and wait up to 10s for STOPPED so
; in-place Program Files binaries and protected copies unlock before file edits.
!macro StopServiceAndWait OUT_STOPPED
  StrCpy ${OUT_STOPPED} 0
  nsExec::ExecToStack '"$SYSDIR\sc.exe" stop ProxyFilterService'
  Pop $0
  Pop $1
  ${If} $0 == 0
    StrCpy ${OUT_STOPPED} 1
    StrCpy $2 0
    StrCpy $3 0
    ${DoWhile} $2 < 20
      Sleep 500
      IntOp $2 $2 + 1
      nsExec::ExecToStack '"$SYSDIR\cmd.exe" /d /s /c ""$SYSDIR\sc.exe" query ProxyFilterService | "$SYSDIR\find.exe" "STOPPED""'
      Pop $0
      Pop $1
      ${If} $0 == 0
        StrCpy $3 1
        ${ExitDo}
      ${EndIf}
    ${Loop}
    ${If} $3 == 0
      DetailPrint "ProxyFilterService did not report STOPPED within 10 seconds."
      ${IfNot} ${Silent}
        MessageBox MB_OK|MB_ICONEXCLAMATION "$(SERVICE_STOP_TIMEOUT)"
      ${EndIf}
    ${EndIf}
  ${EndIf}
!macroend

; 1 while the boot service is registered. One that is only waiting for its last
; handle to close is already marked for deletion and counts as gone.
!macro FindService OUT
  StrCpy ${OUT} 0
  ClearErrors
  ReadRegDWORD $0 HKLM "${SERVICE_KEY}" "Start"
  ${IfNot} ${Errors}
    ReadRegDWORD $0 HKLM "${SERVICE_KEY}" "DeleteFlag"
    ${If} ${Errors}
      StrCpy ${OUT} 1
    ${EndIf}
  ${EndIf}
!macroend

; Stop with a reason instead of installing a program that cannot start. NSIS has
; already picked the Windows display language, so these need no language dialog.
!macro Refuse MESSAGE
  MessageBox MB_OK|MB_ICONSTOP "${MESSAGE}" /SD IDOK
  SetErrorLevel 2
  Quit
!macroend

; Pick the program for this computer, if this installer carries it.
!macro Choose NAME DEFINE
!ifdef ${DEFINE}
  StrCpy $Payload "${NAME}"
!else
  !insertmacro Refuse "$(NOT_INCLUDED)"
!endif
!macroend

Function ChoosePayload
  StrCpy $IsCli 0
!ifdef WIN7_BROWSER
  ; The browser is inside, so the notice about installing one does not apply.
!if "${WIN7_BROWSER}" == "x64"
  ${IfNot} ${RunningX64}
    !insertmacro Refuse "$(NOT_INCLUDED)"
  ${EndIf}
!endif
  StrCpy $Payload "cli-${WIN7_BROWSER}"
!else
  ${If} ${IsNativeARM64}
    ${If} ${AtLeastBuild} ${GUI_MIN_BUILD}
      !insertmacro Choose "gui-arm64" GUI_ARM64
    ${Else}
      ; Older Windows on Arm only emulates 32-bit x86.
      StrCpy $IsCli 1
      !insertmacro Choose "cli-x86" CLI_X86
    ${EndIf}
  ${ElseIf} ${RunningX64}
    ${If} ${AtLeastBuild} ${GUI_MIN_BUILD}
      !insertmacro Choose "gui-x64" GUI_X64
    ${Else}
      StrCpy $IsCli 1
      !insertmacro Choose "cli-x64" CLI_X64
    ${EndIf}
  ${Else}
    StrCpy $IsCli 1
    !insertmacro Choose "cli-x86" CLI_X86
  ${EndIf}
!endif
FunctionEnd

; The dialog asks in the system language. Without an exact table NSIS matches the
; main language only, which would give Hong Kong and Macao Simplified Chinese; it
; also keeps the strings it started with until .onInit returns.
!macro PrepareLanguageDialog
  StrCpy $LangTitle "$(LANGDLL_TITLE)"
  StrCpy $LangInfo "$(LANGDLL_INFO)"
  System::Call 'kernel32::GetUserDefaultUILanguage() i.r0'
  IntOp $0 $0 & 0xFFFF
  ${If} $0 == 3076 ; zh-HK
  ${OrIf} $0 == 5124 ; zh-MO
    StrCpy $LANGUAGE ${LANG_TRADCHINESE}
    StrCpy $LangTitle "${LANGDLL_TITLE_TRADCHINESE}"
    StrCpy $LangInfo "${LANGDLL_INFO_TRADCHINESE}"
  ${EndIf}
!macroend

Function .onInit
  !insertmacro PrepareLanguageDialog
  ; Windows 7 is build 7600; Rust programs do not start on anything older.
  ${IfNot} ${AtLeastBuild} 7600
    !insertmacro Refuse "$(OLD_WINDOWS)"
  ${EndIf}
  Call ChoosePayload
  ; A confirmed update starts the wizard and then shuts down gracefully. Never kill the listener.
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/WAITPID=" $1
  ${IfNot} ${Errors}
    System::Call 'kernel32::OpenProcess(i 0x00100000, i 0, i r1) p.r2'
    ${If} $2 != 0
      System::Call 'kernel32::WaitForSingleObject(p r2, i 30000)'
      System::Call 'kernel32::CloseHandle(p r2)'
    ${Else}
      ; Not allowed to watch an administrator's process: give it time to leave.
      Sleep 5000
    ${EndIf}
  ${EndIf}
  ClearErrors
  ${GetOptions} $0 "/UPDATE" $1
  ${IfNot} ${Errors}
    StrCpy $IsUpdate 1
  ${EndIf}
  ClearErrors
  ${GetOptions} $0 "/ADMIN" $1
  ${IfNot} ${Errors}
    StrCpy $UpdateAdmin 1
  ${EndIf}
  ClearErrors
  ${GetOptions} $0 "/ENGINE" $1
  ${IfNot} ${Errors}
    StrCpy $UpdateEngine 1
  ${EndIf}
  ClearErrors
  ${GetOptions} $0 "/DATADIR=" $UpdateDataDir
  ReadRegStr $2 "${MUI_LANGDLL_REGISTRY_ROOT}" "${MUI_LANGDLL_REGISTRY_KEY}" "${MUI_LANGDLL_REGISTRY_VALUENAME}"
  ${If} $IsUpdate == 1
    ${If} $2 != ""
      StrCpy $LANGUAGE $2
    ${EndIf}
  ${Else}
    !insertmacro MUI_LANGDLL_DISPLAY
  ${EndIf}

  ReadRegStr $1 HKCU "${APP_KEY}" "InstallDir"
  ${If} $1 != ""
  ${AndIf} ${FileExists} "$1\Uninstall.exe"
    StrCpy $Existing 1
    ReadRegStr $ExistingVersion HKCU "${UNINSTALL_KEY}" "DisplayVersion"
    ; What was chosen then stays chosen.
    Call KeepShortcutChoices
  ${EndIf}
FunctionEnd

Function SkipWhenInstalled
  ${If} $Existing == 1
  ${OrIf} $IsUpdate == 1
    Abort
  ${EndIf}
FunctionEnd

Function SkipInUpdate
  ${If} $IsUpdate == 1
    Abort
  ${EndIf}
FunctionEnd

Function MaintenancePage
  ${If} $Existing != 1
  ${OrIf} $IsUpdate == 1
    Abort
  ${EndIf}
  !insertmacro MUI_HEADER_TEXT "$(MAINT_TITLE)" "$(MAINT_SUB)"
  nsDialogs::Create 1018
  Pop $0
  ${NSD_CreateLabel} 0 0 100% 36u "$(MAINT_FOUND)$\r$\n$INSTDIR"
  Pop $0
  ${If} $ExistingVersion == "${VERSION}"
    ${NSD_CreateRadioButton} 0 48u 100% 14u "$(MAINT_REPAIR)"
  ${Else}
    ${NSD_CreateRadioButton} 0 48u 100% 14u "$(MAINT_UPGRADE)"
  ${EndIf}
  Pop $MaintKeep
  ${NSD_CreateRadioButton} 0 68u 100% 14u "$(MAINT_REMOVE)"
  Pop $MaintRemove
  ${NSD_Check} $MaintKeep
  GetDlgItem $0 $HWNDPARENT 1
  SendMessage $0 ${WM_SETTEXT} 0 "STR:$(^InstallBtn)"
  nsDialogs::Show
FunctionEnd

Function MaintenanceLeave
  ${NSD_GetState} $MaintRemove $0
  ${If} $0 == ${BST_CHECKED}
    Exec '"$INSTDIR\Uninstall.exe"'
    Quit
  ${EndIf}
FunctionEnd

; Runs before the first page, in the chosen language. A silent install has no
; window and needs no notice.
Function OldWindowsNotice
  ${If} $IsCli == 1
    MessageBox MB_OKCANCEL|MB_ICONINFORMATION "$(CLI_ONLY)" /SD IDOK IDOK +2
    Quit
  ${EndIf}
FunctionEnd

Function un.onInit
  !insertmacro PrepareLanguageDialog
  !insertmacro MUI_UNGETLANGUAGE
FunctionEnd

; Driver files and notes that one variant ships beside the program and another
; does not. Named one by one so nothing else in the folder is touched.
!macro DeletePayloadExtras DIR
  Delete "${DIR}\drivers\amd64\wintun.dll"
  Delete "${DIR}\drivers\amd64\WinDivert.dll"
  Delete "${DIR}\drivers\amd64\WinDivert64.sys"
  Delete "${DIR}\drivers\amd64\WinpkFilter.msi"
  RMDir "${DIR}\drivers\amd64"
  Delete "${DIR}\drivers\x86\wintun.dll"
  Delete "${DIR}\drivers\x86\WinDivert.dll"
  Delete "${DIR}\drivers\x86\WinDivert32.sys"
  Delete "${DIR}\drivers\x86\WinpkFilter.msi"
  RMDir "${DIR}\drivers\x86"
  Delete "${DIR}\drivers\arm64\wintun.dll"
  Delete "${DIR}\drivers\arm64\WinpkFilter.msi"
  RMDir "${DIR}\drivers\arm64"
  RMDir "${DIR}\drivers"
  Delete "${DIR}\README-windows7.txt"
  Delete "${DIR}\Wintun-LICENSE.txt"
  Delete "${DIR}\WinDivert-LICENSE.txt"
  Delete "${DIR}\WinpkFilter-NOTICE.txt"
  Delete "${DIR}\THIRD-PARTY-NOTICES.txt"
!macroend

; The NDIS driver this program installed, if it did: one installed by anything
; else is not marked and is never touched. The mark is in the native registry.
!macro FindNdisMark RESULT
  ${If} ${RunningX64}
    SetRegView 64
  ${EndIf}
  ClearErrors
  ReadRegStr ${RESULT} HKLM "SOFTWARE\ProxyFilterGUI" "WinpkFilterProduct"
  SetRegView 32
!macroend

; The browser of an installer with one inside. The folder is only removed when it
; carries that installer's mark: another "browser" folder is someone else's.
; An upgrade by the other installer keeps it, so the window goes on working,
; unless the program it installs draws its own window.
!macro RemoveBundledBrowser DIR
  ${If} ${FileExists} "${DIR}\browser\proxyfilter-bundled.txt"
    RMDir /r "${DIR}\browser"
  ${EndIf}
!macroend

; Every program file any version has put in a folder, and nothing else there.
; Settings, profiles and logs live in another folder and are not touched.
!macro DeleteProgramFiles DIR
  Delete "${DIR}\${APP_EXE}"
  Delete "${DIR}\agent-readme.md"
  Delete "${DIR}\LICENSE.txt"
  !insertmacro DeletePayloadExtras "${DIR}"
!macroend

!macro InstallPayload NAME DEFINE
!ifdef ${DEFINE}
  ${If} $Payload == "${NAME}"
    File /r "${${DEFINE}}\*.*"
  ${EndIf}
!endif
!macroend

; The new program closes the old one: an older release has no --quit-installed.
!macro ExtractHelper NAME DEFINE
!ifdef ${DEFINE}
  ${If} $Payload == "${NAME}"
    File "/oname=$QuitHelper" "${${DEFINE}}\${APP_EXE}"
  ${EndIf}
!endif
!macroend

Function CloseBeforeInstall
  InitPluginsDir
  StrCpy $QuitHelper "$PLUGINSDIR\pf-quit.exe"
  !insertmacro ExtractHelper "gui-x64" GUI_X64
  !insertmacro ExtractHelper "gui-arm64" GUI_ARM64
  !insertmacro ExtractHelper "cli-x64" CLI_X64
  !insertmacro ExtractHelper "cli-x86" CLI_X86
  !insertmacro CloseRunning "$INSTDIR"
  ; An earlier install in another folder would otherwise stay in charge.
  ReadRegStr $1 HKCU "${APP_KEY}" "InstallDir"
  ${If} $1 != ""
  ${AndIf} $1 != $INSTDIR
    StrCpy $3 $1
    !insertmacro CloseRunning "$3"
  ${EndIf}
FunctionEnd

; 1 when the boot service runs the very program in DIR, so that folder has to
; stay until the service is changed.
!macro ServiceRunsFrom DIR OUT
  StrCpy ${OUT} 0
  ClearErrors
  ReadRegStr $0 HKLM "${SERVICE_KEY}" "ImagePath"
  ${IfNot} ${Errors}
    StrCpy $5 '"${DIR}\${APP_EXE}"'
    StrLen $6 $5
    StrCpy $7 $0 $6
    ${If} $7 == $5
      StrCpy ${OUT} 1
    ${EndIf}
  ${EndIf}
!macroend

; Nothing of the version being replaced stays behind. The program files go
; before the new ones arrive; the shortcuts and the sign-in entry follow a
; program that has moved to another folder.
Function RemovePreviousVersion
  ${If} $IsCli == 0
!ifndef WIN7_BROWSER
    !insertmacro RemoveBundledBrowser "$INSTDIR"
!endif
  ${EndIf}
  !insertmacro DeleteProgramFiles "$INSTDIR"

  ; An earlier install in another folder.
  ReadRegStr $3 HKCU "${APP_KEY}" "InstallDir"
  ${If} $3 == ""
  ${OrIf} $3 == $INSTDIR
    Return
  ${EndIf}
  ; Only a folder that holds one of our installs.
  ${IfNot} ${FileExists} "$3\Uninstall.exe"
    Return
  ${EndIf}
  !insertmacro ServiceRunsFrom "$3" $4
  ${If} $4 == 1
    Return
  ${EndIf}
  ; The window of a browser-based install goes on using the browser it had.
  ${If} $IsCli == 1
  ${AndIf} ${FileExists} "$3\browser\proxyfilter-bundled.txt"
  ${AndIfNot} ${FileExists} "$INSTDIR\browser\*.*"
    CreateDirectory "$INSTDIR"
    Rename "$3\browser" "$INSTDIR\browser"
  ${EndIf}
  ${If} $IsCli == 0
    !insertmacro RemoveBundledBrowser "$3"
  ${EndIf}
  !insertmacro DeleteProgramFiles "$3"
  Delete "$3\Uninstall.exe"
  RMDir "$3"
  ${If} ${FileExists} "$DESKTOP\${APP_NAME}.lnk"
    ; A shortcut starts in the current output folder.
    SetOutPath "$INSTDIR"
    CreateShortcut "$DESKTOP\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}"
  ${EndIf}
  ; The sign-in entry is the old program's quoted path and its arguments.
  ReadRegStr $0 HKCU "${RUN_KEY}" "${APP_NAME}"
  StrCpy $5 '"$3\${APP_EXE}"'
  StrLen $6 $5
  StrCpy $7 $0 $6
  ${If} $7 == $5
    StrCpy $8 $0 "" $6
    WriteRegStr HKCU "${RUN_KEY}" "${APP_NAME}" '"$INSTDIR\${APP_EXE}"$8'
  ${EndIf}
FunctionEnd

; The boot service keeps its own copy of the program where only an
; administrator can write, so an upgrade has to ask for those rights to replace
; it. A silent install never raises the prompt: it updates the service only
; when it already has them (it could stop the service).
Function RefreshBootService
  !insertmacro FindService $1
  ${If} $1 != 1
    Return
  ${EndIf}
  ${If} ${Silent}
    System::Call 'shell32::IsUserAnAdmin() i.r0'
    ${If} $0 != 0
      ExecWait '"$INSTDIR\${APP_EXE}" --refresh-boot-service'
    ${EndIf}
    Return
  ${EndIf}
  ClearErrors
  ExecShellWait "runas" "$INSTDIR\${APP_EXE}" "--refresh-boot-service"
  ${If} ${Errors}
    MessageBox MB_OK|MB_ICONEXCLAMATION "$(SERVICE_OLD)"
  ${EndIf}
FunctionEnd

; The program that asked for the update has already left: open it again, with
; administrator rights if it had them and with the engine it was running.
Function RelaunchAfterUpdate
  ${IfNot} ${FileExists} "$INSTDIR\${APP_EXE}"
    Return
  ${EndIf}
  StrCpy $0 ""
  ${If} $UpdateEngine == 1
    StrCpy $0 "--auto-activate engine:start"
  ${EndIf}
  ${If} $UpdateDataDir != ""
    ; Double trailing backslashes so they cannot escape the closing quote.
    StrCpy $1 $UpdateDataDir
    StrCpy $2 ""
    ${Do}
      StrCpy $3 $1 1 -1
      ${If} $3 != "\"
        ${ExitDo}
      ${EndIf}
      StrCpy $2 "$2\\"
      StrCpy $1 $1 -1
    ${Loop}
    StrCpy $0 '$0 --data-dir "$1$2"'
  ${EndIf}
  ${If} $UpdateAdmin == 1
    ClearErrors
    ExecShell "runas" "$INSTDIR\${APP_EXE}" "$0"
    ${IfNot} ${Errors}
      Return
    ${EndIf}
  ${EndIf}
  Exec '"$INSTDIR\${APP_EXE}" $0'
FunctionEnd

; An update that is cancelled or fails still leaves the user their program.
Function RelaunchOnAbort
  ${If} $IsUpdate == 1
    Call RelaunchAfterUpdate
  ${EndIf}
FunctionEnd

Function .onInstFailed
  Call RelaunchOnAbort
FunctionEnd

; A silent upgrade has no finish page to start the program again from.
Function .onInstSuccess
  ${If} $IsUpdate == 1
    Call RelaunchAfterUpdate
  ${ElseIf} ${Silent}
  ${AndIf} $WasRunning == 1
    Exec '"$INSTDIR\${APP_EXE}" --minimized'
  ${EndIf}
FunctionEnd

Section "$(SEC_CORE)" SecCore
  SectionIn RO
  ; An update has no finish page to wait on.
  ${If} $IsUpdate == 1
    SetAutoClose true
  ${EndIf}
  Call CloseBeforeInstall
  !insertmacro StopServiceAndWait $WasServiceRunning
  Call RemovePreviousVersion
  SetOutPath "$INSTDIR"
!ifdef WIN7_BROWSER
  ; Files of two browser versions must not mix.
  !insertmacro RemoveBundledBrowser "$INSTDIR"
!endif
  ; x64 embeds its verified drivers in the program. The other payloads carry
  ; theirs under drivers\<arch>, each with its license.
  !insertmacro InstallPayload "gui-x64" GUI_X64
  !insertmacro InstallPayload "gui-arm64" GUI_ARM64
  !insertmacro InstallPayload "cli-x64" CLI_X64
  !insertmacro InstallPayload "cli-x86" CLI_X86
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
  Call RefreshBootService
  ${If} $WasServiceRunning == 1
    nsExec::ExecToStack '"$SYSDIR\sc.exe" start ProxyFilterService'
    Pop $0
    Pop $1
    ${If} $0 != 0
      DetailPrint "Failed to restart ProxyFilterService (exit code $0)."
      ${IfNot} ${Silent}
        MessageBox MB_OK|MB_ICONEXCLAMATION "$(SERVICE_START_FAILED)"
      ${EndIf}
    ${EndIf}
  ${EndIf}
SectionEnd

Section "$(SEC_START)" SecStart
  CreateShortcut "$SMPROGRAMS\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}"
SectionEnd

Section "$(SEC_DESKTOP)" SecDesktop
  CreateShortcut "$DESKTOP\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}"
SectionEnd

Function KeepShortcutChoices
  ${IfNot} ${FileExists} "$SMPROGRAMS\${APP_NAME}.lnk"
    !insertmacro UnselectSection ${SecStart}
  ${EndIf}
  ${IfNot} ${FileExists} "$DESKTOP\${APP_NAME}.lnk"
    !insertmacro UnselectSection ${SecDesktop}
  ${EndIf}
FunctionEnd

Function LaunchApp
  Exec '"$INSTDIR\${APP_EXE}"'
FunctionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${SecCore} "$(DESC_CORE)"
  !insertmacro MUI_DESCRIPTION_TEXT ${SecStart} "$(DESC_START)"
  !insertmacro MUI_DESCRIPTION_TEXT ${SecDesktop} "$(DESC_DESKTOP)"
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Section "un.$(UN_PROGRAM)" UnProgram
  SectionIn RO
  StrCpy $QuitHelper "$INSTDIR\${APP_EXE}"
  ${If} ${FileExists} "$QuitHelper"
    !insertmacro CloseRunning "$INSTDIR"
  ${EndIf}
  ; Strict mode filters outlive the program; remove them before it is gone.
  ReadEnvStr $0 "ProgramData"
  ${If} ${FileExists} "$0\ProxyFilterGUI\strict-mode.on"
    ExecShellWait "runas" "$INSTDIR\${APP_EXE}" "--strict-off"
    ${If} ${FileExists} "$0\ProxyFilterGUI\strict-mode.on"
      MessageBox MB_OK|MB_ICONSTOP "$(STRICT_ON)" /SD IDOK
      Abort
    ${EndIf}
  ${EndIf}
  ; The boot service runs a protected copy and would go on without this program.
  ; Only an administrator can remove it, and this uninstaller is not one.
  !insertmacro FindService $1
  ${If} $1 == 1
    ExecShellWait "runas" "$INSTDIR\${APP_EXE}" '--uninstall-boot-service "$INSTDIR"'
    !insertmacro FindService $1
    ${If} $1 == 1
      MessageBox MB_OK|MB_ICONSTOP "$(SERVICE_LEFT)" /SD IDOK
      Abort
    ${EndIf}
  ${EndIf}
  ; Installed on the first use of NDIS mode, by the program as administrator.
  !insertmacro FindNdisMark $1
  ${If} $1 != ""
    ExecShellWait "runas" "$INSTDIR\${APP_EXE}" "--remove-ndis-driver"
    !insertmacro FindNdisMark $1
    ${If} $1 != ""
      MessageBox MB_OK|MB_ICONEXCLAMATION "$(NDIS_LEFT)" /SD IDOK
    ${EndIf}
  ${EndIf}
  !insertmacro DeleteProgramFiles "$INSTDIR"
  !insertmacro RemoveBundledBrowser "$INSTDIR"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\${APP_NAME}.lnk"
  Delete "$DESKTOP\${APP_NAME}.lnk"
  DeleteRegValue HKCU "${RUN_KEY}" "${APP_NAME}"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
  DeleteRegKey HKCU "${APP_KEY}"
SectionEnd

; User data survives unless this is ticked; a silent uninstall never ticks it.
Section /o "un.$(UN_DATA)" UnData
  RMDir /r "$LOCALAPPDATA\ProxyFilterGUI"
SectionEnd
