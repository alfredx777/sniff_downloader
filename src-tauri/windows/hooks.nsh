!macro NSIS_HOOK_POSTINSTALL
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Veloce" "$\"$INSTDIR\veloce.exe$\" --background"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "MyIDM"
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Veloce"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "MyIDM"
!macroend
