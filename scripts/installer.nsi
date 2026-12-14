; Instalador de Blazon, para el usuario y sin permisos de administrador.
; Lo compila scripts/release.ps1 con /DVERSION, /DEXE, /DICON y /DOUT.
;
; /S instala en silencio; /R abre Blazon al terminar (lo usa el actualizador).
Unicode true
SetCompressor /SOLID lzma
!include MUI2.nsh
!include FileFunc.nsh
!include LogicLib.nsh

!define KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Blazon"

Name "Blazon"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\Blazon"
RequestExecutionLevel user
VIProductVersion "${VERSION}.0"
VIAddVersionKey ProductName "Blazon"
VIAddVersionKey FileDescription "Instalador de Blazon"
VIAddVersionKey LegalCopyright "blazzito, licencia MIT"
VIAddVersionKey FileVersion "${VERSION}"
VIAddVersionKey ProductVersion "${VERSION}"

!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_FINISHPAGE_RUN "$INSTDIR\blazon.exe"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Spanish"
!insertmacro MUI_LANGUAGE "English"

LangString BUSY ${LANG_SPANISH} "Blazon sigue abierto. Ciérralo (clic derecho en la barra > Salir de Blazon) y vuelve a intentarlo."
LangString BUSY ${LANG_ENGLISH} "Blazon is still running. Close it (right-click the bar > Salir de Blazon) and try again."

; Lo cierra como es debido (devuelve la barra de Windows) y espera hasta 20 s a
; que el archivo quede libre. Deja 1 en $0 si no ha podido.
!macro CLOSE
  StrCpy $0 0
  ${If} ${FileExists} "$INSTDIR\blazon.exe"
    ExecWait '"$INSTDIR\blazon.exe" --quit'
    StrCpy $1 0
    ${Do}
      ClearErrors
      FileOpen $2 "$INSTDIR\blazon.exe" a
      ${IfNot} ${Errors}
        FileClose $2
        ${ExitDo}
      ${EndIf}
      IntOp $1 $1 + 1
      ${If} $1 > 40
        StrCpy $0 1
        ${ExitDo}
      ${EndIf}
      Sleep 500
    ${Loop}
  ${EndIf}
!macroend

Section
  !insertmacro CLOSE
  ${If} $0 = 1
    MessageBox MB_OK|MB_ICONEXCLAMATION "$(BUSY)" /SD IDOK
    Abort
  ${EndIf}
  SetOutPath "$INSTDIR"
  File "/oname=blazon.exe" "${EXE}"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\Blazon.lnk" "$INSTDIR\blazon.exe"
  WriteRegStr HKCU "${KEY}" DisplayName "Blazon"
  WriteRegStr HKCU "${KEY}" DisplayVersion "${VERSION}"
  WriteRegStr HKCU "${KEY}" Publisher "blazzito"
  WriteRegStr HKCU "${KEY}" URLInfoAbout "https://github.com/blazzito/blazon"
  WriteRegStr HKCU "${KEY}" DisplayIcon "$INSTDIR\blazon.exe"
  WriteRegStr HKCU "${KEY}" InstallLocation "$INSTDIR"
  WriteRegStr HKCU "${KEY}" UninstallString '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${KEY}" QuietUninstallString '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${KEY}" NoModify 1
  WriteRegDWORD HKCU "${KEY}" NoRepair 1
  ${GetSize} "$INSTDIR" "/S=0K" $1 $2 $3
  WriteRegDWORD HKCU "${KEY}" EstimatedSize $1
SectionEnd

Function .onInstSuccess
  ${GetParameters} $1
  ClearErrors
  ${GetOptions} $1 "/R" $2
  ${IfNot} ${Errors}
    Exec '"$INSTDIR\blazon.exe"'
  ${EndIf}
FunctionEnd

; La configuración y los temas (%APPDATA%\Blazon) se quedan: son del usuario.
Section Uninstall
  !insertmacro CLOSE
  ${If} $0 = 1
    MessageBox MB_OK|MB_ICONEXCLAMATION "$(BUSY)" /SD IDOK
    Abort
  ${EndIf}
  ExecWait '"$INSTDIR\blazon.exe" --forget'
  Delete "$INSTDIR\blazon.exe"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\Blazon.lnk"
  DeleteRegKey HKCU "${KEY}"
SectionEnd
