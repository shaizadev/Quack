; Inno Setup script for the per-user Windows installer.
; Built by .github/workflows/release-build.yml:
;   ISCC /DAppVersion=0.1.0 /DSourceDir=<dir with the exes> /DOutDir=<out> /DOutName=<file base> quack.iss
; Installs to %LOCALAPPDATA%\Programs\Quack with no admin rights and adds a
; Start menu shortcut named "Quack". No file association.

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef SourceDir
  #define SourceDir "..\..\target\release"
#endif
#ifndef OutDir
  #define OutDir "."
#endif
#ifndef OutName
  #define OutName "Quack-setup"
#endif

[Setup]
; Stable identity so a newer installer upgrades in place. Do not change.
AppId={{F632E19E-C65D-4931-8FB5-1CCA29846A3D}
AppName=Quack
AppVersion={#AppVersion}
AppPublisher=Quack
DefaultDirName={autopf}\Quack
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#OutDir}
OutputBaseFilename={#OutName}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
UninstallDisplayIcon={app}\quack-overlay.exe
; Replace a running Quack on upgrade instead of failing on a locked exe.
CloseApplications=yes
RestartApplications=no

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop shortcut"; Flags: unchecked

[Files]
Source: "{#SourceDir}\quack-overlay.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\quack.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Quack"; Filename: "{app}\quack-overlay.exe"
Name: "{autodesktop}\Quack"; Filename: "{app}\quack-overlay.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\quack-overlay.exe"; Description: "Start Quack"; Flags: nowait postinstall skipifsilent
