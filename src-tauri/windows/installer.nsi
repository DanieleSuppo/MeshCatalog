; SPDX-License-Identifier: MIT
; MeshCatalog's PE-only template. Input names follow tauri-bundler 2.10.6
; (Tauri CLI 2.12.6); this is not a copy of the upstream installer.
Unicode true
ManifestDPIAware true
RequestExecutionLevel user
SetCompressor /SOLID lzma

!include MUI2.nsh
!include FileFunc.nsh
!include LogicLib.nsh
!include x64.nsh
!include Win\COM.nsh

!define PRODUCT "{{product_name}}"
!define APP "{{main_binary_name}}.exe"
!define REMOVE "Uninstall.exe"
!define PROGRAMS "$PROFILE\AppData\Roaming\Microsoft\Windows\Start Menu\Programs"
!define KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${PRODUCT}"
!define OWNER "MeshCatalog.NSIS.CurrentUser.1"
!define WVKEY "Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"
!define WVFILE "MicrosoftEdgeWebview2Setup.exe"

!if "{{arch}}" != "x64"
  !error "MeshCatalog setup requires an x64 app."
!endif
!if "{{install_mode}}" != "currentUser"
  !error "MeshCatalog setup requires currentUser."
!endif
!if "${PRODUCT}" != "MeshCatalog"
  !error "Unexpected MeshCatalog product name."
!endif
!if "${APP}" != "meshcatalog-app.exe"
  !error "Unexpected MeshCatalog executable name."
!endif
!if "{{bundle_id}}" != "MeshCatalog"
  !error "Unexpected MeshCatalog bundle identifier."
!endif
!if "{{install_webview2_mode}}" != "downloadBootstrapper"
  !error "MeshCatalog setup requires the Microsoft WebView2 download."
!endif

Name "${PRODUCT}"
OutFile "{{out_file}}"
VIProductVersion "{{version_with_build}}"
VIAddVersionKey /LANG=1040 "ProductName" "${PRODUCT}"
VIAddVersionKey /LANG=1040 "FileDescription" "Installazione di ${PRODUCT}"
VIAddVersionKey /LANG=1040 "LegalCopyright" "{{copyright}}"
VIAddVersionKey /LANG=1040 "FileVersion" "{{version}}"
VIAddVersionKey /LANG=1040 "ProductVersion" "{{version}}"
{{#if installer_icon}}
!define MUI_ICON "{{installer_icon}}"
{{/if}}
{{#if uninstaller_sign_cmd}}
!uninstfinalize '{{uninstaller_sign_cmd}}'
{{/if}}

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Italian"

Var Shortcut
Var Owned
Var AppExists
Var Lock
Var StageLock

!macro Fail message
  SetErrorLevel 2
  MessageBox MB_OK|MB_ICONSTOP "${message}" /SD IDOK
  Abort
!macroend

; REG_SZ only, with bounded, NUL-terminated output. A malformed value is not a
; missing value. The only paths accepted are built locally, never read from it.
!macro ReadRegistration name
  IntOp $7 ${NSIS_MAX_STRLEN} * 2
  System::Call 'advapi32::RegGetValueW(p r8, p 0, w "${name}", i 0x20000002, p 0, w .r0, *i r7) i.r7'
!macroend

!macro CheckRegistration name expected
  !insertmacro ReadRegistration "${name}"
  ${If} $7 == 2
    ${If} $9 == 1
      Goto conflict
    ${EndIf}
  ${ElseIf} $7 != 0
  ${OrIf} $0 != ${expected}
    Goto conflict
  ${EndIf}
!macroend

; Use the same guards in the setup and the uninstaller. Return attributes in $1,
; or -1 only for not found. Never inspect a child until its parents are checked.
!macro Guards prefix
Function ${prefix}ReadAttributes
  System::Call 'kernel32::GetFileAttributesW(w r0) i.r1 ?e'
  Pop $2
  ${If} $1 = -1
    ${If} $2 != 2
    ${AndIf} $2 != 3
      Goto unsafe
    ${EndIf}
  ${Else}
    IntOp $2 $1 & 0x441400 ; reparse, offline or recall
    ${If} $2 != 0
      Goto unsafe
    ${EndIf}
  ${EndIf}
  Return
unsafe:
  !insertmacro Fail "Percorso non sicuro o non accessibile. Nessuna destinazione alternativa consentita."
FunctionEnd

; For existing directories, reject DOS aliases and hold handles without share-delete
; until the process exits (except the program directory lock released before RMDir).
; Missing directories are permitted only below a validated fixed drive root.
Function ${prefix}CheckDirectory
  ; Unlike the NSIS instruction, this lexical check also works before first install.
  System::Call 'kernel32::GetFullPathNameW(w r0, i ${NSIS_MAX_STRLEN}, w .r1, p 0) i.r2'
  ${If} $2 == 0
  ${OrIf} $1 != $0
  ${OrIf} $2 > 220
    Goto unsafe
  ${EndIf}
  StrCpy $1 $0 2 1
  ${If} $1 != ":\"
    Goto unsafe
  ${EndIf}
  ${If} $2 > 3
    Push $0
    ${${prefix}GetParent} "$0" $0
    ${If} $0 == ""
      Goto unsafe
    ${EndIf}
    StrLen $1 $0
    ${If} $1 == 2
      StrCpy $0 "$0\"
    ${EndIf}
    Call ${prefix}CheckDirectory
    Pop $0
  ${Else}
    System::Call 'kernel32::GetDriveTypeW(w r0) i.r1'
    ${If} $1 != 3
      Goto unsafe
    ${EndIf}
  ${EndIf}
  Call ${prefix}ReadAttributes
  ${If} $1 == -1
    Return
  ${EndIf}
  IntOp $1 $1 & 0x10
  ${If} $1 == 0
    Goto unsafe
  ${EndIf}
  ; Request list access so Windows enforces the share mask, but never enumerate.
  System::Call 'kernel32::CreateFileW(w r0, i 0x81, i 3, p 0, i 3, i 0x02200000, p 0) p.r2'
  ${If} $2 P= -1
    Goto unsafe
  ${EndIf}
  System::Alloc 8
  Pop $3
  System::Call 'kernel32::GetFileInformationByHandleEx(p r2, i 9, p r3, i 8) i.r4'
  System::Call '*$3(i.r1)'
  System::Free $3
  IntOp $1 $1 & 0x441410
  ${If} $4 == 0
  ${OrIf} $1 <> 0x10
    Goto unsafe
  ${EndIf}
  System::Call 'kernel32::GetFinalPathNameByHandleW(p r2, w .r3, i ${NSIS_MAX_STRLEN}, i 0) i.r4'
  ${If} $4 == 0
  ${OrIf} $3 != "\\?\$0"
    Goto unsafe
  ${EndIf}
  ${If} $0 == $INSTDIR
    ${If} $Lock != ""
      System::Call 'kernel32::CloseHandle(p $Lock)'
    ${EndIf}
    StrCpy $Lock $2
  ${ElseIf} $0 == $PLUGINSDIR
    StrCpy $StageLock $2
  ${EndIf}
  Return
unsafe:
  !insertmacro Fail "La cartella di installazione o del menu Start non è sicura."
FunctionEnd

; Never overwrite through a hard link. No path is used as input from the registry.
Function ${prefix}CheckFile
  Call ${prefix}ReadAttributes
  ${If} $1 == -1
    Return
  ${EndIf}
  IntOp $1 $1 & 0x10
  ${If} $1 != 0
    Goto unsafe
  ${EndIf}
  System::Call 'kernel32::CreateFileW(w r0, i 0x80, i 7, p 0, i 3, i 0x00200000, p 0) p.r2'
  ${If} $2 P= -1
    Goto unsafe
  ${EndIf}
  System::Alloc 52
  Pop $3
  System::Call 'kernel32::GetFileInformationByHandle(p r2, p r3) i.r4'
  System::Call '*$3(i.r1,i,i,i,i,i,i,i,i,i,i.r5)'
  System::Free $3
  System::Call 'kernel32::CloseHandle(p r2)'
  IntOp $1 $1 & 0x441410
  ${If} $4 == 0
  ${OrIf} $1 != 0
  ${OrIf} $5 != 1
    Goto unsafe
  ${EndIf}
  StrCpy $1 0
  Return
unsafe:
  !insertmacro Fail "File non sicuro o in uso. Chiudi MeshCatalog normalmente e riprova."
FunctionEnd

; Probe only the installed image. Never shut down a process or schedule a deletion.
Function ${prefix}CheckAppClosed
  ${If} $AppExists == 0
    Return
  ${EndIf}
  System::Alloc 66
  Pop $4
  System::Call 'rstrtmgr::RmStartSession(*i .r5, i 0, p r4) i.r6'
  System::Free $4
  ${If} $6 == 0
    System::Call '*(&w${NSIS_MAX_STRLEN} "$INSTDIR\${APP}") p.r4'
    System::Call 'rstrtmgr::RmRegisterResources(i r5, i 1, *p r4, i 0, p 0, i 0, p 0) i.r6'
    System::Free $4
    ${If} $6 == 0
      System::Call 'rstrtmgr::RmGetList(i r5, *i .r4, *i 0, p 0, *i 0) i.r6'
    ${EndIf}
    System::Call 'rstrtmgr::RmEndSession(i r5)'
  ${EndIf}
  ${If} $6 != 0
    !insertmacro Fail "MeshCatalog è in uso o non è possibile verificarne la chiusura. Chiudilo normalmente e riprova."
  ${EndIf}
FunctionEnd

; Reject a pre-existing shortcut unless it points to this installation. Read the
; raw target without Resolve (which could contact a disconnected or remote host).
Function ${prefix}CheckShortcut
  StrCpy $0 $Shortcut
  Call ${prefix}CheckFile
  ${If} $1 == -1
    Return
  ${EndIf}
  ${If} $Owned != 1
    Goto conflict
  ${EndIf}
  StrCpy $4 ""
  !insertmacro ComHlpr_CreateInProcInstance ${CLSID_ShellLink} ${IID_IShellLink} r0 ""
  ${If} $0 P<> 0
    ${IUnknown::QueryInterface} $0 '("${IID_IPersistFile}",.r1)'
    ${If} $1 P<> 0
      ${IPersistFile::Load} $1 '("$Shortcut",0).r2'
      ${If} $2 == 0
        System::Call '$0->10(w .r3, i ${NSIS_MAX_STRLEN}) i.r2'
        ${If} $2 == 0
        ${AndIf} $3 == ""
          System::Call '$0->3(w .r4, i ${NSIS_MAX_STRLEN}, p 0, i 4) i.r2'
          ${If} $2 != 0
            StrCpy $4 ""
          ${EndIf}
        ${EndIf}
      ${EndIf}
      ${IUnknown::Release} $1 ""
    ${EndIf}
    ${IUnknown::Release} $0 ""
  ${EndIf}
  ${If} $4 == "$INSTDIR\${APP}"
    Return
  ${EndIf}
conflict:
  !insertmacro Fail "Il collegamento MeshCatalog nel menu Start appartiene a un'altra installazione."
FunctionEnd

Function ${prefix}CheckDestination
  ; HKCU uninstall entries are shared across WOW64 views; check both HKLM views.
  StrCpy $Owned 0
  System::Call 'advapi32::RegOpenKeyExW(p 0x80000002, w "${KEY}", i 0, i 0x20119, *p .r1) i.r0'
  ${If} $0 != 2
    Goto conflict
  ${EndIf}
  System::Call 'advapi32::RegOpenKeyExW(p 0x80000002, w "${KEY}", i 0, i 0x20219, *p .r1) i.r0'
  ${If} $0 != 2
    Goto conflict
  ${EndIf}
  System::Call 'advapi32::RegOpenKeyExW(p 0x80000001, w "${KEY}", i 0, i 0x2001B, *p .r8) i.r0'
  ${If} $0 == 0
    StrCpy $9 1
    !insertmacro CheckRegistration "MeshCatalogOwner" '"${OWNER}:$INSTDIR"'
    !insertmacro ReadRegistration "DisplayName"
    ${If} $7 == 2
      ; An unpublished setup can be retried after a write failure.
      StrCpy $9 0
    ${ElseIf} $7 != 0
    ${OrIf} $0 != "${PRODUCT}"
      Goto conflict
    ${EndIf}
    !insertmacro CheckRegistration "InstallLocation" '$INSTDIR'
    StrCpy $6 '$\"$INSTDIR\${REMOVE}$\"'
    !insertmacro CheckRegistration "UninstallString" $6
    !insertmacro CheckRegistration "DisplayIcon" '"$INSTDIR\${APP}"'
    !insertmacro ReadRegistration "QuietUninstallString"
    ${If} $7 != 2
      Goto conflict
    ${EndIf}
    System::Call 'advapi32::RegQueryInfoKeyW(p r8, p 0, p 0, p 0, *i .r1, p 0, p 0, p 0, p 0, p 0, p 0, p 0) i.r0'
    System::Call 'advapi32::RegCloseKey(p r8)'
    ${If} $0 != 0
    ${OrIf} $1 != 0
      Goto conflict
    ${EndIf}
    StrCpy $Owned 1
  ${ElseIf} $0 != 2
    Goto conflict
  ${EndIf}

  StrCpy $0 $INSTDIR
  Call ${prefix}CheckDirectory
  ${If} $1 != -1
  ${AndIf} $Owned != 1
    Goto conflict
  ${EndIf}
  StrCpy $0 "$INSTDIR\${APP}"
  Call ${prefix}CheckFile
  StrCpy $AppExists 0
  ${If} $1 != -1
    StrCpy $AppExists 1
  ${EndIf}
  StrCpy $0 "$INSTDIR\${REMOVE}"
  Call ${prefix}CheckFile
  StrCpy $0 "${PROGRAMS}"
  Call ${prefix}CheckDirectory
  ${If} $1 == -1
    Goto conflict
  ${EndIf}
  Call ${prefix}CheckShortcut
  Call ${prefix}CheckAppClosed
  Return
conflict:
  !insertmacro Fail "Installazione MeshCatalog non riconosciuta o in conflitto con quella corrente. Nessun file verrà sostituito."
FunctionEnd

Function ${prefix}InitScope
  SetShellVarContext current
  SetRegView 32
  ${If} $SMPROGRAMS != "${PROGRAMS}"
    !insertmacro Fail "La cartella Programmi del menu Start non è nella posizione prevista per questo utente."
  ${EndIf}
  StrCpy $Shortcut "${PROGRAMS}\${PRODUCT}.lnk"
  ${IfNot} ${IsNativeAMD64}
    !insertmacro Fail "MeshCatalog richiede Windows x64."
  ${EndIf}
  ; Hold the mutex until exit, including while checking or installing WebView2.
  System::Call 'kernel32::CreateMutexW(p 0, i 0, w "Global\${OWNER}") p.r0 ?e'
  Pop $1
  ${If} $0 == 0
  ${OrIf} $1 == 183
    !insertmacro Fail "È già in corso un'installazione o rimozione di MeshCatalog. Riprova dopo averla chiusa."
  ${EndIf}
FunctionEnd
!macroend

!insertmacro Guards ""
!insertmacro Guards "un."

Function .onInit
  Call InitScope
  ; NSIS may have parsed /D= before .onInit. Never use that value.
  StrCpy $INSTDIR "$LOCALAPPDATA\Programs\${PRODUCT}"
  Call CheckDestination
FunctionEnd

Function un.onInit
  Call un.InitScope
  ${If} $INSTDIR != "$LOCALAPPDATA\Programs\${PRODUCT}"
    !insertmacro Fail "Percorso di disinstallazione non riconosciuto."
  ${EndIf}
  StrCpy $INSTDIR "$LOCALAPPDATA\Programs\${PRODUCT}"
  Call un.CheckDestination
  ${If} $Owned != 1
    !insertmacro Fail "La registrazione di MeshCatalog non appartiene a questo utente o percorso."
  ${EndIf}
FunctionEnd

; Microsoft documents the Evergreen-specific pv value in the 32-bit view.
; Accept four numeric components, not a version of Edge or an all-zero value.
Function ValidWebViewVersion
  StrCpy $1 0 ; dots
  StrCpy $2 0 ; position
  StrCpy $3 0 ; digits in the component
  StrCpy $4 0 ; any nonzero digit
  loop:
    StrCpy $5 $0 1 $2
    ${If} $5 == ""
      ${If} $1 == 3
      ${AndIf} $3 > 0
      ${AndIf} $4 == 1
        StrCpy $0 1
        Return
      ${EndIf}
      Goto invalid
    ${ElseIf} $5 == "."
      ${If} $3 == 0
        Goto invalid
      ${EndIf}
      IntOp $1 $1 + 1
      StrCpy $3 0
    ${Else}
      IntFmt $6 "%u" $5
      StrCmp $5 $6 +2
        Goto invalid
      ${IfThen} $6 != 0 ${|} StrCpy $4 1 ${|}
      IntOp $3 $3 + 1
      ${IfThen} $3 > 5 ${|} Goto invalid ${|}
    ${EndIf}
    IntOp $2 $2 + 1
    Goto loop
  invalid:
    StrCpy $0 0
FunctionEnd

Function DetectWebView2
  SetRegView 32
  ReadRegStr $0 HKCU "${WVKEY}" "pv"
  Call ValidWebViewVersion
  ${If} $0 != 1
    ReadRegStr $0 HKLM "${WVKEY}" "pv"
    Call ValidWebViewVersion
  ${EndIf}
FunctionEnd

Function InstallMicrosoftBootstrapper
  InitPluginsDir
  StrCpy $0 $PLUGINSDIR
  Call CheckDirectory
  ${If} $1 == -1
    StrCpy $0 "error"
    Return
  ${EndIf}
  ; Pass the path as data, not PowerShell code. Keep the executable open without
  ; write/delete sharing between Authenticode validation and process creation.
  System::Call 'kernel32::SetEnvironmentVariableW(w "MC_WEBVIEW2_SETUP", w "$PLUGINSDIR\${WVFILE}") i.r0'
  ${If} $0 == 0
    System::Call 'kernel32::CloseHandle(p $StageLock)'
    StrCpy $0 "error"
    Return
  ${EndIf}
  SetOutPath "$SYSDIR"
  StrCpy $0 '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -Command "'
  StrCpy $0 '$0$$ErrorActionPreference=$\'Stop$\'; $$p=$$env:MC_WEBVIEW2_SETUP; [Net.ServicePointManager]::SecurityProtocol=3072; '
  StrCpy $0 '$0if (Test-Path -LiteralPath $$p) { exit 1 }; $$r=Invoke-WebRequest -UseBasicParsing -TimeoutSec 120 -Uri $\'https://go.microsoft.com/fwlink/p/?LinkId=2124703$\' -OutFile $$p -PassThru; if ($$r.BaseResponse.ResponseUri.Scheme -ne $\'https$\') { exit 1 }; '
  StrCpy $0 '$0$$f=[IO.File]::Open($$p,$\'Open$\',$\'Read$\',$\'Read$\'); try { $$s=Get-AuthenticodeSignature -LiteralPath $$p; '
  StrCpy $0 '$0if ($$s.Status -ne $\'Valid$\' -or $$s.SignerCertificate.GetNameInfo(0,$$false) -ne $\'Microsoft Corporation$\') { exit 1 }; '
  StrCpy $0 '$0exit (Start-Process -FilePath $$p -ArgumentList $\'/install {{webview2_installer_args}}$\' -Wait -PassThru).ExitCode } finally { $$f.Dispose() }"'
  nsExec::Exec '$0'
  Pop $0
  System::Call 'kernel32::SetEnvironmentVariableW(w "MC_WEBVIEW2_SETUP", p 0)'
  Delete "$PLUGINSDIR\${WVFILE}"
  System::Call 'kernel32::CloseHandle(p $StageLock)'
FunctionEnd

Function EnsureWebView2
  Call DetectWebView2
  ${If} $0 == 1
    Return
  ${EndIf}
  DetailPrint "Installazione di Microsoft Edge WebView2…"
  Call InstallMicrosoftBootstrapper
  ${If} $0 == 0
    Call DetectWebView2
    ${If} $0 == 1
      Return
    ${EndIf}
  ${EndIf}
  SetErrorLevel 2
  MessageBox MB_OK|MB_ICONSTOP "Impossibile installare Microsoft Edge WebView2. Controlla la connessione e riesegui questo programma di installazione." /SD IDOK
  Abort
FunctionEnd

Section "Install"
  Call CheckDestination
  Call EnsureWebView2
  Call CheckDestination
  ; Reserve ownership before copying, but publish to Windows only after success.
  ClearErrors
  WriteRegStr HKCU "${KEY}" "MeshCatalogOwner" "${OWNER}:$INSTDIR"
  IfErrors failed
  SetOutPath "$INSTDIR"
  IfErrors failed
  Call CheckDestination
  ; Delete only the validated leaves before writing; never truncate old links.
  ClearErrors
  Delete "$INSTDIR\${APP}"
  IfErrors failed
  Delete "$INSTDIR\${REMOVE}"
  IfErrors failed
  SetOverwrite try
  File /oname=${APP} "{{main_binary_path}}"
  IfErrors failed
  WriteUninstaller "$INSTDIR\${REMOVE}"
  IfErrors failed
  Delete "$Shortcut"
  IfErrors failed
  CreateShortCut "$Shortcut" "$INSTDIR\${APP}" "" "$INSTDIR\${APP}" 0
  IfErrors failed
  WriteRegStr HKCU "${KEY}" "InstallLocation" "$INSTDIR"
  IfErrors failed
  WriteRegStr HKCU "${KEY}" "UninstallString" '$\"$INSTDIR\${REMOVE}$\"'
  IfErrors failed
  WriteRegStr HKCU "${KEY}" "DisplayIcon" "$INSTDIR\${APP}"
  IfErrors failed
  WriteRegStr HKCU "${KEY}" "DisplayVersion" "{{version}}"
  IfErrors failed
  WriteRegDWORD HKCU "${KEY}" "NoModify" 1
  IfErrors failed
  WriteRegDWORD HKCU "${KEY}" "NoRepair" 1
  IfErrors failed
  WriteRegStr HKCU "${KEY}" "DisplayName" "${PRODUCT}"
  IfErrors failed
  Goto done
failed:
  !insertmacro Fail "Installazione non completata. Chiudi MeshCatalog normalmente, controlla spazio e permessi, poi riesegui il programma."
done:
SectionEnd

Section "Uninstall"
  Call un.CheckDestination
  ${If} $Owned != 1
    Goto failed
  ${EndIf}
  SetOutPath "$SYSDIR"
  ClearErrors
  Delete "$INSTDIR\${APP}"
  IfErrors failed
  Delete "$Shortcut"
  IfErrors failed
  ; RegDeleteKeyW fails if the key has subkeys rather than deleting them.
  System::Call 'advapi32::RegDeleteKeyW(p 0x80000001, w "${KEY}") i.r0'
  ${If} $0 != 0
    Goto failed
  ${EndIf}
  Delete "$INSTDIR\${REMOVE}"
  IfErrors failed
  ${If} $Lock != ""
    System::Call 'kernel32::CloseHandle(p $Lock)'
  ${EndIf}
  ; Leave unknown files and directories alone. This is intentionally nonrecursive.
  RMDir "$INSTDIR"
  ClearErrors
  Goto done
failed:
  !insertmacro Fail "Rimozione non completata. Chiudi MeshCatalog normalmente e riprova."
done:
SectionEnd
