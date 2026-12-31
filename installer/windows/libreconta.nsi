; The installer of LibreConta for one user of Windows: no administrator is needed. build.sh runs it.
Unicode true
!include MUI2.nsh
!include x64.nsh
!include WinVer.nsh
!include FileFunc.nsh
!include LogicLib.nsh

!define NAME "LibreConta"
!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\${NAME}"
; The program had another name until version 0.1.0.
!define OLD "TheOSAGA"
!define OLD_UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\${OLD}"
; Where Microsoft writes the version of WebView2, for the computer and for the user.
!define WEBVIEW "Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"

Name "${NAME}"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\${NAME}"
InstallDirRegKey HKCU "${UNINSTALL}" "InstallLocation"
RequestExecutionLevel user
SetCompressor /SOLID lzma
; The two programs are nearly the same bytes; with a dictionary over their size the second is free.
SetCompressorDictSize 64
BrandingText "${NAME} ${VERSION}"
VIProductVersion "${VERSION}.0"
VIAddVersionKey /LANG=1048 "ProductName" "${NAME}"
VIAddVersionKey /LANG=1048 "FileDescription" "Instalare ${NAME}"
VIAddVersionKey /LANG=1048 "FileVersion" "${VERSION}"
VIAddVersionKey /LANG=1048 "ProductVersion" "${VERSION}"
VIAddVersionKey /LANG=1048 "LegalCopyright" "AGPL-3.0-or-later"

!define MUI_ICON "${BUILD}\libreconta.ico"
!define MUI_UNICON "${BUILD}\libreconta.ico"
!define MUI_WELCOMEFINISHPAGE_BITMAP "${BUILD}\side.bmp"
!define MUI_ABORTWARNING
!define MUI_WELCOMEPAGE_TEXT "Se instalează LibreConta ${VERSION}, un program de contabilitate cu sursă deschisă.$\r$\n$\r$\nPrevizualizare: niciun contabil nu a verificat-o încă. Lucrați în ea alături de programul de acum și comparați.$\r$\n$\r$\nDatele stau numai pe acest calculator, în contul dvs. de Windows. Societățile din SAGA C se preiau la prima pornire."
!define MUI_LICENSEPAGE_TEXT_BOTTOM "LibreConta este software liber. Licența vă lasă să îl folosiți, să îl modificați și să îl dați mai departe."
!define MUI_LICENSEPAGE_BUTTON "Înainte >"
!define MUI_FINISHPAGE_TEXT_LARGE
!define MUI_FINISHPAGE_TEXT "LibreConta este instalat.$\r$\n$\r$\nLa prima pornire alegeți parola utilizatorului ADMIN, apoi puteți prelua societățile din SAGA C."
!define MUI_FINISHPAGE_LINK "Lipsește fereastra programului? Instalați Microsoft Edge WebView2"
!define MUI_FINISHPAGE_LINK_LOCATION "https://go.microsoft.com/fwlink/p/?LinkId=2124703"
!define MUI_PAGE_CUSTOMFUNCTION_SHOW OnlyWhenMissing
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_TEXT "Pornește LibreConta"
!define MUI_FINISHPAGE_RUN_FUNCTION Start

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_LICENSE "${BUILD}\LICENSE.txt"
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Romanian"

; Windows does not let anybody write into a program that runs.
!macro Writable FILE
  IfFileExists "${FILE}" 0 +5
  ClearErrors
  FileOpen $0 "${FILE}" a
  IfErrors busy
  FileClose $0
!macroend
; The service that an Admin made from the program. $3 is its state by the numbers of Windows: 1 is
; stopped, 4 is at work, and nothing means none, or one that starts a program of another folder.
; $1 is its command. Everybody may read this; only an administrator may change it.
!define SERVER "$INSTDIR\libreconta-server.exe"
!macro ServiceState UN
Function ${UN}ServiceState
  StrCpy $3 ""
  ReadRegStr $1 HKLM "SYSTEM\CurrentControlSet\Services\${NAME}" "ImagePath"
  StrCpy $2 $1
  StrCpy $0 $2 1
  StrCmp $0 '"' 0 +2
  StrCpy $2 $2 "" 1
  StrLen $0 "${SERVER}"
  StrCpy $2 $2 $0
  StrCmp $2 "${SERVER}" 0 none
  System::Call 'advapi32::OpenSCManagerW(p 0, p 0, i 1) p .r4'
  System::Call 'advapi32::OpenServiceW(p r4, w "${NAME}", i 4) p .r5'
  System::Call '*(i, i, i, i, i, i, i) p .r6'
  System::Call 'advapi32::QueryServiceStatus(p r5, p r6) i .r7'
  StrCmp $7 "0" +2
  System::Call '*$6(i, i .r3)'
  System::Free $6
  System::Call 'advapi32::CloseServiceHandle(p r5)'
  System::Call 'advapi32::CloseServiceHandle(p r4)'
  none:
FunctionEnd
!macroend
!insertmacro ServiceState ""
!insertmacro ServiceState "un."

; Runs a command about the service. Windows asks for an administrator only when it has to, and
; nobody is asked by a silent installer. The error flag says that it was refused.
!macro AsAdmin PROGRAM ARGUMENTS WHY
  nsExec::Exec '"${PROGRAM}" ${ARGUMENTS}'
  Pop $0
  ClearErrors
  ${If} $0 != 0
    ${If} ${Silent}
      SetErrors
    ${Else}
      MessageBox MB_OKCANCEL|MB_ICONINFORMATION "${WHY}" IDOK +3
      SetErrors
      Goto +2
      ExecShellWait "runas" "${PROGRAM}" "${ARGUMENTS}" SW_HIDE
    ${EndIf}
  ${EndIf}
!macroend

; Set while the service is stopped only for the new files.
Var Resume

Function StopService
  again:
  Call ServiceState
  StrCmp $3 "" done
  StrCmp $3 "1" done
  DetailPrint "Se oprește serviciul ${NAME}"
  ; Also when it seems refused: a service that hangs can end later, or be ended by Windows.
  StrCpy $Resume "1"
  !insertmacro AsAdmin "$SYSDIR\sc.exe" "stop ${NAME}" "LibreConta pornește odată cu calculatorul. Se oprește acum pentru toți cei care lucrează în ea și pornește din nou la sfârșitul instalării.$\r$\n$\r$\nWindows cere pentru aceasta acordul unui administrator, la oprire și la pornire."
  IfErrors refused
  ; 60 times half a second.
  StrCpy $8 0
  ${Do}
    Call ServiceState
    StrCmp $3 "1" done
    Sleep 500
    IntOp $8 $8 + 1
  ${LoopUntil} $8 >= 60
  MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Serviciul LibreConta nu s-a oprit în 30 de secunde. Rugați colegii să închidă programul, apoi încercați din nou." /SD IDCANCEL IDRETRY again
  Goto stays
  refused:
  MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "LibreConta pornește odată cu calculatorul, iar serviciul ei poate fi oprit numai cu acordul unui administrator. Fără oprire, versiunea nouă nu se poate instala.$\r$\n$\r$\nÎncercați din nou și alegeți Da la întrebarea Windows." /SD IDCANCEL IDRETRY again
  stays:
  SetErrorLevel 2
  Abort "Serviciul LibreConta este pornit"
  done:
FunctionEnd

; The service that worked before works again, with the new files or, after a failure, with the old.
Function ResumeService
  StrCmp $Resume "1" 0 done
  StrCpy $Resume ""
  ; One that still ends (3) is given another 10 seconds. One at work needs nothing.
  StrCpy $8 0
  ends:
  Call ServiceState
  StrCmp $3 "3" 0 ended
  IntOp $8 $8 + 1
  IntCmp $8 20 ended 0 ended
  Sleep 500
  Goto ends
  ended:
  StrCmp $3 "4" done
  DetailPrint "Pornește serviciul ${NAME}"
  !insertmacro AsAdmin "$SYSDIR\sc.exe" "start ${NAME}" "Fișierele sunt instalate. Serviciul LibreConta pornește din nou, cu acordul unui administrator."
  StrCpy $8 0
  ${Do}
    Call ServiceState
    StrCmp $3 "4" done
    Sleep 500
    IntOp $8 $8 + 1
  ${LoopUntil} $8 >= 10
  MessageBox MB_OK|MB_ICONEXCLAMATION "Serviciul LibreConta nu a pornit. Pornește singur la următoarea pornire a calculatorului; până atunci porniți programul din meniul Start." /SD IDOK
  done:
FunctionEnd

Function .onInstFailed
  Call ResumeService
FunctionEnd

; Where the books of the service are, when they are not in the usual folder.
Var Books

Function un.RemoveService
  again:
  Call un.ServiceState
  StrCmp $3 "" done
  ${GetOptions} $1 "--data " $Books
  DetailPrint "Se scoate serviciul ${NAME}"
  !insertmacro AsAdmin "${SERVER}" "--fara-serviciu" "LibreConta pornește odată cu calculatorul. Întâi se oprește și se scoate serviciul ei, pentru toți cei care lucrează în ea.$\r$\n$\r$\nWindows cere pentru aceasta acordul unui administrator."
  Call un.ServiceState
  StrCmp $3 "" done
  MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Serviciul LibreConta nu a fost scos: este nevoie de acordul unui administrator, iar cei care lucrează în program trebuie să îl închidă. Până atunci programul rămâne instalat." /SD IDCANCEL IDRETRY again
  SetErrorLevel 2
  Abort "Serviciul LibreConta nu a fost scos"
  done:
FunctionEnd

!macro RequireStopped UN
Function ${UN}RequireStopped
  again:
  !insertmacro Writable "$INSTDIR\LibreConta.exe"
  !if "${UN}" == ""
    Call StopService
  !else
    Call un.RemoveService
  !endif
  ; A service says that it has stopped a moment before its program ends.
  StrCpy $8 0
  ${DoWhile} $8 < 10
    IfFileExists "${SERVER}" 0 free
    ClearErrors
    FileOpen $0 "${SERVER}" a
    IfErrors 0 +4
    Sleep 500
    IntOp $8 $8 + 1
    Goto +3
    FileClose $0
    Goto free
  ${Loop}
  Goto busy
  free:
  !if "${UN}" == ""
    ReadRegStr $1 HKCU "${OLD_UNINSTALL}" "InstallLocation"
    StrCmp $1 "" done
    !insertmacro Writable "$1\theosaga.exe"
    !insertmacro Writable "$1\TheOSAGA-fereastra.exe"
  !endif
  Goto done
  busy:
  MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Programul este pornit. Închideți-l din Fișiere, Ieșire, apoi încercați din nou." /SD IDCANCEL IDRETRY again
  SetErrorLevel 2
  Abort "Programul este pornit"
  done:
FunctionEnd
!macroend
!insertmacro RequireStopped ""
!insertmacro RequireStopped "un."

; The program never stands in the folder of the books.
Function .onVerifyInstDir
  StrLen $0 "$LOCALAPPDATA\${NAME}\"
  StrCpy $1 "$INSTDIR\" $0
  StrCmp "$1" "$LOCALAPPDATA\${NAME}\" 0 +2
  Abort
  StrLen $0 "$LOCALAPPDATA\${OLD}\"
  StrCpy $1 "$INSTDIR\" $0
  StrCmp "$1" "$LOCALAPPDATA\${OLD}\" 0 +2
  Abort
FunctionEnd

Function .onInit
  ${IfNot} ${RunningX64}
  ${OrIfNot} ${AtLeastWin10}
    MessageBox MB_OK|MB_ICONSTOP "LibreConta are nevoie de Windows 10 sau mai nou, pe 64 de biți." /SD IDOK
    SetErrorLevel 3
    Abort
  ${EndIf}
  ; The same for a folder that comes from the command line or from an earlier installation.
  StrLen $0 "$LOCALAPPDATA\${NAME}\"
  StrCpy $1 "$INSTDIR\" $0
  StrCmp "$1" "$LOCALAPPDATA\${NAME}\" 0 +2
  StrCpy $INSTDIR "$LOCALAPPDATA\Programs\${NAME}"
FunctionEnd

; $2 has the version of WebView2, or nothing. This program is of 32 bits, so for the whole
; computer Windows shows it the key of WOW6432Node, which is the right one.
Function FindWebView
  ReadRegStr $2 HKLM "SOFTWARE\${WEBVIEW}" "pv"
  StrCmp $2 "0.0.0.0" 0 +2
  StrCpy $2 ""
  StrCmp $2 "" 0 +4
  ReadRegStr $2 HKCU "Software\${WEBVIEW}" "pv"
  StrCmp $2 "0.0.0.0" 0 +2
  StrCpy $2 ""
FunctionEnd

Function OnlyWhenMissing
  Call FindWebView
  StrCmp $2 "" +2
  ShowWindow $mui.FinishPage.Link ${SW_HIDE}
FunctionEnd

; The version with the old name leaves, with its shortcuts. Its uninstaller never touches the
; books; the first start of LibreConta gives their folder the new name.
Function RemoveOld
  ReadRegStr $1 HKCU "${OLD_UNINSTALL}" "InstallLocation"
  StrCmp $1 "" gone
  IfFileExists "$1\uninstall.exe" 0 gone
  ExecWait '"$1\uninstall.exe" /S _?=$1' $0
  StrCmp $0 "0" 0 gone
  Delete "$1\uninstall.exe"
  RMDir "$1"
  gone:
FunctionEnd

Function Start
  ExecShell "" "$SMPROGRAMS\${NAME}\${NAME}.lnk"
FunctionEnd

Section "LibreConta (obligatoriu)" Program
  SectionIn RO
  Call RequireStopped
  SetOutPath "$INSTDIR"
  File "${BUILD}\LibreConta.exe"
  File "${BUILD}\libreconta-server.exe"
  File "${BUILD}\WebView2Loader.dll"
  File "${BUILD}\libreconta.ico"
  File "${BUILD}\LICENSE.txt"
  File "${BUILD}\LICENTE-BIBLIOTECI.txt"
  File "${BUILD}\CITESTE-MA.txt"
  Call RemoveOld
  ; The books of the old version get the new name of their folder, as a whole. When that does not
  ; work now, the first start of the program does it, and says so when it cannot.
  IfFileExists "$LOCALAPPDATA\${NAME}\*.*" books
  IfFileExists "$LOCALAPPDATA\${OLD}\*.*" 0 +3
  Rename "$LOCALAPPDATA\${OLD}" "$LOCALAPPDATA\${NAME}"
  Goto books
  CreateDirectory "$LOCALAPPDATA\${NAME}"
  books:
  CreateDirectory "$SMPROGRAMS\${NAME}"
  ; The working folder of a shortcut is the current output folder. Not the one of the books: a
  ; folder that somebody works in cannot be renamed.
  CreateShortcut "$SMPROGRAMS\${NAME}\${NAME}.lnk" "$INSTDIR\LibreConta.exe" "" "$INSTDIR\libreconta.ico"
  CreateShortcut "$SMPROGRAMS\${NAME}\${NAME} în browser.lnk" "$INSTDIR\libreconta-server.exe" '--open --data "$LOCALAPPDATA\${NAME}"' "$INSTDIR\libreconta.ico"
  CreateShortcut "$SMPROGRAMS\${NAME}\Dosarul cu date.lnk" "$LOCALAPPDATA\${NAME}"
  CreateShortcut "$SMPROGRAMS\${NAME}\Citește-mă.lnk" "$INSTDIR\CITESTE-MA.txt"
  CreateShortcut "$SMPROGRAMS\${NAME}\Dezinstalare.lnk" "$INSTDIR\uninstall.exe"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayName" "${NAME}"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayIcon" "$INSTDIR\libreconta.ico"
  WriteRegStr HKCU "${UNINSTALL}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKCU "${UNINSTALL}" "EstimatedSize" "$0"
SectionEnd

Section "Scurtătură pe desktop" Desktop
  SetOutPath "$INSTDIR"
  CreateShortcut "$DESKTOP\${NAME}.lnk" "$INSTDIR\LibreConta.exe" "" "$INSTDIR\libreconta.ico"
SectionEnd

; Before the last page, where the program can be started: its window then finds the service.
Section "-Service"
  Call ResumeService
SectionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${Program} "Programul, licențele și scurtăturile din meniul Start."
  !insertmacro MUI_DESCRIPTION_TEXT ${Desktop} "Pornește programul de pe desktop."
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Section "Uninstall"
  Call un.RequireStopped
  Delete "$INSTDIR\LibreConta.exe"
  Delete "$INSTDIR\libreconta-server.exe"
  Delete "$INSTDIR\WebView2Loader.dll"
  Delete "$INSTDIR\libreconta.ico"
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\LICENTE-BIBLIOTECI.txt"
  Delete "$INSTDIR\CITESTE-MA.txt"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\${NAME}\${NAME}.lnk"
  Delete "$SMPROGRAMS\${NAME}\${NAME} în browser.lnk"
  Delete "$SMPROGRAMS\${NAME}\Dosarul cu date.lnk"
  Delete "$SMPROGRAMS\${NAME}\Citește-mă.lnk"
  Delete "$SMPROGRAMS\${NAME}\Dezinstalare.lnk"
  RMDir "$SMPROGRAMS\${NAME}"
  Delete "$DESKTOP\${NAME}.lnk"
  DeleteRegKey HKCU "${UNINSTALL}"
  ; What WebView2 keeps for the window: its place, the theme, widths of columns.
  RMDir /r "$LOCALAPPDATA\${NAME}-fereastra"
  ; Empty when the program never started. Books are never deleted.
  RMDir "$LOCALAPPDATA\${NAME}"
  StrCmp $Books "" 0 +3
  IfFileExists "$LOCALAPPDATA\${NAME}\*.*" 0 gone
  StrCpy $Books "$LOCALAPPDATA\${NAME}"
  MessageBox MB_OK|MB_ICONINFORMATION "Datele contabile au rămas în dosarul:$\r$\n$Books$\r$\n$\r$\nȘtergeți-l numai dacă nu mai aveți nevoie de ele." /SD IDOK
  gone:
SectionEnd
