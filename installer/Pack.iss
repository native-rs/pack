#ifndef BinaryDir
  #error BinaryDir must contain the compiled pack-desktop.exe
#endif
#ifndef PackVersion
  #error PackVersion must match the Cargo package version
#endif

[Setup]
AppId=native.Pack
AppName=Pack
AppVersion={#PackVersion}
AppPublisher=native.
AppPublisherURL=https://github.com/native-rs
AppSupportURL=https://github.com/native-rs/pack/issues
AppUpdatesURL=https://github.com/native-rs/pack/releases
DefaultDirName={localappdata}\Programs\native\Pack
DefaultGroupName=native
DisableProgramGroupPage=yes
DisableWelcomePage=no
PrivilegesRequired=lowest
MinVersion=10.0.22000
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
WizardStyle=modern
WizardImageFile=art\setup-side.bmp
WizardSmallImageFile=art\setup-mark.bmp
SetupIconFile=art\pack.ico
UninstallDisplayIcon={app}\Pack.ico
OutputDir=..\dist
OutputBaseFilename=Pack-Setup-{#PackVersion}-x64
Compression=lzma2/fast
SolidCompression=yes
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "russian"; MessagesFile: "compiler:Languages\Russian.isl"

[Files]
Source: "{#BinaryDir}\pack-desktop.exe"; DestDir: "{app}"; DestName: "Pack.exe"; Flags: ignoreversion
Source: "art\pack.ico"; DestDir: "{app}"; DestName: "Pack.ico"; Flags: ignoreversion
Source: "..\media\FLUENT-LICENSE.txt"; DestDir: "{app}\licenses"; Flags: ignoreversion
Source: "..\vendor\native-sdk\crates\native-ui\assets\fonts\OFL.txt"; DestDir: "{app}\licenses"; DestName: "Inter-OFL.txt"; Flags: ignoreversion

[Tasks]
Name: "desktopicon"; Description: "Создать ярлык на рабочем столе"; Flags: unchecked

[Icons]
Name: "{autoprograms}\native\Pack"; Filename: "{app}\Pack.exe"; IconFilename: "{app}\Pack.ico"
Name: "{autodesktop}\Pack"; Filename: "{app}\Pack.exe"; IconFilename: "{app}\Pack.ico"; Tasks: desktopicon

[Run]
Filename: "{app}\Pack.exe"; Parameters: "--native-register"; Flags: runhidden waituntilterminated
Filename: "{app}\Pack.exe"; Description: "Открыть Pack"; Flags: nowait postinstall skipifsilent

[Messages]
WelcomeLabel1=Установка Pack
WelcomeLabel2=Архиватор native. для Windows 11.
