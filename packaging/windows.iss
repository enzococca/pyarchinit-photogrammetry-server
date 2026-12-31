; The Windows installer, for the user who runs it (no administrator needed). ISCC /DVersion=x.y.z windows.iss
#ifndef Version
  #define Version "0.1.0"
#endif
[Setup]
AppId={{7B0E2C3A-9D51-4E55-9B0D-5C2E4B7A1F21}
AppName=PPG Server
AppVersion={#Version}
AppPublisher=PyArchInit
DefaultDirName={localappdata}\Programs\PPG Server
DefaultGroupName=PPG Server
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
LicenseFile=..\LICENSE
SetupIconFile=icon.ico
UninstallDisplayIcon={app}\ppg-server.exe
OutputDir=..\dist
OutputBaseFilename=PPG-Server-{#Version}-windows-x86_64-setup
WizardStyle=modern

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "italian"; MessagesFile: "compiler:Languages\Italian.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
Source: "..\target\release\ppg-server.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\PPG Server"; Filename: "{app}\ppg-server.exe"
Name: "{autodesktop}\PPG Server"; Filename: "{app}\ppg-server.exe"; Tasks: desktopicon

[Registry]
; written by the set-up when "start at sign-in" is chosen: taken away with the program
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "PPG web"; Flags: uninsdeletevalue dontcreatekey

[Run]
Filename: "{app}\ppg-server.exe"; Description: "{cm:LaunchProgram,PPG Server}"; Flags: postinstall nowait skipifsilent
