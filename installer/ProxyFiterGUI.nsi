; ProxyFiterGUI per-user installer (NSIS 3, Modern UI 2).
;
; Build:  makensis /DVERSION=0.1.0 /DEXE_PATH=..\target\release\proxyfiter.exe ProxyFiterGUI.nsi
; or:     powershell -File installer\build.ps1
;
; The installer asks for no administrator rights: everything goes under the
; current user (%LOCALAPPDATA%\Programs, HKCU, the user's Start Menu). Starting
; with Windows is an HKCU Run entry that passes --minimized, the same value the
; Settings page toggles, so the two stay in sync.

Unicode true
ManifestDPIAware true
SetCompressor /SOLID lzma

!ifndef VERSION
  !define VERSION "0.1.0"
!endif
!ifndef EXE_PATH
  !define EXE_PATH "..\target\release\proxyfiter.exe"
!endif
!ifndef OUT_FILE
  !define OUT_FILE "..\dist\ProxyFiterGUI-Setup-${VERSION}.exe"
!endif

!define APP_NAME "ProxyFiterGUI"
!define APP_EXE "proxyfiter.exe"
!define RUN_KEY "Software\Microsoft\Windows\CurrentVersion\Run"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP_NAME}"
!define APP_KEY "Software\${APP_NAME}"

Name "${APP_NAME}"
OutFile "${OUT_FILE}"
InstallDir "$LOCALAPPDATA\Programs\${APP_NAME}"
InstallDirRegKey HKCU "${APP_KEY}" "InstallDir"
RequestExecutionLevel user
BrandingText "${APP_NAME} ${VERSION}"

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${APP_NAME}"
VIAddVersionKey "FileDescription" "${APP_NAME} setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"

!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "nsDialogs.nsh"

!define MUI_ABORTWARNING
!define MUI_ICON "${NSISDIR}\Contrib\Graphics\Icons\modern-install.ico"
!define MUI_UNICON "${NSISDIR}\Contrib\Graphics\Icons\modern-uninstall.ico"

!insertmacro MUI_PAGE_WELCOME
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

LangString SEC_CORE ${LANG_ENGLISH} "ProxyFiterGUI (required)"
LangString SEC_CORE ${LANG_SIMPCHINESE} "ProxyFiterGUI（必需）"
LangString SEC_DESKTOP ${LANG_ENGLISH} "Desktop shortcut"
LangString SEC_DESKTOP ${LANG_SIMPCHINESE} "桌面快捷方式"
LangString SEC_START ${LANG_ENGLISH} "Start menu shortcut"
LangString SEC_START ${LANG_SIMPCHINESE} "开始菜单快捷方式"
LangString SEC_AUTORUN ${LANG_ENGLISH} "Start with Windows (minimized)"
LangString SEC_AUTORUN ${LANG_SIMPCHINESE} "开机自动启动（最小化）"
LangString DESC_CORE ${LANG_ENGLISH} "The application. Settings and logs stay in %LOCALAPPDATA%\ProxyFiterGUI."
LangString DESC_CORE ${LANG_SIMPCHINESE} "应用程序本体。设置与日志保存在 %LOCALAPPDATA%\ProxyFiterGUI。"
LangString DESC_DESKTOP ${LANG_ENGLISH} "Create a shortcut on the desktop."
LangString DESC_DESKTOP ${LANG_SIMPCHINESE} "在桌面创建快捷方式。"
LangString DESC_START ${LANG_ENGLISH} "Create a shortcut in the Start menu."
LangString DESC_START ${LANG_SIMPCHINESE} "在开始菜单创建快捷方式。"
LangString DESC_AUTORUN ${LANG_ENGLISH} "Launch minimized when you sign in. You can change this later in Settings."
LangString DESC_AUTORUN ${LANG_SIMPCHINESE} "登录 Windows 后自动以最小化方式启动，之后可在设置中修改。"
LangString RUN_NOW ${LANG_ENGLISH} "Run ProxyFiterGUI now"
LangString RUN_NOW ${LANG_SIMPCHINESE} "立即运行 ProxyFiterGUI"
LangString RUNNING ${LANG_ENGLISH} "ProxyFiterGUI is running. Close it, then try again."
LangString RUNNING ${LANG_SIMPCHINESE} "ProxyFiterGUI 正在运行，请先退出后重试。"
LangString KEEP_DATA ${LANG_ENGLISH} "Also delete settings and diagnostic logs in %LOCALAPPDATA%\ProxyFiterGUI?"
LangString KEEP_DATA ${LANG_SIMPCHINESE} "是否同时删除 %LOCALAPPDATA%\ProxyFiterGUI 中的设置与诊断日志？"

; Refuse to replace or remove a running copy rather than killing a live proxy.
!macro RefuseIfRunning
  nsExec::ExecToStack 'cmd /c tasklist /FI "IMAGENAME eq ${APP_EXE}" /NH | find /I "${APP_EXE}"'
  Pop $0
  Pop $1
  ${If} $0 == 0
    MessageBox MB_OK|MB_ICONEXCLAMATION "$(RUNNING)"
    Abort
  ${EndIf}
!macroend

Function .onInit
  !insertmacro RefuseIfRunning
FunctionEnd

Function un.onInit
  !insertmacro RefuseIfRunning
FunctionEnd

Section "$(SEC_CORE)" SecCore
  SectionIn RO
  SetOutPath "$INSTDIR"
  File "/oname=${APP_EXE}" "${EXE_PATH}"
  WriteUninstaller "$INSTDIR\Uninstall.exe"

  WriteRegStr HKCU "${APP_KEY}" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${APP_NAME}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "ProxyFiterGUI Contributors"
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
  Delete "$INSTDIR\${APP_EXE}"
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
    RMDir /r "$LOCALAPPDATA\ProxyFiterGUI"
    keep:
  ${EndIf}
SectionEnd
