; Macify installer hooks (Tauri NSIS). The uninstaller stops Macify and puts the system back
; (taskbar, work area, anything a crashed run left in the rollback journal) before it removes files.

!macro NSIS_HOOK_PREINSTALL
  ; an update over a running copy: stop it first so its files can be replaced
  nsExec::Exec 'taskkill /F /IM macify.exe'
  nsExec::Exec 'taskkill /F /IM macify-guard.exe'
!macroend

!macro NSIS_HOOK_POSTINSTALL
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  nsExec::Exec 'taskkill /F /IM macify.exe'
  nsExec::Exec 'taskkill /F /IM macify-guard.exe'
  ; the guard may have been killed with it: do its job here
  nsExec::Exec '"$INSTDIR\macify.exe" --restore'
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; the login entry written by "Open at login"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Macify"
!macroend
