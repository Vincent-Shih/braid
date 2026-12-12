; Inno Setup script. Driven by scripts/package-windows.ps1, which passes:
;   /DAppVersion=0.1.0 /DArchName=x86_64|arm64 /DArchAllowed=x64compatible|arm64
#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef ArchName
  #define ArchName "x86_64"
#endif
#ifndef ArchAllowed
  #define ArchAllowed "x64compatible"
#endif

[Setup]
AppId={{6C1D2E7B-3F54-4B8A-9A55-0B7E1F4D2A91}
AppName=Braid
AppVersion={#AppVersion}
AppPublisher=Vincent Shih
AppPublisherURL=https://github.com/Vincent-Shih/braid
DefaultDirName={autopf}\Braid
DefaultGroupName=Braid
UninstallDisplayIcon={app}\braid.ico
SetupIconFile=..\icon\braid.ico
LicenseFile=..\..\LICENSE
OutputDir=..\..\dist
OutputBaseFilename=Braid-{#AppVersion}-windows-{#ArchName}-setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed={#ArchAllowed}
ArchitecturesInstallIn64BitMode={#ArchAllowed}
PrivilegesRequiredOverridesAllowed=dialog

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; Flags: unchecked

[Files]
Source: "..\..\target\release\braid.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\icon\braid.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\THIRD-PARTY-LICENSES.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\Braid"; Filename: "{app}\braid.exe"; IconFilename: "{app}\braid.ico"
Name: "{autodesktop}\Braid"; Filename: "{app}\braid.exe"; IconFilename: "{app}\braid.ico"; Tasks: desktopicon

[Run]
Filename: "{app}\braid.exe"; Description: "Launch Braid"; Flags: nowait postinstall skipifsilent
