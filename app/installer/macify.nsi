; The setup of Macify 2.0. It installs for the current user, without administrator rights, into the folder 1.5
; uses, and keeps 1.5's programs in "previous". That folder also holds Macify's local data, so only files named
; here are ever removed. Built by tools/build-installer.ps1, which defines VERSION, OUTPUT and BIN.
;
; It carries no fonts: Macify uses SF Pro when it is installed and Segoe UI otherwise. Defining FONTS (a folder
; with SF-Pro-Text-*.otf) makes a setup that installs them, for your own machine only: Apple's licence does not
; let them be passed on.

Unicode true
Name "Macify ${VERSION}"
OutFile "${OUTPUT}"
InstallDir "$LOCALAPPDATA\Macify"
RequestExecutionLevel user
SetCompressor /SOLID lzma
Icon "..\icons\icon.ico"
UninstallIcon "..\icons\icon.ico"
ShowInstDetails show
AutoCloseWindow true

!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Macify"
; the id Microsoft gives the WebView2 Runtime in its updater's list
!define WEBVIEW2_KEY "Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"

Page instfiles
UninstPage uninstConfirm
UninstPage instfiles

; the setup speaks the language of Windows when it is one of these, and English otherwise
LoadLanguageFile "${NSISDIR}\Contrib\Language files\English.nlf"
LoadLanguageFile "${NSISDIR}\Contrib\Language files\Russian.nlf"
LoadLanguageFile "${NSISDIR}\Contrib\Language files\Ukrainian.nlf"

LangString NotReplaced ${LANG_ENGLISH} "A file could not be replaced. Quit Macify and run the setup again."
LangString NotReplaced ${LANG_RUSSIAN} "Не удалось заменить файл. Выйдите из Macify и запустите установку снова."
LangString NotReplaced ${LANG_UKRAINIAN} "Не вдалося замінити файл. Вийдіть із Macify і запустіть встановлення знову."

LangString NoWebView ${LANG_ENGLISH} "The Dynamic Island needs the Microsoft Edge WebView2 Runtime, which this PC does not have. Everything else works without it.$\n$\nOpen Microsoft's download page?"
LangString NoWebView ${LANG_RUSSIAN} "Для Dynamic Island нужна среда Microsoft Edge WebView2 Runtime, а на этом компьютере её нет. Всё остальное работает без неё.$\n$\nОткрыть страницу загрузки Microsoft?"
LangString NoWebView ${LANG_UKRAINIAN} "Для Dynamic Island потрібне середовище Microsoft Edge WebView2 Runtime, а на цьому комп'ютері його немає. Усе інше працює без нього.$\n$\nВідкрити сторінку завантаження Microsoft?"

!macro Run command
  nsExec::Exec '${command}'
  Pop $0
!macroend

; An update or a removal over a running copy: first the way Quit does it (a killed Macify left its menu bar and
; Dock registered with Explorer, which then fought the next one over the work area); --quit waits for it to leave.
; taskkill is for what did not. macify-web.exe is a program of earlier versions.
!macro StopMacify
  !insertmacro Run '"$INSTDIR\macify.exe" --quit'
  !insertmacro Run 'taskkill /F /IM macify.exe'
  !insertmacro Run 'taskkill /F /IM macify-guard.exe'
  !insertmacro Run 'taskkill /F /IM macify-island.exe'
  !insertmacro Run 'taskkill /F /IM macify-web.exe'
  !insertmacro Run 'taskkill /F /IM macify-apps.exe'
  Sleep 1000
!macroend

!ifdef FONTS
!define FONTS_KEY "Software\Microsoft\Windows NT\CurrentVersion\Fonts"

; Install one font for the current user unless it is already there: registered for this user or for everyone
; (Windows names OTF fonts "... (TrueType)" or "... (OpenType)"), or present as a file in either font folder.
!macro InstallFont file face
  Push "${file}"
  Push "${face}"
  Call InstallFont
!macroend

Function InstallFont
  Exch $R1 ; face name
  Exch
  Exch $R0 ; file name
  Push $0

  ReadRegStr $0 HKCU "${FONTS_KEY}" "$R1 (TrueType)"
  StrCmp $0 "" 0 done
  ReadRegStr $0 HKCU "${FONTS_KEY}" "$R1 (OpenType)"
  StrCmp $0 "" 0 done
  ReadRegStr $0 HKLM "${FONTS_KEY}" "$R1 (TrueType)"
  StrCmp $0 "" 0 done
  ReadRegStr $0 HKLM "${FONTS_KEY}" "$R1 (OpenType)"
  StrCmp $0 "" 0 done
  IfFileExists "$WINDIR\Fonts\$R0" done
  IfFileExists "$LOCALAPPDATA\Microsoft\Windows\Fonts\$R0" done

  CreateDirectory "$LOCALAPPDATA\Microsoft\Windows\Fonts"
  CopyFiles /SILENT "$INSTDIR\fonts\$R0" "$LOCALAPPDATA\Microsoft\Windows\Fonts"
  WriteRegStr HKCU "${FONTS_KEY}" "$R1 (TrueType)" "$LOCALAPPDATA\Microsoft\Windows\Fonts\$R0"
  System::Call 'gdi32::AddFontResourceW(w "$LOCALAPPDATA\Microsoft\Windows\Fonts\$R0") i .r0'

  done:
  Pop $0
  Pop $R0
  Pop $R1
FunctionEnd
!endif

; Only the island needs the WebView2 Runtime (Windows 11 has it). Nothing is downloaded by the setup itself.
Function CheckWebView2
  SetRegView 32
  ReadRegStr $0 HKLM "${WEBVIEW2_KEY}" "pv"
  StrCmp $0 "" 0 +2
  ReadRegStr $0 HKCU "${WEBVIEW2_KEY}" "pv"
  StrCmp $0 "" missing
  StrCmp $0 "0.0.0.0" missing present
  missing:
  MessageBox MB_YESNO|MB_ICONINFORMATION "$(NoWebView)" /SD IDNO IDNO present
  ExecShell "open" "https://developer.microsoft.com/microsoft-edge/webview2/"
  present:
FunctionEnd

!macro Program name
  File "${BIN}\${name}.exe"
!macroend

Section
  !insertmacro StopMacify
  SetOutPath "$INSTDIR"

  ; the programs of the version before the first 2.0 install, to go back to
  IfFileExists "$INSTDIR\previous\macify.exe" kept
  IfFileExists "$INSTDIR\macify.exe" 0 kept
  CreateDirectory "$INSTDIR\previous"
  CopyFiles /SILENT "$INSTDIR\*.exe" "$INSTDIR\previous"
  kept:

  SetOverwrite on
  ClearErrors
  !insertmacro Program "macify"
  !insertmacro Program "macify-guard"
  !insertmacro Program "macify-island"
  !insertmacro Program "macify-apps"
  IfErrors 0 +2
  Abort "$(NotReplaced)"
  ; the web windows of 2.0's alphas 1 and 2
  Delete "$INSTDIR\macify-web.exe"
  WriteUninstaller "$INSTDIR\uninstall.exe"

!ifdef FONTS
  SetOutPath "$INSTDIR\fonts"
  File "${FONTS}\SF-Pro-Text-Medium.otf"
  File "${FONTS}\SF-Pro-Text-Semibold.otf"
  File "${FONTS}\SF-Pro-Text-Bold.otf"
  SetOutPath "$INSTDIR"
  !insertmacro InstallFont "SF-Pro-Text-Medium.otf" "SF Pro Text Medium"
  !insertmacro InstallFont "SF-Pro-Text-Semibold.otf" "SF Pro Text Semibold"
  !insertmacro InstallFont "SF-Pro-Text-Bold.otf" "SF Pro Text Bold"
  ; tell running programs the fonts changed (WM_FONTCHANGE to everyone, without waiting on a hung one)
  System::Call 'user32::SendMessageTimeoutW(p 0xffff, i 0x1D, p 0, p 0, i 2, i 1000, *p .r0)'
!endif

  CreateShortcut "$SMPROGRAMS\Macify.lnk" "$INSTDIR\macify.exe"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "Macify"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\macify.exe"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'

  Call CheckWebView2
SectionEnd

Function .onInstSuccess
  Exec '"$INSTDIR\macify.exe"'
FunctionEnd

; The WebView2 Runtime and any installed fonts stay: other programs may use them.
Section "Uninstall"
  !insertmacro StopMacify
  ; the guard may have been killed with it: do its job here, before the program is removed
  !insertmacro Run '"$INSTDIR\macify.exe" --restore'
  Delete "$INSTDIR\macify.exe"
  Delete "$INSTDIR\macify-guard.exe"
  Delete "$INSTDIR\macify-island.exe"
  Delete "$INSTDIR\macify-web.exe"
  Delete "$INSTDIR\macify-apps.exe"
  Delete "$INSTDIR\uninstall.exe"
  Delete "$SMPROGRAMS\Macify.lnk"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
  ; the login entry written by "Open at login"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Macify"
SectionEnd
