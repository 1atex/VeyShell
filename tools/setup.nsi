Unicode true
RequestExecutionLevel user
!include "MUI2.nsh"
!include "FileFunc.nsh"
!include "x64.nsh"
Name "VeyShell ${VERSION}"
OutFile "${OUTPUT}"
InstallDir "$LOCALAPPDATA\Programs\Veyra"
InstallDirRegKey HKCU "Software\Veyra" "InstallDir"
SetCompressor /SOLID lzma
SetCompressorDictSize 16
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "VeyShell"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "FileDescription" "VeyShell Windows x64"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "VeyShell"
!define MUI_ICON "..\app\veyra.ico"
!define MUI_UNICON "..\app\veyra.ico"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\Veyra.exe"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "Russian"
LangString Needs64 ${LANG_ENGLISH} "64-bit Windows is required."
LangString Needs64 ${LANG_RUSSIAN} "Нужна 64-разрядная Windows."
!define UNKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Veyra"
Var portable
Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "$(Needs64)" /SD IDOK
    Abort
  ${EndIf}
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/PORTABLE" $1
  IfErrors +2 0
  StrCpy $portable 1
FunctionEnd

Section
  SetShellVarContext current
  SetOutPath "$INSTDIR"
  SetOverwrite on
  File "${STAGE}\Veyra.exe"
  File "${STAGE}\veyra-mcp.exe"
  File "${STAGE}\*.txt"
  File "${STAGE}\X11.tar"
  SetOutPath "$INSTDIR\Guide"
  File "${STAGE}\*.md"
  File "${STAGE}\*.sh"
  File "${STAGE}\*.py"
  SetOutPath "$INSTDIR"
  StrCmp $portable 1 done
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  WriteRegStr HKCU "Software\Veyra" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "${UNKEY}" "DisplayName" "VeyShell"
  WriteRegStr HKCU "${UNKEY}" "DisplayIcon" "$INSTDIR\Veyra.exe"
  WriteRegStr HKCU "${UNKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNKEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNKEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "${UNKEY}" "NoRepair" 1
  WriteRegDWORD HKCU "${UNKEY}" "NoModify" 1
  CreateShortcut "$SMPROGRAMS\Veyra.lnk" "$INSTDIR\Veyra.exe"
  done:
SectionEnd

Section "Uninstall"
  SetShellVarContext current
  Delete "$INSTDIR\Veyra.exe"
  Delete "$INSTDIR\veyra-mcp.exe"
  Delete "$INSTDIR\FlagIcons-LICENSE.txt"
  Delete "$INSTDIR\Manrope-LICENSE.txt"
  Delete "$INSTDIR\MaterialSymbols-LICENSE.txt"
  Delete "$INSTDIR\NerdFonts-LICENSE.txt"
  Delete "$INSTDIR\X11-NOTICES.txt"
  Delete "$INSTDIR\X11.tar"
  !include "${STAGE}\uninstall-files.nsh"
  RMDir "$INSTDIR\Guide"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\Veyra.lnk"
  DeleteRegKey HKCU "${UNKEY}"
  DeleteRegValue HKCU "Software\Veyra" "InstallDir"
  DeleteRegKey /ifempty HKCU "Software\Veyra"
SectionEnd
