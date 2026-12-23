; theONEBOT installer for Windows x64. Installs for the current user, no administrator.
; Built by apps/desktop/scripts/package.sh:
;   makensis -DVERSION=0.1.0 -DSTAGE=<folder with the files> -DOUT=<setup.exe> installer.nsi
Unicode true
SetCompressor /SOLID lzma

!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "x64.nsh"
!include "FileFunc.nsh"

!define UNINST "Software\Microsoft\Windows\CurrentVersion\Uninstall\theONEBOT"
!define WEBVIEW "Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"

Name "theONEBOT"
OutFile "${OUT}"
RequestExecutionLevel user
InstallDir "$LOCALAPPDATA\Programs\theONEBOT"
InstallDirRegKey HKCU "${UNINST}" "InstallLocation"
BrandingText "theONEBOT ${VERSION}"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "theONEBOT"
VIAddVersionKey "FileDescription" "theONEBOT Setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "Copyright 2026 The theONEBOT Authors. Apache-2.0."

; Plain names from here on: on Windows, File refuses a path with "/" in it.
!cd "${STAGE}"
!define MUI_ICON "theonebot.ico"
!define MUI_UNICON "theonebot.ico"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\theonebot.exe"
!insertmacro MUI_PAGE_LICENSE "LICENSE.txt"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "PortugueseBR"

LangString Need64 ${LANG_ENGLISH} "theONEBOT needs 64-bit Windows."
LangString Need64 ${LANG_PORTUGUESEBR} "O theONEBOT precisa do Windows de 64 bits."
LangString CloseApp ${LANG_ENGLISH} "theONEBOT is open. Close its window, then click Retry."
LangString CloseApp ${LANG_PORTUGUESEBR} "O theONEBOT está aberto. Feche a janela dele e clique em Repetir."
LangString NeedWebView ${LANG_ENGLISH} "theONEBOT shows its window with Microsoft Edge WebView2, which is missing on this computer. Open Microsoft's download page now?"
LangString NeedWebView ${LANG_PORTUGUESEBR} "O theONEBOT mostra a janela com o Microsoft Edge WebView2, que falta neste computador. Abrir agora a página de download da Microsoft?"

; A running .exe cannot be opened for writing. Ask, never kill: agents may be at work.
!macro WAIT_CLOSED FILE
  ${If} ${FileExists} "$INSTDIR\${FILE}"
    ${Do}
      ClearErrors
      FileOpen $0 "$INSTDIR\${FILE}" a
      ${IfNot} ${Errors}
        FileClose $0
        ${ExitDo}
      ${EndIf}
      MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(CloseApp)" /SD IDCANCEL IDRETRY +3
      SetErrorLevel 2
      Quit
    ${Loop}
  ${EndIf}
!macroend

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_OK|MB_ICONSTOP "$(Need64)" /SD IDOK
    Abort
  ${EndIf}
FunctionEnd

Section
  !insertmacro WAIT_CLOSED "theonebot.exe"
  !insertmacro WAIT_CLOSED "nexus-daemon.exe"
  SetOutPath "$INSTDIR"
  File "theonebot.exe"
  File "nexus-daemon.exe"
  File "theonebot.ico"
  File "LICENSE.txt"
  File "NOTICE.txt"
  File "THIRD-PARTY-LICENSES.txt"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\theONEBOT.lnk" "$INSTDIR\theonebot.exe" "" "$INSTDIR\theonebot.ico"

  WriteRegStr HKCU "Software\Classes\theonebot" "" "URL:theONEBOT"
  WriteRegStr HKCU "Software\Classes\theonebot" "URL Protocol" ""
  WriteRegStr HKCU "Software\Classes\theonebot\DefaultIcon" "" '"$INSTDIR\theonebot.exe",0'
  WriteRegStr HKCU "Software\Classes\theonebot\shell\open\command" "" '"$INSTDIR\theonebot.exe" "%1"'

  WriteRegStr HKCU "${UNINST}" "DisplayName" "theONEBOT"
  WriteRegStr HKCU "${UNINST}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINST}" "DisplayIcon" "$INSTDIR\theonebot.ico"
  WriteRegStr HKCU "${UNINST}" "Publisher" "theONEBOT"
  WriteRegStr HKCU "${UNINST}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINST}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINST}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINST}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKCU "${UNINST}" "EstimatedSize" "$0"

  ReadRegStr $0 HKLM "SOFTWARE\${WEBVIEW}" "pv"
  ${If} $0 == ""
    ReadRegStr $0 HKCU "Software\${WEBVIEW}" "pv"
  ${EndIf}
  ${If} $0 == ""
  ${OrIf} $0 == "0.0.0.0"
    MessageBox MB_YESNO|MB_ICONQUESTION "$(NeedWebView)" /SD IDNO IDNO +2
    ExecShell "open" "https://developer.microsoft.com/microsoft-edge/webview2/#download"
  ${EndIf}
SectionEnd

; Your data in %LOCALAPPDATA%\theONEBOT stays: sessions, settings, approvals.
Section "Uninstall"
  !insertmacro WAIT_CLOSED "theonebot.exe"
  !insertmacro WAIT_CLOSED "nexus-daemon.exe"
  Delete "$INSTDIR\theonebot.exe"
  Delete "$INSTDIR\nexus-daemon.exe"
  Delete "$INSTDIR\theonebot.ico"
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\NOTICE.txt"
  Delete "$INSTDIR\THIRD-PARTY-LICENSES.txt"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\theONEBOT.lnk"
  DeleteRegKey HKCU "Software\Classes\theonebot"
  DeleteRegKey HKCU "${UNINST}"
SectionEnd
