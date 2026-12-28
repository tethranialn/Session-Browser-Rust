#define AppName "Session Browser"
#ifndef AppVersion
  #define AppVersion "0.1.0-alpha.0"
#endif

[Setup]
AppId={{39C150A7-5E50-4CA5-88E9-0C4B4D1A8F87}
AppName={#AppName}
AppVersion={#AppVersion}
AppPublisher=tethranialn
DefaultDirName={autopf}\Session Browser
DefaultGroupName=Session Browser
UninstallDisplayIcon={app}\session_browser.exe
OutputDir=..\dist\installer
OutputBaseFilename=Session-Browser-Rust-setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
PrivilegesRequired=admin
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64
ArchitecturesInstallIn64BitMode=x64
CloseApplications=yes
RestartApplications=no
DisableProgramGroupPage=yes
Uninstallable=yes

[Languages]
Name: "russian"; MessagesFile: "compiler:Languages\Russian.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Создать ярлык на рабочем столе"; GroupDescription: "Дополнительные ярлыки:"; Flags: unchecked

[Files]
Source: "..\dist\Session-Browser\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\Session Browser"; Filename: "{app}\session_browser.exe"
Name: "{autodesktop}\Session Browser"; Filename: "{app}\session_browser.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\session_browser.exe"; Description: "Запустить Session Browser"; Flags: nowait postinstall skipifsilent
