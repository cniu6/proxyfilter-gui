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

Name "${APP_NAME}"
OutFile "${OUT_FILE}"
InstallDir "$LOCALAPPDATA\Programs\${APP_NAME}"
InstallDirRegKey HKCU "${APP_KEY}" "InstallDir"
RequestExecutionLevel user
BrandingText "${APP_NAME} ${VERSION}"

VIProductVersion "${NUMERIC_VERSION}.0"
VIAddVersionKey "ProductName" "${APP_NAME}"
VIAddVersionKey "LegalCopyright" "Copyright (c) ProxyFilterGUI Contributors"
VIAddVersionKey "FileDescription" "${APP_NAME} setup (${ARCH})"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"

!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "nsDialogs.nsh"
!include "FileFunc.nsh"
!include "x64.nsh"

!define MUI_ABORTWARNING
!define MUI_ICON "..\crates\proxyfilter\resources\icons\icon.ico"
!define MUI_UNICON "..\crates\proxyfilter\resources\icons\icon.ico"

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

LangString SEC_CORE ${LANG_ENGLISH} "ProxyFilterGUI (required)"
LangString SEC_CORE ${LANG_SIMPCHINESE} "ProxyFilterGUI（必需）"
LangString SEC_CORE ${LANG_TRADCHINESE} "ProxyFilterGUI（必選）"
LangString SEC_CORE ${LANG_JAPANESE} "ProxyFilterGUI（必須）"
LangString SEC_DESKTOP ${LANG_ENGLISH} "Desktop shortcut"
LangString SEC_DESKTOP ${LANG_SIMPCHINESE} "桌面快捷方式"
LangString SEC_DESKTOP ${LANG_TRADCHINESE} "桌面捷徑"
LangString SEC_DESKTOP ${LANG_JAPANESE} "デスクトップショートカット"
LangString SEC_START ${LANG_ENGLISH} "Start menu shortcut"
LangString SEC_START ${LANG_SIMPCHINESE} "开始菜单快捷方式"
LangString SEC_START ${LANG_TRADCHINESE} "開始功能表捷徑"
LangString SEC_START ${LANG_JAPANESE} "スタートメニューショートカット"
LangString SEC_AUTORUN ${LANG_ENGLISH} "Start with Windows (minimized)"
LangString SEC_AUTORUN ${LANG_SIMPCHINESE} "开机自动启动（最小化）"
LangString SEC_AUTORUN ${LANG_TRADCHINESE} "隨 Windows 自動啟動（最小化）"
LangString SEC_AUTORUN ${LANG_JAPANESE} "Windows 起動時に自動開始（最小化）"
LangString DESC_CORE ${LANG_ENGLISH} "The application. Settings and logs stay in %LOCALAPPDATA%\ProxyFilterGUI."
LangString DESC_CORE ${LANG_SIMPCHINESE} "应用程序本体。设置与日志保存在 %LOCALAPPDATA%\ProxyFilterGUI。"
LangString DESC_CORE ${LANG_TRADCHINESE} "應用程式本體。設定與記錄儲存在 %LOCALAPPDATA%\ProxyFilterGUI。"
LangString DESC_CORE ${LANG_JAPANESE} "アプリケーション本体です。設定とログは %LOCALAPPDATA%\ProxyFilterGUI に保存されます。"
LangString DESC_DESKTOP ${LANG_ENGLISH} "Create a shortcut on the desktop."
LangString DESC_DESKTOP ${LANG_SIMPCHINESE} "在桌面创建快捷方式。"
LangString DESC_DESKTOP ${LANG_TRADCHINESE} "在桌面建立捷徑。"
LangString DESC_DESKTOP ${LANG_JAPANESE} "デスクトップにショートカットを作成します。"
LangString DESC_START ${LANG_ENGLISH} "Create a shortcut in the Start menu."
LangString DESC_START ${LANG_SIMPCHINESE} "在开始菜单创建快捷方式。"
LangString DESC_START ${LANG_TRADCHINESE} "在開始功能表建立捷徑。"
LangString DESC_START ${LANG_JAPANESE} "スタートメニューにショートカットを作成します。"
LangString DESC_AUTORUN ${LANG_ENGLISH} "Launch minimized when you sign in. You can change this later in Settings."
LangString DESC_AUTORUN ${LANG_SIMPCHINESE} "登录 Windows 后自动以最小化方式启动，之后可在设置中修改。"
LangString DESC_AUTORUN ${LANG_TRADCHINESE} "登入 Windows 後自動以最小化方式啟動，之後可在「設定」中變更。"
LangString DESC_AUTORUN ${LANG_JAPANESE} "サインイン時に最小化状態で自動起動します（設定で後から変更できます）。"
LangString RUN_NOW ${LANG_ENGLISH} "Run ProxyFilterGUI now"
LangString RUN_NOW ${LANG_SIMPCHINESE} "立即运行 ProxyFilterGUI"
LangString RUN_NOW ${LANG_TRADCHINESE} "立即執行 ProxyFilterGUI"
LangString RUN_NOW ${LANG_JAPANESE} "ProxyFilterGUI を今すぐ起動"
LangString RUNNING ${LANG_ENGLISH} "ProxyFilterGUI is running. Close it, then try again."
LangString RUNNING ${LANG_SIMPCHINESE} "ProxyFilterGUI 正在运行，请先退出后重试。"
LangString RUNNING ${LANG_TRADCHINESE} "ProxyFilterGUI 正在執行中，請先結束後重試。"
LangString RUNNING ${LANG_JAPANESE} "ProxyFilterGUI は現在実行中です。終了してから再試行してください。"
LangString WRONG_ARCH ${LANG_ENGLISH} "This installer is for Windows on Arm (ARM64). Use the x64 installer on this computer."
LangString WRONG_ARCH ${LANG_SIMPCHINESE} "此安装程序仅适用于 Windows on Arm（ARM64）。这台电脑请使用 x64 安装程序。"
LangString WRONG_ARCH ${LANG_TRADCHINESE} "此安裝程式僅適用於 Windows on Arm（ARM64）。這台電腦請使用 x64 安裝程式。"
LangString WRONG_ARCH ${LANG_JAPANESE} "このインストーラーは Windows on Arm（ARM64）専用です。このコンピューターでは x64 版のインストーラーを使ってください。"
LangString KEEP_DATA ${LANG_ENGLISH} "Also delete settings and diagnostic logs in %LOCALAPPDATA%\ProxyFilterGUI?"
LangString KEEP_DATA ${LANG_SIMPCHINESE} "是否同时删除 %LOCALAPPDATA%\ProxyFilterGUI 中的设置与诊断日志？"
LangString KEEP_DATA ${LANG_TRADCHINESE} "是否一併刪除 %LOCALAPPDATA%\ProxyFilterGUI 中的設定與診斷記錄？"
LangString KEEP_DATA ${LANG_JAPANESE} "%LOCALAPPDATA%\ProxyFilterGUI 内の設定と診断ログも削除しますか？"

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

Function .onInit
!if "${ARCH}" == "arm64"
  ${IfNot} ${IsNativeARM64}
    MessageBox MB_OK|MB_ICONSTOP "$(WRONG_ARCH)" /SD IDOK
    Abort
  ${EndIf}
!endif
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
      MessageBox MB_OK|MB_ICONSTOP "Strict mode is still on, so uninstalling would leave this computer offline. Turn it off and run the uninstaller again.$\r$\n严格模式仍在开启，此时卸载会让电脑一直断网。请先关闭严格模式再卸载。" /SD IDOK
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
