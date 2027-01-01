; The installer for Windows, for the current user only, so no administrator is needed.
; makensis /DEXE=<path of DriveSync.exe> /DOUT=<path of the setup> installer.nsi
Unicode true
ManifestDPIAware true
SetCompressor /SOLID lzma
RequestExecutionLevel user
!include MUI2.nsh
!include LogicLib.nsh
!include nsDialogs.nsh
!include WordFunc.nsh
!include FileFunc.nsh

!define APP "DriveSync"
!define AUTHOR "Dikshant Chitara (DC27)"
!define SITE "https://github.com/dikshantchitara/DriveSync"
; The same entry that earlier versions wrote (DriveSync-Rust/src/install.rs).
!define ENTRY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP}"
!define AT_SIGN_IN "Software\Microsoft\Windows\CurrentVersion\Run"

; Off unless the user ticks it. The tests build a setup that has it on.
!ifndef SETTINGS
  !define SETTINGS "/o"
!endif

!getdllversion "${EXE}" V
!define VERSION "${V1}.${V2}.${V3}"

Name "${APP}"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\${APP}"
; A copy that is used already keeps its place, because its settings can be beside it.
InstallDirRegKey HKCU "${ENTRY}" "InstallLocation"
BrandingText "${APP} ${VERSION} by Dikshant Chitara"
VIProductVersion "${V1}.${V2}.${V3}.0"
VIAddVersionKey ProductName "${APP}"
VIAddVersionKey FileDescription "${APP} Setup"
VIAddVersionKey FileVersion "${VERSION}"
VIAddVersionKey ProductVersion "${VERSION}"
VIAddVersionKey CompanyName "${AUTHOR}"
VIAddVersionKey LegalCopyright "Copyright (c) 2026 ${AUTHOR}"

!define MUI_ICON "app.ico"
!define MUI_UNICON "app.ico"
!define MUI_WELCOMEFINISHPAGE_BITMAP "side.bmp"
!define MUI_UNWELCOMEFINISHPAGE_BITMAP "side.bmp"
!define MUI_ABORTWARNING

; The version that is installed already, or nothing.
Var Installed
Var Uninstall
Page custom ChoosePage ChooseLeave

!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfInstalled
!define MUI_WELCOMEPAGE_TITLE "${APP} ${VERSION}"
!define MUI_WELCOMEPAGE_TEXT "Copies folders from this PC to Google Drive, one way.$\r$\n$\r$\nIt is installed for you only, with shortcuts in the start menu and on the desktop. If you have it already, it is closed and updated where it is, and your settings and sign-in stay."
!define MUI_FINISHPAGE_RUN "$INSTDIR\${APP}.exe"
!define MUI_FINISHPAGE_LINK "${APP} on GitHub"
!define MUI_FINISHPAGE_LINK_LOCATION "${SITE}"
!insertmacro MUI_PAGE_WELCOME
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfInstalled
!insertmacro MUI_PAGE_LICENSE "..\LICENSE"
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfInstalled
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!define MUI_COMPONENTSPAGE_SMALLDESC
!define MUI_COMPONENTSPAGE_TEXT_TOP "Your files and everything on Google Drive always stay where they are."
!insertmacro MUI_UNPAGE_COMPONENTS
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_UNPAGE_FINISH
!insertmacro MUI_LANGUAGE "English"

Function .onInit
  ${If} ${FileExists} "$INSTDIR\${APP}.exe"
    ReadRegStr $Installed HKCU "${ENTRY}" "DisplayVersion"
  ${EndIf}
FunctionEnd

Function SkipIfInstalled
  ${If} $Installed != ""
    Abort
  ${EndIf}
FunctionEnd

Function ChoosePage
  ${If} $Installed == ""
    Abort
  ${EndIf}
  !insertmacro MUI_HEADER_TEXT "${APP} $Installed is installed" "Choose what to do."
  ${VersionCompare} "${VERSION}" "$Installed" $0
  ${If} $0 = 0
    StrCpy $1 "&Repair or reinstall ${APP}"
  ${ElseIf} $0 = 1
    StrCpy $1 "&Update ${APP} to version ${VERSION}"
  ${Else}
    StrCpy $1 "&Go back to the older version ${VERSION}"
  ${EndIf}
  nsDialogs::Create 1018
  Pop $0
  ${NSD_CreateRadioButton} 10u 12u 280u 12u "$1"
  Pop $0
  ${NSD_Check} $0
  ${NSD_SetFocus} $0
  ${NSD_CreateLabel} 22u 26u 268u 20u "Puts the app, its shortcuts and its uninstaller in place again. Your settings stay."
  Pop $0
  ${NSD_CreateRadioButton} 10u 56u 280u 12u "U&ninstall ${APP}"
  Pop $Uninstall
  ${NSD_CreateLabel} 22u 70u 268u 20u "Opens the uninstaller, which asks what to remove."
  Pop $0
  nsDialogs::Show
FunctionEnd

Function ChooseLeave
  ${NSD_GetState} $Uninstall $0
  ${If} $0 = ${BST_CHECKED}
    ; A copy that was installed before this setup existed removes itself in its own way.
    ReadRegStr $0 HKCU "${ENTRY}" "UninstallString"
    Exec $0
    Quit
  ${EndIf}
FunctionEnd

; Ends the app at $INSTDIR, and no other copy. The rclone uploads it started go on.
; The path goes through the environment, so that no character in it can end the command.
!macro CloseApp
  System::Call 'kernel32::SetEnvironmentVariable(t "SETUP_EXE", t "$INSTDIR\${APP}.exe")'
  nsExec::Exec `"$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -Command "Get-Process ${APP} -ErrorAction SilentlyContinue | Where-Object { $$_.Path -eq $$env:SETUP_EXE } | ForEach-Object { $$_.Kill(); $$_.WaitForExit(5000) }"`
  Pop $0
!macroend

Section "${APP}" Main
  SetOutPath "$INSTDIR"
  File "/oname=${APP}.part" "${EXE}"
  !insertmacro CloseApp
  Delete "$INSTDIR\${APP}.old.exe"
  Rename "$INSTDIR\${APP}.exe" "$INSTDIR\${APP}.old.exe"
  ClearErrors
  Rename "$INSTDIR\${APP}.part" "$INSTDIR\${APP}.exe"
  ${If} ${Errors}
    ; The old one has to work again.
    Rename "$INSTDIR\${APP}.old.exe" "$INSTDIR\${APP}.exe"
    Delete "$INSTDIR\${APP}.part"
    MessageBox MB_ICONSTOP "${APP} cannot be written to $INSTDIR. Close it and try again." /SD IDOK
    SetErrorLevel 2
    Abort
  ${EndIf}
  Delete "$INSTDIR\${APP}.old.exe"

  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\${APP}.lnk" "$INSTDIR\${APP}.exe" "" "" "" "" "" "Copies folders to Google Drive"
  CreateShortcut "$DESKTOP\${APP}.lnk" "$INSTDIR\${APP}.exe" "" "" "" "" "" "Copies folders to Google Drive"
  ; It may have been switched on for a copy in the Downloads folder.
  ReadRegStr $0 HKCU "${AT_SIGN_IN}" "${APP}"
  ${If} $0 != ""
    WriteRegStr HKCU "${AT_SIGN_IN}" "${APP}" '"$INSTDIR\${APP}.exe" --minimized'
  ${EndIf}

  WriteRegStr HKCU "${ENTRY}" "DisplayName" "${APP}"
  WriteRegStr HKCU "${ENTRY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${ENTRY}" "Publisher" "${AUTHOR}"
  WriteRegStr HKCU "${ENTRY}" "DisplayIcon" '"$INSTDIR\${APP}.exe"'
  WriteRegStr HKCU "${ENTRY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${ENTRY}" "URLInfoAbout" "${SITE}"
  WriteRegStr HKCU "${ENTRY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${ENTRY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${ENTRY}" "NoModify" 1
  WriteRegDWORD HKCU "${ENTRY}" "NoRepair" 1
  SectionGetSize ${Main} $0
  WriteRegDWORD HKCU "${ENTRY}" "EstimatedSize" $0

  ; The app updates itself with a silent setup, and wants to be open again afterwards.
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/RUN" $1
  ${IfNot} ${Errors}
    Exec '"$INSTDIR\${APP}.exe" --tab Settings'
  ${EndIf}
SectionEnd

Section "un.${APP}" UnMain
  SectionIn RO
  !insertmacro CloseApp
  ClearErrors
  Delete "$INSTDIR\${APP}.exe"
  ${If} ${Errors}
    MessageBox MB_ICONSTOP "${APP} is still open. Close it first, then remove it." /SD IDOK
    SetErrorLevel 2
    Abort
  ${EndIf}
  Delete "$INSTDIR\${APP}.old.exe"
  Delete "$INSTDIR\${APP}.part"
  Delete "$INSTDIR\uninstall.exe"
  ; Only goes if nothing else is in it: settings can be beside the app.
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\${APP}.lnk"
  Delete "$DESKTOP\${APP}.lnk"
  DeleteRegValue HKCU "${AT_SIGN_IN}" "${APP}"
  nsExec::Exec '"$SYSDIR\schtasks.exe" /Delete /TN DriveSync_Hourly /F'
  Pop $0
  DeleteRegKey HKCU "${ENTRY}"
SectionEnd

Section ${SETTINGS} "un.Settings and logs" UnSettings
  ; By name, because vfs-cache can hold files that have not reached Google Drive yet.
  StrCpy $0 "$LOCALAPPDATA\${APP}"
  RMDir /r "$0\logs"
  RMDir /r "$0\checksums"
  RMDir /r "$0\staging"
  Delete "$0\config.json"
  Delete "$0\exclude.txt"
  Delete "$0\rclone.exe"
  RMDir "$0\vfs-cache"
  RMDir "$0"
SectionEnd

!insertmacro MUI_UNFUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${UnMain} "The app, its shortcuts and its entry under Installed apps."
  !insertmacro MUI_DESCRIPTION_TEXT ${UnSettings} "Also the folders you chose, your Google client and the logs. Leave this off if you may install it again."
!insertmacro MUI_UNFUNCTION_DESCRIPTION_END
