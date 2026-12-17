; AtlasTerm for Windows — Inno Setup 6 Installer Script
; Builds a lightweight, per-user (no UAC required) Windows x64 installer bundling AtlasTerm.exe, atlas.exe, and agent hooks.

#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif
#ifndef PublishDir
  #define PublishDir "..\dist\publish-win-x64"
#endif
#ifndef OutputDir
  #define OutputDir "..\dist"
#endif

[Setup]
AppId={{C3B9D471-8A65-4C93-95D2-3E48B0F7A612}
AppName=AtlasTerm
AppVersion={#AppVersion}
AppVerName=AtlasTerm {#AppVersion}
AppPublisher=Gary Howe
AppPublisherURL=https://github.com/dogbewX/AtlasTerm-win
AppSupportURL=https://github.com/dogbewX/AtlasTerm-win/issues
AppUpdatesURL=https://github.com/dogbewX/AtlasSuite
DefaultDirName={autopf}\AtlasTerm
DefaultGroupName=AtlasTerm
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
DisableProgramGroupPage=yes
SetupIconFile=..\crates\atlasterm-app\icons\icon.ico
UninstallDisplayIcon={app}\AtlasTerm.exe
UninstallDisplayName=AtlasTerm
OutputDir={#OutputDir}
OutputBaseFilename=AtlasTerm-{#AppVersion}-setup-x64
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a &Desktop shortcut"; GroupDescription: "Additional shortcuts:"; Flags: unchecked

[Files]
Source: "{#PublishDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\AtlasTerm"; Filename: "{app}\AtlasTerm.exe"
Name: "{group}\Uninstall AtlasTerm"; Filename: "{uninstallexe}"
Name: "{autodesktop}\AtlasTerm"; Filename: "{app}\AtlasTerm.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\AtlasTerm.exe"; Description: "Launch AtlasTerm"; Flags: nowait postinstall skipifsilent
