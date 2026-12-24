#ifndef MyAppVersion
  #define MyAppVersion "0.1.0"
#endif

[Setup]
AppId={{8D6B6D4E-42B7-4F31-9B11-7A7A9E9D2C10}
AppName=MeetMate
AppVersion={#MyAppVersion}
AppPublisher=satyakiabhijit
AppPublisherURL=https://github.com/satyakiabhijit/MeetMate
DefaultDirName={localappdata}\Programs\MeetMate
DefaultGroupName=MeetMate
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=Output
OutputBaseFilename=MeetMate-Setup-{#MyAppVersion}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
SetupIconFile=meetmate.ico
UninstallDisplayIcon={app}\MeetMate.exe
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Additional shortcuts:"; Flags: unchecked

[Files]
Source: "..\target\release\MeetMate.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\models\wespeaker_en_voxceleb_CAM++.onnx"; DestDir: "{app}\models"; Flags: ignoreversion

[Icons]
Name: "{group}\MeetMate"; Filename: "{app}\MeetMate.exe"
Name: "{autodesktop}\MeetMate"; Filename: "{app}\MeetMate.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\MeetMate.exe"; Description: "Launch MeetMate"; Flags: nowait postinstall skipifsilent
