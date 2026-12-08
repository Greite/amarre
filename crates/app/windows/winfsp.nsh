; Pre-install section for the cargo-packager NSIS template: installs WinFsp 2.2
; when the machine has none. The MSI sits next to this file; it is never
; committed (see CONTRIBUTING.md). Same registry key as winfsp-ffi (sys.rs).

LangString winfspMissing ${LANG_ENGLISH} "WinFsp is not installed. Amarre is installed anyway and will show where to get WinFsp (winfsp.dev) when you mount a folder."
LangString winfspMissing ${LANG_FRENCH} "WinFsp n'est pas installé. Amarre est installé quand même et indiquera où obtenir WinFsp (winfsp.dev) au montage d'un dossier."

Section WinFsp
  ReadRegStr $0 HKLM32 "SOFTWARE\WinFsp" "InstallDir"
  ${If} $0 == ""
    InitPluginsDir
    File "/oname=$PLUGINSDIR\winfsp-2.2.26323.msi" "${__FILEDIR__}\winfsp-2.2.26323.msi"
    ExecShellWait "runas" "msiexec.exe" '/i "$PLUGINSDIR\winfsp-2.2.26323.msi" /qb /norestart'
    ReadRegStr $0 HKLM32 "SOFTWARE\WinFsp" "InstallDir"
    ${If} $0 == ""
      MessageBox MB_ICONEXCLAMATION|MB_OK "$(winfspMissing)" /SD IDOK
    ${EndIf}
  ${EndIf}
SectionEnd
