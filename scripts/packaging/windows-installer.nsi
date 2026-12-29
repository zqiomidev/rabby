; Rabby per-user Windows installer (NSIS 3, Modern UI 2).
;
; Layout matches docs/09-naming-and-packaging.md:
;   <install-root>/
;     rabby-gui.exe      (desktop + Start Menu shortcuts target this)
;     rabby-daemon.exe
;     bin/rabby.exe      (only binary added to the user PATH)
;     LICENSE, README.md   (when present in staging)
;     uninstall.exe
;
; Per-user install (RequestExecutionLevel user, default dir
; %LOCALAPPDATA%\Programs\Rabby) so no UAC is required and the PATH entry
; goes into the same scope: HKCU\Environment\Path via rabby-path-env.ps1.
; No `.portable` marker is installed; installed builds use %APPDATA%\rabby.
;
; Required defines (passed by scripts/packaging/package-windows.sh):
;   SOURCE_DIR    staging directory with the install layout (no .portable)
;   OUTPUT_FILE   output installer path
;   APP_VERSION   workspace version string
; Optional defines:
;   APP_VERSION4  numeric 4-part version for VIProductVersion
;   APP_SIZE_KB   estimated installed size in KiB
;   PATH_HELPER   path to rabby-path-env.ps1
;   ICON_PATH     path to the multi-size rabby.ico
;   INCLUDE_LICENSE / INCLUDE_README

!ifdef ICON_PATH
  !define MUI_ICON "${ICON_PATH}"
  !define MUI_UNICON "${ICON_PATH}"
!endif

Unicode true

!include "MUI2.nsh"
!include "LogicLib.nsh"

!ifndef APP_NAME
  !define APP_NAME "Rabby"
!endif
!ifndef APP_EXE
  !define APP_EXE "rabby-gui.exe"
!endif
!ifndef APP_VERSION
  !define APP_VERSION "0.0.0"
!endif
!ifndef APP_VERSION4
  !define APP_VERSION4 "0.0.0.0"
!endif
!ifndef APP_SIZE_KB
  !define APP_SIZE_KB 0
!endif
!ifndef SOURCE_DIR
  !error "SOURCE_DIR must be defined (staging directory of rabby-gui.exe, rabby-daemon.exe, bin\\rabby.exe)"
!endif
!ifndef OUTPUT_FILE
  !error "OUTPUT_FILE must be defined"
!endif
!ifndef PATH_HELPER
  !define PATH_HELPER "scripts/packaging/rabby-path-env.ps1"
!endif

!define PUBLISHER "Rabby Contributors"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP_NAME}"

Name "${APP_NAME}"
BrandingText "${APP_NAME} ${APP_VERSION}"
OutFile "${OUTPUT_FILE}"
InstallDir "$LOCALAPPDATA\Programs\${APP_NAME}"
InstallDirRegKey HKCU "${UNINSTALL_KEY}" "InstallLocation"
RequestExecutionLevel user
SetCompressor /SOLID lzma
ShowInstDetails show
ShowUnInstDetails show

!ifdef ICON_PATH
  Icon "${ICON_PATH}"
  UninstallIcon "${ICON_PATH}"
!endif

VIProductVersion "${APP_VERSION4}"
VIAddVersionKey "ProductName" "${APP_NAME}"
VIAddVersionKey "FileDescription" "${APP_NAME} Setup"
VIAddVersionKey "FileVersion" "${APP_VERSION}"
VIAddVersionKey "ProductVersion" "${APP_VERSION}"
VIAddVersionKey "CompanyName" "${PUBLISHER}"
VIAddVersionKey "LegalCopyright" "MIT License"

!define MUI_ABORTWARNING
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "SimpChinese"

Function .onInit
  SetShellVarContext current
FunctionEnd

Function un.onInit
  SetShellVarContext current
FunctionEnd

Section "Rabby" SecMain
  SectionIn RO

  SetOutPath "$INSTDIR"
  SetOverwrite on
  File "${SOURCE_DIR}\rabby-gui.exe"
  File "${SOURCE_DIR}\rabby-daemon.exe"
!ifdef INCLUDE_LICENSE
  File "${SOURCE_DIR}\LICENSE"
!endif
!ifdef INCLUDE_README
  File "${SOURCE_DIR}\README.md"
!endif

  SetOutPath "$INSTDIR\bin"
  File "${SOURCE_DIR}\bin\rabby.exe"
  SetOutPath "$INSTDIR"

  WriteUninstaller "$INSTDIR\uninstall.exe"

  ; Register <install-root>\bin in the per-user PATH (idempotent, preserves
  ; existing entries and registry type, broadcasts WM_SETTINGCHANGE).
  DetailPrint "Registering $INSTDIR\bin in the user PATH..."
  InitPluginsDir
  File /oname=$PLUGINSDIR\rabby-path-env.ps1 "${PATH_HELPER}"
  nsExec::ExecToStack '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$PLUGINSDIR\rabby-path-env.ps1" add "$INSTDIR\bin"'
  Pop $0
  Pop $1
  ${If} $0 != 0
    DetailPrint "ERROR: failed to update user PATH (exit $0): $1"
    MessageBox MB_ICONSTOP|MB_OK "Rabby could not add $INSTDIR\bin to your user PATH (exit $0):$1"
    Abort
  ${Else}
    DetailPrint "$1"
  ${EndIf}

  ; Apps & Features / Programs and Features registration (per-user).
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${APP_NAME}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${APP_VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "${PUBLISHER}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\${APP_EXE}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "URLInfoAbout" "https://github.com/zqiomidev/rabby"
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "EstimatedSize" ${APP_SIZE_KB}
SectionEnd

Section "Start Menu shortcut" SecStartMenu
  CreateDirectory "$SMPROGRAMS\${APP_NAME}"
  CreateShortCut "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\${APP_EXE}" 0
  CreateShortCut "$SMPROGRAMS\${APP_NAME}\Uninstall ${APP_NAME}.lnk" "$INSTDIR\uninstall.exe" "" "$INSTDIR\uninstall.exe" 0
SectionEnd

Section "Desktop shortcut" SecDesktop
  CreateShortCut "$DESKTOP\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\${APP_EXE}" 0
SectionEnd

Section "Uninstall"
  DetailPrint "Removing $INSTDIR\bin from the user PATH..."
  InitPluginsDir
  File /oname=$PLUGINSDIR\rabby-path-env.ps1 "${PATH_HELPER}"
  nsExec::ExecToStack '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$PLUGINSDIR\rabby-path-env.ps1" remove "$INSTDIR\bin"'
  Pop $0
  Pop $1
  DetailPrint "$1"

  Delete "$DESKTOP\${APP_NAME}.lnk"
  Delete "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk"
  Delete "$SMPROGRAMS\${APP_NAME}\Uninstall ${APP_NAME}.lnk"
  RMDir "$SMPROGRAMS\${APP_NAME}"

  Delete "$INSTDIR\rabby-gui.exe"
  Delete "$INSTDIR\rabby-daemon.exe"
  Delete "$INSTDIR\bin\rabby.exe"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\README.md"
  RMDir "$INSTDIR\bin"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"

  DeleteRegKey HKCU "${UNINSTALL_KEY}"
SectionEnd
