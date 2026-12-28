Unicode true
SetCompressor /SOLID lzma
RequestExecutionLevel user

; APP_NAME, APP_VERSION and APP_VERSION_QUAD come from package.json via ferron-package.
!ifndef APP_NAME | APP_VERSION | APP_VERSION_QUAD
  !error "Build this installer with 'ferron build'"
!endif
!include "..\dist\installer-files.nsh"
!ifndef APP_EXE_NAME
  !define APP_EXE_NAME "ferron.exe"
!endif
!ifndef SETUP_NAME
  !define SETUP_NAME "ferron-setup.exe"
!endif
!define APP_EXE "${APP_EXE_NAME}"
!define INSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP_NAME}"

Name "${APP_NAME}"
OutFile "..\dist\${SETUP_NAME}"
InstallDir "$LOCALAPPDATA\Programs\${APP_NAME}"
; An update goes to the folder chosen the first time.
InstallDirRegKey HKCU "${INSTALL_KEY}" "InstallLocation"
Icon "icon.ico"
UninstallIcon "icon.ico"
VIProductVersion "${APP_VERSION_QUAD}"
VIAddVersionKey "ProductName" "${APP_NAME}"
VIAddVersionKey "ProductVersion" "${APP_VERSION}"
VIAddVersionKey "FileDescription" "${APP_NAME} Setup"
VIAddVersionKey "FileVersion" "${APP_VERSION}"
VIAddVersionKey "LegalCopyright" "${APP_NAME} contributors"

Page directory
Page instfiles
UninstPage uninstConfirm
UninstPage instfiles

Section "Install"
  SetOutPath "$INSTDIR"
  File "..\dist\${APP_EXE}"
  !insertmacro InstallWebFiles
  !ifdef HAS_CONFIG
    File "..\dist\config.toml"
  !endif
  File "..\dist\icon.ico"
  WriteUninstaller "$INSTDIR\Uninstall.exe"

  CreateDirectory "$SMPROGRAMS\${APP_NAME}"
  CreateShortcut "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\${APP_EXE}" 0
  CreateShortcut "$SMPROGRAMS\${APP_NAME}\Uninstall.lnk" "$INSTDIR\Uninstall.exe"
  CreateShortcut "$DESKTOP\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\${APP_EXE}" 0

  WriteRegStr HKCU "${INSTALL_KEY}" "DisplayName" "${APP_NAME}"
  WriteRegStr HKCU "${INSTALL_KEY}" "DisplayVersion" "${APP_VERSION}"
  WriteRegStr HKCU "${INSTALL_KEY}" "DisplayIcon" "$INSTDIR\${APP_EXE}"
  WriteRegStr HKCU "${INSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${INSTALL_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "${INSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${INSTALL_KEY}" "NoRepair" 1
SectionEnd

Section "Uninstall"
  Delete "$INSTDIR\${APP_EXE}"
  !insertmacro UninstallWebFiles
  !ifdef HAS_CONFIG
    Delete "$INSTDIR\config.toml"
  !endif
  Delete "$INSTDIR\icon.ico"
  Delete "$INSTDIR\Uninstall.exe"
  Delete "$DESKTOP\${APP_NAME}.lnk"
  Delete "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk"
  Delete "$SMPROGRAMS\${APP_NAME}\Uninstall.lnk"
  RMDir "$SMPROGRAMS\${APP_NAME}"
  RMDir "$INSTDIR"
  DeleteRegKey HKCU "${INSTALL_KEY}"
SectionEnd

Function .onInit
  ReadRegStr $0 HKLM "SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
  IfErrors check_webview_hkcu 0
  StrCmp $0 "" check_webview_hkcu webview_found

  check_webview_hkcu:
    ReadRegStr $0 HKCU "Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
    IfErrors webview_missing 0
    StrCmp $0 "" webview_missing webview_found

  webview_missing:
    MessageBox MB_YESNO|MB_ICONEXCLAMATION "Microsoft WebView2 Runtime is required. Open the download page now?" IDYES open_webview IDNO webview_found
  open_webview:
    ExecShell "open" "https://developer.microsoft.com/microsoft-edge/webview2/"
  webview_found:
FunctionEnd
