Unicode True
RequestExecutionLevel user
ManifestDPIAware true
!include "MUI2.nsh"
!include "x64.nsh"
!include "FileFunc.nsh"
!macro UpdateTask Action
  nsExec::ExecToStack '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$INSTDIR\Update-JACK.ps1" -Action ${Action}'
  Pop $0
  Pop $1
  ${If} $0 != 0
    DetailPrint "$1"
    SetErrorLevel 3
    Abort
  ${EndIf}
!macroend
!define KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\JACK"
Name "JACK"
VIProductVersion "1.0.0.0"
VIAddVersionKey "ProductName" "JACK"
VIAddVersionKey "FileDescription" "JACK"
VIAddVersionKey "InternalName" "JACK"
VIAddVersionKey "ProductVersion" "1.0.0"
VIAddVersionKey "FileVersion" "1.0.0"
VIAddVersionKey "LegalCopyright" "JACK contributors"
OutFile "..\artifacts\JACK-1.0.0-x64-Setup.exe"
InstallDir "$LOCALAPPDATA\Programs\JACK"
SetCompressor /SOLID lzma
!define MUI_ICON "..\assets\icon.ico"
!define MUI_UNICON "..\assets\icon.ico"
!define MUI_FINISHPAGE_RUN "$INSTDIR\JACK.exe"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Korean"
!insertmacro MUI_LANGUAGE "English"
Function .onInit
  ${IfNot} ${RunningX64}
    Abort
  ${EndIf}
FunctionEnd
!include "CloseJack.nsh"
Section "JACK"
  !insertmacro CloseJack
  SetShellVarContext current
  SetOutPath "$INSTDIR"
  File "..\target\release\JACK.exe"
  File "Update-JACK.ps1"
  File "..\LICENSE"
  File "..\assets\OFL.txt"
  File "..\assets\LICENSE-sds.txt"
  File "..\THIRD_PARTY_LICENSES.txt"
  File "..\THIRD_PARTY_NOTICES.md"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$SMPROGRAMS\JACK.lnk" "$INSTDIR\JACK.exe"
  WriteRegStr HKCU "${KEY}" "DisplayName" "JACK"
  WriteRegStr HKCU "${KEY}" "DisplayIcon" "$INSTDIR\JACK.exe"
  WriteRegStr HKCU "${KEY}" "DisplayVersion" "1.0.0"
  WriteRegStr HKCU "${KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "${KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${KEY}" "NoRepair" 1
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/JACK-AUTOUPDATE" $1
  ; The scheduler keeps its GUI host running through automatic upgrades.
  ; Install it on first migration and refresh it on interactive installs.
  ${If} ${Errors}
  ${OrIfNot} ${FileExists} "$INSTDIR\JACKUpdate.exe"
    File "..\target\release\JACKUpdate.exe"
    !insertmacro UpdateTask Register
  ${EndIf}
SectionEnd
Section "Uninstall"
  !insertmacro CloseJack
  SetShellVarContext current
  !insertmacro UpdateTask Remove
  ReadRegStr $0 HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "JACK"
  StrCmp $0 '"$INSTDIR\JACK.exe" --tray' 0 +2
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "JACK"
  Delete "$SMPROGRAMS\JACK.lnk"
  Delete "$INSTDIR\JACKUpdate.exe"
  Delete "$INSTDIR\Update-JACK.ps1"
  Delete "$INSTDIR\JACK.exe"
  Delete "$INSTDIR\OFL.txt"
  Delete "$INSTDIR\LICENSE-sds.txt"
  Delete "$INSTDIR\THIRD_PARTY_LICENSES.txt"
  Delete "$INSTDIR\THIRD_PARTY_NOTICES.md"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  DeleteRegKey HKCU "${KEY}"
SectionEnd
