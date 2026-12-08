Unicode True
ManifestDPIAware true
SetCompressor /SOLID lzma

!include "MUI2.nsh"
!include "FileFunc.nsh"

!ifndef VERSION
  !error "VERSION must be defined via /DVERSION=x.y.z"
!endif
!ifndef VI_VERSION
  !define VI_VERSION "${VERSION}.0"
!endif
!ifndef BIN_PATH
  !define BIN_PATH "target\dist\yali.exe"
!endif
!ifndef ICON_PATH
  !define ICON_PATH "packaging\windows\yali.ico"
!endif
!ifndef LICENSE_PATH
  !define LICENSE_PATH "LICENSE"
!endif
!ifndef README_PATH
  !define README_PATH "README.md"
!endif
!ifndef OUT_FILE
  !define OUT_FILE "dist\Yali-Setup-${VERSION}-x86_64.exe"
!endif

!define APP_SHORT_NAME "Yali"
!define APP_DISPLAY_NAME "Yali ${U+2014} Yet Another LLM Inference"
!define APP_PUBLISHER "MeoHunterr"
!define APP_URL "https://github.com/MeoHunterr/yali"
!define APP_USER_MODEL_ID "io.github.meohunterr.yali"
!define INSTALL_REG_KEY "Software\Yali"
!define UNINSTALL_REG_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Yali"

Name "${APP_DISPLAY_NAME}"
OutFile "${OUT_FILE}"
InstallDir "$LOCALAPPDATA\Programs\Yali"
InstallDirRegKey HKCU "${INSTALL_REG_KEY}" "InstallDir"
RequestExecutionLevel user
BrandingText "${APP_SHORT_NAME} ${VERSION}"

VIProductVersion "${VI_VERSION}"
VIAddVersionKey "ProductName" "${APP_DISPLAY_NAME}"
VIAddVersionKey "CompanyName" "${APP_PUBLISHER}"
VIAddVersionKey "FileDescription" "${APP_SHORT_NAME} Installer"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "GPL-3.0-only"

!define MUI_ABORTWARNING
!define MUI_ICON "${ICON_PATH}"
!define MUI_UNICON "${ICON_PATH}"
!define MUI_FINISHPAGE_RUN "$INSTDIR\yali.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Launch Yali"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_LICENSE "${LICENSE_PATH}"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

Function EnsureYaliNotRunning
  IfFileExists "$INSTDIR\yali.exe" 0 done
  retry:
    ClearErrors
    FileOpen $0 "$INSTDIR\yali.exe" a
    IfErrors locked
    FileClose $0
    Goto done
  locked:
    IfSilent silent_fail
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION \
      "Yali is currently running. Close Yali and click Retry to continue." \
      IDRETRY retry
    Abort "Installation cancelled while Yali is running."
  silent_fail:
    Abort "Cannot overwrite $INSTDIR\yali.exe while Yali is running."
  done:
FunctionEnd

Function un.EnsureYaliNotRunning
  IfFileExists "$INSTDIR\yali.exe" 0 done
  retry:
    ClearErrors
    FileOpen $0 "$INSTDIR\yali.exe" a
    IfErrors locked
    FileClose $0
    Goto done
  locked:
    IfSilent silent_fail
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION \
      "Yali is currently running. Close Yali and click Retry to uninstall." \
      IDRETRY retry
    Abort "Uninstall cancelled while Yali is running."
  silent_fail:
    Abort "Cannot remove $INSTDIR\yali.exe while Yali is running."
  done:
FunctionEnd

Function SetShortcutAppId
  Exch $0
  Push $1
  Push $2
  Push $3
  Push $4
  Push $5
  Push $6
  StrCpy $1 "${APP_USER_MODEL_ID}"
  System::Call 'shell32::SHGetPropertyStoreFromParsingName(w r0, p 0, i 2, g "{886d8eeb-8cf2-4446-8d02-cdba1dbdcf99}", *p.r2)i.r3'
  IntCmp $3 0 0 cleanup cleanup
  IntCmp $2 0 cleanup
  System::Call '*(g "{9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3}", i 5)p.r4'
  System::Call '*(&w260 r1)p.r5'
  System::Call '*(i 31, i 0, p r5, i 0)p.r6'
  System::Call '$2->6(p r4, p r6)i.r3'
  IntCmp $3 0 0 release release
  System::Call '$2->7()i.r3'
  release:
    System::Call '$2->2()'
    System::Free $6
    System::Free $5
    System::Free $4
  cleanup:
    Pop $6
    Pop $5
    Pop $4
    Pop $3
    Pop $2
    Pop $1
    Pop $0
FunctionEnd

Section "Yali (Required)" SecCore
  SectionIn RO
  SetShellVarContext current
  Call EnsureYaliNotRunning

  SetOutPath "$INSTDIR"
  File "/oname=yali.exe" "${BIN_PATH}"
  File "/oname=LICENSE" "${LICENSE_PATH}"
  File "/oname=README.md" "${README_PATH}"
  File "/oname=yali.ico" "${ICON_PATH}"

  WriteUninstaller "$INSTDIR\Uninstall.exe"

  WriteRegStr HKCU "${INSTALL_REG_KEY}" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "Software\Classes\Applications\yali.exe" "AppUserModelID" "${APP_USER_MODEL_ID}"

  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  WriteRegStr HKCU "${UNINSTALL_REG_KEY}" "DisplayName" "${APP_DISPLAY_NAME}"
  WriteRegStr HKCU "${UNINSTALL_REG_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_REG_KEY}" "Publisher" "${APP_PUBLISHER}"
  WriteRegStr HKCU "${UNINSTALL_REG_KEY}" "URLInfoAbout" "${APP_URL}"
  WriteRegStr HKCU "${UNINSTALL_REG_KEY}" "DisplayIcon" "$INSTDIR\yali.ico"
  WriteRegStr HKCU "${UNINSTALL_REG_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_REG_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL_REG_KEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL_REG_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_REG_KEY}" "NoRepair" 1
  WriteRegDWORD HKCU "${UNINSTALL_REG_KEY}" "EstimatedSize" $0
SectionEnd

Section "Start Menu Shortcut" SecStartMenu
  SetShellVarContext current
  SetOutPath "$INSTDIR"
  CreateShortcut "$SMPROGRAMS\Yali.lnk" "$INSTDIR\yali.exe" "" "$INSTDIR\yali.ico" 0
  Push "$SMPROGRAMS\Yali.lnk"
  Call SetShortcutAppId
SectionEnd

Section "Desktop Shortcut" SecDesktop
  SetShellVarContext current
  SetOutPath "$INSTDIR"
  CreateShortcut "$DESKTOP\Yali.lnk" "$INSTDIR\yali.exe" "" "$INSTDIR\yali.ico" 0
  Push "$DESKTOP\Yali.lnk"
  Call SetShortcutAppId
SectionEnd

Section "Associate .gguf files with Yali" SecGgufAssoc
  WriteRegStr HKCU "Software\Classes\.gguf" "" "Yali.GGUF"
  WriteRegStr HKCU "Software\Classes\Yali.GGUF" "" "GGUF Model File"
  WriteRegStr HKCU "Software\Classes\Yali.GGUF\DefaultIcon" "" "$INSTDIR\yali.ico,0"
  WriteRegStr HKCU "Software\Classes\Yali.GGUF\shell\open" "" "Open with Yali"
  WriteRegStr HKCU "Software\Classes\Yali.GGUF\shell\open\command" "" '"$INSTDIR\yali.exe" "%1"'
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
SectionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${SecCore} "Core Yali executable, icon, license, and uninstaller."
  !insertmacro MUI_DESCRIPTION_TEXT ${SecStartMenu} "Create a Start Menu shortcut for Yali."
  !insertmacro MUI_DESCRIPTION_TEXT ${SecDesktop} "Create a Desktop shortcut for Yali."
  !insertmacro MUI_DESCRIPTION_TEXT ${SecGgufAssoc} "Open .gguf model files directly in Yali from Explorer."
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Section "Uninstall"
  SetShellVarContext current
  Call un.EnsureYaliNotRunning

  Delete "$SMPROGRAMS\Yali.lnk"
  Delete "$DESKTOP\Yali.lnk"

  Delete "$INSTDIR\yali.exe"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\README.md"
  Delete "$INSTDIR\yali.ico"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"

  DeleteRegKey HKCU "${UNINSTALL_REG_KEY}"
  DeleteRegKey HKCU "${INSTALL_REG_KEY}"
  DeleteRegKey HKCU "Software\Classes\Applications\yali.exe"
  DeleteRegKey HKCU "Software\Classes\Yali.GGUF"

  ReadRegStr $0 HKCU "Software\Classes\.gguf" ""
  StrCmp $0 "Yali.GGUF" 0 skip_gguf_ext
    DeleteRegKey HKCU "Software\Classes\.gguf"
  skip_gguf_ext:

  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
SectionEnd
