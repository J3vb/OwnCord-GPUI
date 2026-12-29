; The Windows installer (D-364): for one user, without administrator rights.
;
;   makensis -DVERSION=1.2.3 -DARCH=<x64 or arm64> -DAPP_DIR=<folder> -DOUTFILE=<file> installer.nsi
;
; APP_DIR holds owncord-native.exe, LICENSE.txt and third-party-notices.html.
;
; Arguments of the installer:
;   /S       no window at all
;   /P       only a progress window, which closes by itself
;   /UPDATE  the app started this and is closing: wait for it
;   /R       with /S or /P: start the app at the end, the old one when the
;            new one could not be put in place
;   /D=path  the folder (the last argument, without quotes)

Unicode true
ManifestDPIAware true
ManifestSupportedOS Win10
RequestExecutionLevel user
SetCompressor /SOLID lzma
AllowSkipFiles off

!include MUI2.nsh
!include FileFunc.nsh
!include LogicLib.nsh
!include nsDialogs.nsh
!include WinVer.nsh
!include x64.nsh
!include Win\COM.nsh
!include Win\Propkey.nsh

!define NAME "OwnCord (Native)"
!define EXE "owncord-native.exe"
!define APP_ID "com.owncord.native"
!define SCHEME "owncord-next"
!define DATA_FOLDER "OwnCordNative"
!define RUN_VALUE "OwnCordNative"
!define PAGE "https://github.com/J3vb/OwnCord-GPUI"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP_ID}"
!define RUN_KEY "Software\Microsoft\Windows\CurrentVersion\Run"
!define APPROVED_KEY "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"

Name "${NAME}"
OutFile "${OUTFILE}"
BrandingText "${NAME} ${VERSION}"
InstallDir "$LOCALAPPDATA\Programs\${DATA_FOLDER}"
InstallDirRegKey HKCU "${UNINSTALL_KEY}" "InstallLocation"

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${NAME}"
VIAddVersionKey "FileDescription" "${NAME} installer"
VIAddVersionKey "CompanyName" "OwnCord"
VIAddVersionKey "LegalCopyright" "AGPL-3.0"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"

Var Update
Var Passive
Var Start
Var ForgetBox
Var Forget

!define MUI_ICON "../../app/owncord-app/assets/icon.ico"
!define MUI_UNICON "../../app/owncord-app/assets/icon.ico"
!define MUI_ABORTWARNING

!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipWhenPassive
!insertmacro MUI_PAGE_WELCOME
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipWhenPassive
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\${EXE}"
!define MUI_FINISHPAGE_SHOWREADME
!define MUI_FINISHPAGE_SHOWREADME_TEXT "Create a desktop shortcut"
!define MUI_FINISHPAGE_SHOWREADME_NOTCHECKED
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION DesktopShortcut
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipWhenPassive
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
UninstPage custom un.DataPage un.DataPageLeave
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

Function SkipWhenPassive
  ${If} $Passive = 1
    Abort
  ${EndIf}
FunctionEnd

; Whether the command line has the argument.
!macro HasArgument name result
  ${GetParameters} $R0
  ClearErrors
  ${GetOptions} $R0 "${name}" $R1
  ${If} ${Errors}
    StrCpy ${result} 0
  ${Else}
    StrCpy ${result} 1
  ${EndIf}
!macroend

Function .onInit
  ${IfNot} ${AtLeastWin10}
    MessageBox MB_ICONSTOP "OwnCord needs Windows 10 or newer." /SD IDOK
    SetErrorLevel 1
    Quit
  ${EndIf}
  ${IfNot} ${RunningX64}
  ${AndIfNot} ${IsNativeARM64}
    MessageBox MB_ICONSTOP "OwnCord needs a 64-bit Windows." /SD IDOK
    SetErrorLevel 1
    Quit
  ${EndIf}
!if "${ARCH}" == "arm64"
  ${IfNot} ${IsNativeARM64}
    MessageBox MB_ICONSTOP "This OwnCord is for Windows on ARM. This PC needs the x64 one." /SD IDOK
    SetErrorLevel 1
    Quit
  ${EndIf}
!endif
  SetRegView 64
  !insertmacro HasArgument "/UPDATE" $Update
  !insertmacro HasArgument "/P" $Passive
  !insertmacro HasArgument "/R" $Start
FunctionEnd

; The app's file stays locked until Windows has taken its process down, also
; when the app only lives in the tray. An update waits up to 30 seconds; a
; person is asked to close the app.
!macro WaitForTheApp un
Function ${un}WaitForTheApp
  StrCpy $R9 0
  ${Do}
    ${IfNot} ${FileExists} "$INSTDIR\${EXE}"
      ${ExitDo}
    ${EndIf}
    ClearErrors
    FileOpen $R8 "$INSTDIR\${EXE}" a
    ${IfNot} ${Errors}
      FileClose $R8
      ${ExitDo}
    ${EndIf}
    IntOp $R9 $R9 + 1
    ${If} $R9 < 150
      ${If} $Update = 1
      ${OrIf} ${Silent}
        Sleep 200
        ${Continue}
      ${EndIf}
    ${EndIf}
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION \
      "OwnCord is still running. Close it, also from its icon beside the clock, then choose Retry." \
      /SD IDCANCEL IDRETRY again
!if "${un}" == ""
    Call StartTheApp
!endif
    SetErrorLevel 2
    Quit
    again:
  ${Loop}
FunctionEnd
!macroend
!insertmacro WaitForTheApp ""
!insertmacro WaitForTheApp "un."

; Gives the shortcut in $R7 the app's id, so that Windows puts its windows and
; notifications under it.
Function IdOfShortcut
  !insertmacro ComHlpr_CreateInProcInstance ${CLSID_ShellLink} ${IID_IShellLink} r0 ""
  ${If} $0 P<> 0
    ${IUnknown::QueryInterface} $0 '("${IID_IPersistFile}",.r1)'
    ${If} $1 P<> 0
      ${IPersistFile::Load} $1 '("$R7", 2)'
      ${IUnknown::QueryInterface} $0 '("${IID_IPropertyStore}",.r2)'
      ${If} $2 P<> 0
        System::Call '*(&w64 "${APP_ID}")p.r3'
        System::Call '*${SYSSTRUCT_PROPERTYKEY}(${PKEY_AppUserModel_ID})p.r4'
        System::Call '*${SYSSTRUCT_PROPVARIANT}(${VT_LPWSTR},,&i${NSIS_PTR_SIZE} $3)p.r5'
        ${IPropertyStore::SetValue} $2 '($4,$5)'
        ${IPropertyStore::Commit} $2 ""
        ${IPersistFile::Save} $1 '("$R7", 1)'
        System::Free $3
        System::Free $4
        System::Free $5
        ${IUnknown::Release} $2 ""
      ${EndIf}
      ${IUnknown::Release} $1 ""
    ${EndIf}
    ${IUnknown::Release} $0 ""
  ${EndIf}
FunctionEnd

Function DesktopShortcut
  StrCpy $R7 "$DESKTOP\${NAME}.lnk"
  CreateShortcut "$R7" "$INSTDIR\${EXE}"
  Call IdOfShortcut
FunctionEnd

Function StartTheApp
  ${If} $Start = 1
  ${AndIf} ${FileExists} "$INSTDIR\${EXE}"
    ${If} $Passive = 1
    ${OrIf} ${Silent}
      Exec '"$INSTDIR\${EXE}"'
    ${EndIf}
  ${EndIf}
FunctionEnd

Section "Install"
  ${If} $Passive = 1
    SetAutoClose true
  ${EndIf}
  Call WaitForTheApp
  SetOutPath "$INSTDIR"

  ; The program changes in one step: whatever goes wrong before it, the
  ; version that was there still starts.
  File "/oname=${EXE}.new" "${APP_DIR}/${EXE}"
  Delete "$INSTDIR\${EXE}.old"
  ClearErrors
  ${If} ${FileExists} "$INSTDIR\${EXE}"
    Rename "$INSTDIR\${EXE}" "$INSTDIR\${EXE}.old"
  ${EndIf}
  ${IfNot} ${Errors}
    Rename "$INSTDIR\${EXE}.new" "$INSTDIR\${EXE}"
    ${If} ${Errors}
      Rename "$INSTDIR\${EXE}.old" "$INSTDIR\${EXE}"
      SetErrors
    ${EndIf}
  ${EndIf}
  ${If} ${Errors}
    Delete "$INSTDIR\${EXE}.new"
    MessageBox MB_ICONSTOP "OwnCord could not be replaced. Nothing was changed." /SD IDOK
    Call StartTheApp
    SetErrorLevel 2
    Quit
  ${EndIf}
  Delete "$INSTDIR\${EXE}.old"

  File "${APP_DIR}/LICENSE.txt"
  File "${APP_DIR}/third-party-notices.html"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${NAME}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\${EXE}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "OwnCord"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "URLInfoAbout" "${PAGE}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "EstimatedSize" $0

  ; An update leaves alone what the user did with the shortcuts.
  ${If} $Update = 0
    StrCpy $R7 "$SMPROGRAMS\${NAME}.lnk"
    CreateShortcut "$R7" "$INSTDIR\${EXE}"
    Call IdOfShortcut
  ${EndIf}
SectionEnd

Function .onInstSuccess
  Call StartTheApp
FunctionEnd

; A file could not be written, before or after the program was replaced.
Function .onInstFailed
  Delete "$INSTDIR\${EXE}.new"
  Call StartTheApp
FunctionEnd

Function un.onInit
  SetRegView 64
  StrCpy $Update 0
  StrCpy $Forget 0
  !insertmacro HasArgument "/FORGET" $Forget
FunctionEnd

Function un.DataPage
  !insertmacro MUI_HEADER_TEXT "Your data" "OwnCord keeps your settings and sign-ins on this PC."
  nsDialogs::Create 1018
  Pop $0
  ${NSD_CreateCheckbox} 0 0 100% 12u "Also delete my settings, saved servers and sign-ins"
  Pop $ForgetBox
  nsDialogs::Show
FunctionEnd

Function un.DataPageLeave
  ${NSD_GetState} $ForgetBox $Forget
FunctionEnd

; The sign-ins are in Windows' Credential Manager, named "<what>.<app id>".
Function un.ForgetSignIns
  StrLen $8 ".${APP_ID}"
  System::Call 'advapi32::CredEnumerateW(p 0, i 0, *i .r0, *p .r1) i.r2'
  ${If} $2 <> 0
    StrCpy $3 0
    ${While} $3 < $0
      IntOp $4 $3 * ${NSIS_PTR_SIZE}
      IntPtrOp $4 $1 + $4
      System::Call '*$4(p .r5)'
      System::Call '*$5(i, i .r6, w .r7)'
      StrCpy $9 $7 "" -$8
      ${If} $9 == ".${APP_ID}"
        System::Call 'advapi32::CredDeleteW(w r7, i r6, i 0)'
      ${EndIf}
      IntOp $3 $3 + 1
    ${EndWhile}
    System::Call 'advapi32::CredFree(p r1)'
  ${EndIf}
FunctionEnd

; Deletes the shortcut in $R7, unless it starts another copy.
Function un.DeleteShortcut
  StrCpy $6 ""
  !insertmacro ComHlpr_CreateInProcInstance ${CLSID_ShellLink} ${IID_IShellLink} r0 ""
  ${If} $0 P<> 0
    ${IUnknown::QueryInterface} $0 '("${IID_IPersistFile}",.r1)'
    ${If} $1 P<> 0
      ${IPersistFile::Load} $1 '("$R7", 0)'
      ${IShellLink::GetPath} $0 '(.r6,${NSIS_MAX_STRLEN},0,0)'
      ${IUnknown::Release} $1 ""
    ${EndIf}
    ${IUnknown::Release} $0 ""
  ${EndIf}
  ${If} $6 == ""
  ${OrIf} $6 == "$INSTDIR\${EXE}"
    Delete "$R7"
  ${EndIf}
FunctionEnd

Section "Uninstall"
  Call un.WaitForTheApp

  Delete "$INSTDIR\${EXE}"
  Delete "$INSTDIR\${EXE}.new"
  Delete "$INSTDIR\${EXE}.old"
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\third-party-notices.html"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  ; An installer that the updater downloaded.
  RMDir /r "$LOCALAPPDATA\${DATA_FOLDER}\updates"
  StrCpy $R7 "$SMPROGRAMS\${NAME}.lnk"
  Call un.DeleteShortcut
  StrCpy $R7 "$DESKTOP\${NAME}.lnk"
  Call un.DeleteShortcut

  ; What the app itself wrote, unless another copy of it took it over.
  StrLen $1 '"$INSTDIR\${EXE}"'
  ReadRegStr $0 HKCU "Software\Classes\${SCHEME}\shell\open\command" ""
  StrCpy $0 $0 $1
  ${If} $0 == '"$INSTDIR\${EXE}"'
    DeleteRegKey HKCU "Software\Classes\${SCHEME}"
  ${EndIf}
  ReadRegStr $0 HKCU "${RUN_KEY}" "${RUN_VALUE}"
  StrCpy $0 $0 $1
  ${If} $0 == '"$INSTDIR\${EXE}"'
    DeleteRegValue HKCU "${RUN_KEY}" "${RUN_VALUE}"
    DeleteRegValue HKCU "${APPROVED_KEY}" "${RUN_VALUE}"
  ${EndIf}
  ReadRegStr $0 HKCU "${UNINSTALL_KEY}" "InstallLocation"
  ${If} $0 == "$INSTDIR"
    DeleteRegKey HKCU "Software\Classes\AppUserModelId\${APP_ID}"
    DeleteRegKey HKCU "${UNINSTALL_KEY}"
  ${EndIf}

  ${If} $Forget = 1
    RMDir /r "$APPDATA\${DATA_FOLDER}"
    RMDir /r "$LOCALAPPDATA\${DATA_FOLDER}"
    Call un.ForgetSignIns
  ${EndIf}
SectionEnd
