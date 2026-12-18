; Local, per-user build. Upgrades keep the same AppId and never uninstall user data.
[Setup]
AppId=dev.opendesign.desktop
AppName=OpenDesign
SetupIconFile=..\assets\OpenDesign.ico
AppVersion={#AppVersion}
DefaultDirName={localappdata}\Programs\OpenDesign
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
UninstallDisplayIcon={app}\od-desktop.exe
OutputDir=..\target\packaging
OutputBaseFilename=OpenDesign-x64
ChangesAssociations=yes
Compression=lzma2
SolidCompression=yes

[Files]
Source: "..\target\release\od-desktop.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\release\od-agent.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\release\od-mcp.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\packaging\ThirdPartyNotices.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\OpenDesign"; Filename: "{app}\od-desktop.exe"

[Registry]
Root: HKCU; Subkey: "Software\Classes\.opendesign\OpenWithProgids"; ValueType: none; ValueName: "OpenDesign.Work"; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\OpenDesign.Work"; ValueType: string; ValueData: "OpenDesign Work"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\OpenDesign.Work\shell\open\command"; ValueType: string; ValueData: """{app}\od-desktop.exe"" ""%1"""
