; The install wizard. tools\package.ps1 -Installer builds it from the same folder as the
; zip, and passes Version and Source.

#define Program "rewindw.exe"
#define RunKey "Software\Microsoft\Windows\CurrentVersion\Run"

[Setup]
; Windows finds an older install by this. It has to stay the same forever.
AppId={{7B0E4D53-2B0B-4C8D-9E5F-6B7C1D2A9F41}
AppName=rewind
AppVersion={#Version}
AppVerName=rewind {#Version}
AppPublisher=hazylua
AppPublisherURL=https://github.com/hazylua/rewind
AppUpdatesURL=https://github.com/hazylua/rewind/releases
VersionInfoVersion={#Version}
; Only for this user, so Windows doesn't ask for an administrator.
PrivilegesRequired=lowest
DefaultDirName={autopf}\rewind
DisableDirPage=no
DisableProgramGroupPage=yes
UsePreviousTasks=no
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; Windows 10 2004
MinVersion=10.0.19041
LicenseFile=..\..\LICENSE
SetupIconFile=rewind.ico
UninstallDisplayIcon={app}\rewind.ico
UninstallDisplayName=rewind
WizardStyle=modern dynamic
Compression=lzma2/max
SolidCompression=yes
; StopRewind below does this without ending a recording by force.
CloseApplications=no
OutputDir=..\..\target\package
OutputBaseFilename=rewind-{#Version}-setup

[Tasks]
; Both are only offered while they aren't there already, so an update changes neither.
Name: autostart; Description: "Start with &Windows, and record the program chosen last once it opens"; Flags: unchecked; Check: not StartsWithWindows
Name: desktop; Description: "Put a shortcut on the &desktop"; Flags: unchecked; Check: not HasDesktopShortcut

[InstallDelete]
; Crates come and go between versions.
Type: filesandordirs; Name: "{app}\licenses"

[Files]
Source: "{#Source}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs
Source: "rewind.ico"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\rewind"; Filename: "{app}\{#Program}"; IconFilename: "{app}\rewind.ico"
Name: "{autodesktop}\rewind"; Filename: "{app}\{#Program}"; IconFilename: "{app}\rewind.ico"; Tasks: desktop

[Registry]
; The same entry as the switch in rewind's settings, see rewind\src\autostart.rs.
Root: HKCU; Subkey: "{#RunKey}"; ValueType: string; ValueName: "rewind"; ValueData: "{code:StartCommand}"; Tasks: autostart

[Run]
Filename: "{app}\{#Program}"; Description: "Start rewind"; Flags: nowait postinstall skipifsilent

[Code]
function StartCommand(Unused: String): String;
begin
  Result := '"' + ExpandConstant('{app}\{#Program}') + '" --background';
end;

{ Whether Windows starts this copy, and not one from the zip. }
function StartsWithWindows: Boolean;
var
  Command: String;
begin
  Result := RegQueryStringValue(HKCU, '{#RunKey}', 'rewind', Command)
    and (CompareText(Command, StartCommand('')) = 0);
end;

function HasDesktopShortcut: Boolean;
begin
  Result := FileExists(ExpandConstant('{autodesktop}\rewind.lnk'));
end;

{ Windows doesn't let anyone write to a program that runs. }
function IsInUse(FileName: String): Boolean;
var
  Stream: TFileStream;
begin
  Result := False;
  if not FileExists(FileName) then
    Exit;
  try
    Stream := TFileStream.Create(FileName, fmOpenReadWrite or fmShareDenyNone);
    Stream.Free;
  except
    Result := True;
  end;
end;

{ Returns what the user has to do, or nothing once rewind has ended. }
function StopRewind: String;
var
  Folder: String;
  Code, Tries: Integer;
begin
  Result := '';
  Folder := ExpandConstant('{app}\');
  if not FileExists(Folder + 'rewind.exe') then
    Exit;
  { Whether it worked shows below. }
  Exec(Folder + 'rewind.exe', 'quit', Folder, SW_HIDE, ewWaitUntilTerminated, Code);
  for Tries := 1 to 10 do
  begin
    if not IsInUse(Folder + 'rewind.exe') and not IsInUse(Folder + '{#Program}') then
      Exit;
    Sleep(500);
  end;
  Result := 'rewind is still running, maybe in a terminal. Stop it, and then try again.';
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := StopRewind;
end;

function InitializeUninstall: Boolean;
var
  Problem: String;
begin
  Problem := StopRewind;
  Result := Problem = '';
  if not Result then
    SuppressibleMsgBox(Problem, mbError, MB_OK, IDOK);
end;

{ Only files with rewind's own names, because clips could have been saved beside them. }
procedure DeleteData;
var
  Folder: String;
begin
  Folder := ExpandConstant('{localappdata}\rewind\');
  DelTree(Folder + 'buffer\segment-*.ts', False, True, False);
  DelTree(Folder + 'buffer\segment-*.index', False, True, False);
  DelTree(Folder + 'buffer\segment-*.ts.part', False, True, False);
  DeleteFile(Folder + 'buffer\buffer.txt');
  DeleteFile(Folder + 'buffer\runs.txt');
  DeleteFile(Folder + 'buffer\rewind.lock');
  RemoveDir(Folder + 'buffer');
  DelTree(Folder + 'logs\rewind.*.log', False, True, False);
  RemoveDir(Folder + 'logs');
  DeleteFile(Folder + 'last-program.txt');
  DeleteFile(Folder + 'window.lock');
  DeleteFile(Folder + 'open-window');
  DeleteFile(Folder + 'quit');
  RemoveDir(Folder);
  Folder := ExpandConstant('{userappdata}\rewind\');
  DeleteFile(Folder + 'config.toml');
  RemoveDir(Folder);
end;

{ /DELETEDATA=yes answers the question for an uninstall without windows. }
function WantsDataDeleted: Boolean;
begin
  if UninstallSilent then
    Result := ExpandConstant('{param:DELETEDATA|no}') = 'yes'
  else
    Result := MsgBox('Delete the buffer and the settings too?' + #13#10#13#10
      + 'Saved clips stay in any case, and so does a buffer in a folder you chose yourself.',
      mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES;
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
begin
  if Step = usUninstall then
  begin
    if StartsWithWindows then
      RegDeleteValue(HKCU, '{#RunKey}', 'rewind');
    if WantsDataDeleted then
      DeleteData;
  end;
end;
