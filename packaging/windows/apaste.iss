; Inno Setup 6 installer script for aPaste (pure Rust gpui-kit + gpui-fast build)
#ifndef AppVersion
  #define AppVersion "0.2.0-alpha.1"
#endif

[Setup]
AppId={{8E2D73F5-9B8A-4D5A-8B72-7C36A1F4A89B}
AppName=aPaste
AppVersion={#AppVersion}
AppPublisher=aPaste
AppPublisherURL=https://github.com/carloscage2026/apaste
DefaultDirName={localappdata}\Programs\aPaste
DefaultGroupName=aPaste
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
OutputDir=..\..\dist
OutputBaseFilename=aPaste-{#AppVersion}-windows-x86_64-setup
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=force
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "chinesesimplified"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\..\target\release\apaste.exe"; DestDir: "{app}"; DestName: "aPaste.exe"; Flags: ignoreversion
Source: "..\..\assets\icon.png"; DestDir: "{app}\assets"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\aPaste"; Filename: "{app}\aPaste.exe"
Name: "{autodesktop}\aPaste"; Filename: "{app}\aPaste.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\aPaste.exe"; Description: "{cm:LaunchProgram,aPaste}"; Flags: nowait postinstall skipifsilent
