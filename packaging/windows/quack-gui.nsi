Unicode true
Name "Quack"
OutFile "quack-gui-setup.exe"
RequestExecutionLevel user
SetCompressor /SOLID lzma
Icon "icon.ico"
UninstallIcon "icon.ico"

; Keep the per-user install path and Add/Remove Programs entry used by Tauri.
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\quack"
InstallDir "$LOCALAPPDATA\quack"
InstallDirRegKey HKCU "${UNINSTALL_KEY}" "InstallLocation"

LicenseText "Review the Quack license before installing."
LicenseData "LICENSE"
Page license
Page directory
Page instfiles
UninstPage uninstConfirm
UninstPage instfiles

Section
  SetShellVarContext current
  SetOutPath "$INSTDIR"
  File "quack-gui.exe"
  File /oname=quack-gui.ico "icon.ico"
  File /oname=quack-gui-LICENSE "LICENSE"
  File /oname=quack-gui-NOTICE "NOTICE"

  CreateShortCut "$SMPROGRAMS\Quack.lnk" "$INSTDIR\quack-gui.exe" "" "$INSTDIR\quack-gui.ico"
  IfFileExists "$DESKTOP\Quack.lnk" 0 +2
    CreateShortCut "$DESKTOP\Quack.lnk" "$INSTDIR\quack-gui.exe" "" "$INSTDIR\quack-gui.ico"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "Quack"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "ClackStack"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\quack-gui.ico"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '$"$INSTDIR\uninstall.exe$"'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "QuietUninstallString" '$"$INSTDIR\uninstall.exe$" /S'
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
SectionEnd

Section "Uninstall"
  SetShellVarContext current
  Delete "$SMPROGRAMS\Quack.lnk"
  Delete "$DESKTOP\Quack.lnk"
  Delete "$INSTDIR\quack-gui.exe"
  Delete "$INSTDIR\quack-gui.ico"
  Delete "$INSTDIR\quack-gui-LICENSE"
  Delete "$INSTDIR\quack-gui-NOTICE"
  Delete "$INSTDIR\uninstall.exe"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
  ; Defaults, sessions and other user data can share $INSTDIR.
  RMDir "$INSTDIR"
SectionEnd
