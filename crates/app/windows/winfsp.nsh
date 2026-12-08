; Pre-install section for the cargo-packager NSIS template: installs WinFsp 2.2
; when the machine has none. The MSI sits next to this file; it is never
; committed (see CONTRIBUTING.md). Same registry key as winfsp-ffi (sys.rs).

!define WINFSP_MSI "winfsp-2.2.26323.msi"

LangString winfspMissing ${LANG_ENGLISH} "WinFsp is not installed. Amarre is installed anyway and will show where to get WinFsp (winfsp.dev) when you mount a folder."
LangString winfspMissing ${LANG_FRENCH} "WinFsp n'est pas installé. Amarre est installé quand même et indiquera où obtenir WinFsp (winfsp.dev) au montage d'un dossier."

Section "-WinFsp"
  ; Updates run passive (/P) or silent: never prompt for UAC there, the app
  ; already shows the WinFsp link when WinFsp is missing.
  IfSilent winfsp_done
  ${If} $PassiveMode == 1
    Goto winfsp_done
  ${EndIf}
  ReadRegStr $0 HKLM32 "SOFTWARE\WinFsp" "InstallDir"
  ${If} $0 == ""
    InitPluginsDir
    File "/oname=$PLUGINSDIR\${WINFSP_MSI}" "${__FILEDIR__}\${WINFSP_MSI}"
    ExecShellWait "runas" "$SYSDIR\msiexec.exe" '/i "$PLUGINSDIR\${WINFSP_MSI}" /qb /norestart'
    ReadRegStr $0 HKLM32 "SOFTWARE\WinFsp" "InstallDir"
    ${If} $0 == ""
      MessageBox MB_ICONEXCLAMATION|MB_OK "$(winfspMissing)"
    ${EndIf}
  ${EndIf}
  winfsp_done:
SectionEnd
