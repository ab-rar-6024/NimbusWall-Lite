; Per-user NSIS installer for NimbusWall Lite (no administrator privileges required).
!ifndef VERSION
  !define VERSION "1.3.0"
!endif

Name "NimbusWall Lite ${VERSION}"
OutFile "..\dist\NimbusWallLite-${VERSION}-setup-x64.exe"
InstallDir "$LOCALAPPDATA\Programs\NimbusWallLite"
InstallDirRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\NimbusWallLite" "InstallLocation"
RequestExecutionLevel user
SetCompressor /SOLID lzma

Icon "..\assets\branding\nimbuswall.ico"
UninstallIcon "..\assets\branding\nimbuswall.ico"

VIProductVersion "1.3.0.0"
VIAddVersionKey "ProductName" "NimbusWall Lite"
VIAddVersionKey "FileDescription" "NimbusWall Lite Installer"
VIAddVersionKey "CompanyName" "Mohamed Abrar S A"
VIAddVersionKey "LegalCopyright" "Copyright (c) 2026 Mohamed Abrar S A"
VIAddVersionKey "FileVersion" "1.3.0.0"
VIAddVersionKey "ProductVersion" "${VERSION}"

Page components
Page directory
Page instfiles
UninstPage uninstConfirm
UninstPage instfiles

Section "NimbusWall Lite (Required)" SecCore
  SectionIn RO

  ; Gracefully ask any running instance to exit before replacing the executable.
  FindWindow $0 "NimbusWallLite.ControllerWindow"
  IntCmp $0 0 +3
    SendMessage $0 0x0111 1006 0
    Sleep 1200

  SetOutPath "$INSTDIR"
  File "..\target\release\NimbusWallLite.exe"
  File "..\LICENSE"
  File "..\README.md"

  ; Start Menu shortcut (overwrite cleanly to avoid duplicates)
  Delete "$SMPROGRAMS\NimbusWall Lite.lnk"
  CreateShortCut "$SMPROGRAMS\NimbusWall Lite.lnk" "$INSTDIR\NimbusWallLite.exe" "--show" "$INSTDIR\NimbusWallLite.exe" 0 SW_SHOWNORMAL "" "Lightweight 4K Live Wallpaper Engine"

  WriteUninstaller "$INSTDIR\Uninstall.exe"

  ; Register in Windows Installed Apps (per-user HKCU, preserves %LOCALAPPDATA%\NimbusWallLite)
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\NimbusWallLite" "DisplayName" "NimbusWall Lite"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\NimbusWallLite" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\NimbusWallLite" "Publisher" "Mohamed Abrar S A"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\NimbusWallLite" "DisplayIcon" "$INSTDIR\NimbusWallLite.exe,0"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\NimbusWallLite" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\NimbusWallLite" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\NimbusWallLite" "NoModify" 1
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\NimbusWallLite" "NoRepair" 1
SectionEnd

Section "Create Desktop Shortcut" SecDesktop
  ; $DESKTOP automatically resolves Windows Known Folder (including OneDrive Desktop)
  SetOutPath "$INSTDIR"
  Delete "$DESKTOP\NimbusWall Lite.lnk"
  CreateShortCut "$DESKTOP\NimbusWall Lite.lnk" "$INSTDIR\NimbusWallLite.exe" "--show" "$INSTDIR\NimbusWallLite.exe" 0 SW_SHOWNORMAL "" "Lightweight 4K Live Wallpaper Engine"
SectionEnd

Section "Uninstall"
  ; Gracefully close any running instance first
  FindWindow $0 "NimbusWallLite.ControllerWindow"
  IntCmp $0 0 +3
    SendMessage $0 0x0111 1006 0
    Sleep 1200

  ; Remove shortcuts and installed application binaries only.
  ; Preserves %LOCALAPPDATA%\NimbusWallLite (config, cache, Supabase URL) and all user-imported videos.
  Delete "$DESKTOP\NimbusWall Lite.lnk"
  Delete "$SMPROGRAMS\NimbusWall Lite.lnk"
  Delete "$INSTDIR\NimbusWallLite.exe"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\README.md"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\NimbusWallLite"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "NimbusWallLite"
SectionEnd
