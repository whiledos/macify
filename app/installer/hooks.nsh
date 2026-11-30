; Macify installer hooks, written for Tauri's NSIS bundler (1.x) and kept for the setup of 2.0 (PLAN.md phase 4).
; The installer stops a running copy, then installs the SF Pro Text fonts the
; interface uses (only those that are not installed yet); the uninstaller stops Macify and puts the system back
; (taskbar, work area, anything a crashed run left in the rollback journal) before it removes files.

!define MACIFY_FONTS_KEY "Software\Microsoft\Windows NT\CurrentVersion\Fonts"

; Install one font for the current user unless it is already there: registered for this user or for everyone
; (Windows names OTF fonts "... (TrueType)" or "... (OpenType)"), or present as a file in either font folder.
; Stack: font file name, face name (push the file first).
Function MacifyInstallFont
  Exch $R1 ; face name
  Exch
  Exch $R0 ; file name
  Push $0

  ReadRegStr $0 HKCU "${MACIFY_FONTS_KEY}" "$R1 (TrueType)"
  StrCmp $0 "" 0 done
  ReadRegStr $0 HKCU "${MACIFY_FONTS_KEY}" "$R1 (OpenType)"
  StrCmp $0 "" 0 done
  ReadRegStr $0 HKLM "${MACIFY_FONTS_KEY}" "$R1 (TrueType)"
  StrCmp $0 "" 0 done
  ReadRegStr $0 HKLM "${MACIFY_FONTS_KEY}" "$R1 (OpenType)"
  StrCmp $0 "" 0 done
  IfFileExists "$WINDIR\Fonts\$R0" done
  IfFileExists "$LOCALAPPDATA\Microsoft\Windows\Fonts\$R0" done
  IfFileExists "$INSTDIR\fonts\$R0" 0 done

  DetailPrint "Installing font $R1"
  CreateDirectory "$LOCALAPPDATA\Microsoft\Windows\Fonts"
  CopyFiles /SILENT "$INSTDIR\fonts\$R0" "$LOCALAPPDATA\Microsoft\Windows\Fonts"
  WriteRegStr HKCU "${MACIFY_FONTS_KEY}" "$R1 (TrueType)" "$LOCALAPPDATA\Microsoft\Windows\Fonts\$R0"
  System::Call 'gdi32::AddFontResourceW(w "$LOCALAPPDATA\Microsoft\Windows\Fonts\$R0") i .r0'

  done:
  Pop $0
  Pop $R0
  Pop $R1
FunctionEnd

!macro NSIS_HOOK_PREINSTALL
  ; an update over a running copy: stop it first so its files can be replaced
  ; first the way Quit does it (a killed Macify left its menu bar and Dock registered with Explorer, which then
  ; fought the next one over the work area); taskkill only for one that does not answer
  nsExec::Exec '"$INSTDIR\macify.exe" --quit'
  nsExec::Exec 'taskkill /F /IM macify.exe'
  nsExec::Exec 'taskkill /F /IM macify-guard.exe'
  ; they leave with macify.exe; ended here only if one is stuck
  nsExec::Exec 'taskkill /F /IM macify-island.exe'
  nsExec::Exec 'taskkill /F /IM macify-web.exe'
  nsExec::Exec 'taskkill /F /IM macify-apps.exe'
!macroend

!macro NSIS_HOOK_POSTINSTALL
  Push "SF-Pro-Text-Medium.otf"
  Push "SF Pro Text Medium"
  Call MacifyInstallFont
  Push "SF-Pro-Text-Semibold.otf"
  Push "SF Pro Text Semibold"
  Call MacifyInstallFont
  Push "SF-Pro-Text-Bold.otf"
  Push "SF Pro Text Bold"
  Call MacifyInstallFont
  ; tell running programs the fonts changed (WM_FONTCHANGE to everyone, without waiting on a hung one)
  System::Call 'user32::SendMessageTimeoutW(p 0xffff, i 0x1D, p 0, p 0, i 2, i 1000, *p .r0)'
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  nsExec::Exec '"$INSTDIR\macify.exe" --quit'
  nsExec::Exec 'taskkill /F /IM macify.exe'
  nsExec::Exec 'taskkill /F /IM macify-guard.exe'
  nsExec::Exec 'taskkill /F /IM macify-island.exe'
  nsExec::Exec 'taskkill /F /IM macify-web.exe'
  nsExec::Exec 'taskkill /F /IM macify-apps.exe'
  ; the guard may have been killed with it: do its job here
  nsExec::Exec '"$INSTDIR\macify.exe" --restore'
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; the login entry written by "Open at login"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Macify"
  ; the fonts stay: other programs may use them now
!macroend
