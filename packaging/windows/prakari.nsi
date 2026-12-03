!include "MUI2.nsh"

!ifndef VERSION
  !define VERSION "0.1.0"
!endif

Name "Prakari ${VERSION}"
OutFile "Prakari-Setup-windows-x86_64.exe"
InstallDir "$LOCALAPPDATA\Programs\Prakari"
RequestExecutionLevel user

!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Prakari"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

Section "Prakari Workstation & Demo Server" SecMain
  SetOutPath "$INSTDIR"
  File /r "stage\*.*"

  CreateDirectory "$SMPROGRAMS\Prakari"
  CreateShortcut "$SMPROGRAMS\Prakari\Prakari.lnk" "$INSTDIR\prakari-server.exe" "--demo"
  CreateShortcut "$SMPROGRAMS\Prakari\Uninstall Prakari.lnk" "$INSTDIR\Uninstall.exe"
  CreateShortcut "$DESKTOP\Prakari.lnk" "$INSTDIR\prakari-server.exe" "--demo"

  WriteUninstaller "$INSTDIR\Uninstall.exe"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "Prakari"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "Prakari PMS"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" "$\"$INSTDIR\Uninstall.exe$\""
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
SectionEnd

Section "Uninstall"
  Delete "$DESKTOP\Prakari.lnk"
  RMDir /r "$SMPROGRAMS\Prakari"
  RMDir /r "$INSTDIR"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
SectionEnd
