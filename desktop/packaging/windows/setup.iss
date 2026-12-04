; Windows installer for the Alweice Hub desktop app, built by desktop/scripts/dist.ts:
; ISCC /DVersion=<version> /DOutDir=<release folder> setup.iss
; Silent: /VERYSILENT /SUPPRESSMSGBOXES. /PORT=<n> is for tests only; Setup keeps it in {app}\port.txt.

#define AppName "Alweice Hub"
#define AppExe "Alweice Hub.exe"

[Setup]
AppId={{A9D37C93-8DD2-477D-BF52-74128BD0689D}
AppName={#AppName}
AppVersion={#Version}
AppPublisher=Alweice
AppPublisherURL=https://github.com/always0537/alweice-hub
DefaultDirName={localappdata}\Programs\AlweiceHub
DisableDirPage=yes
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#OutDir}
OutputBaseFilename=alweice-hub-{#Version}-win-x64
SetupIconFile=..\..\resources\icon.ico
UninstallDisplayIcon={app}\{#AppExe}
UninstallDisplayName={#AppName}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ChangesEnvironment=yes
; Electron's windowless child processes keep files open; without force Setup ends with code 5
CloseApplications=force
RestartApplications=no
UsedUserAreasWarning=no
ShowLanguageDialog=no

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"

[CustomMessages]
LaunchApp=Launch Alweice Hub
StopFailed=The running core did not stop, so nothing was changed. Run alweice-hub stop, then run Setup again.
BadPort=/PORT needs a number from 1 to 65535.
BadDir=Alweice Hub can't be installed in a folder whose path contains %.
StartFailed=Alweice Hub was installed, but the core did not start. See the log: %1

[Files]
Source: "..\..\release\win-unpacked\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[UninstallDelete]
Type: files; Name: "{app}\port.txt"

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"

[Run]
Filename: "{app}\{#AppExe}"; Parameters: "{code:PortArgs}"; Description: "{cm:LaunchApp}"; Flags: postinstall nowait skipifsilent

[Code]
const
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';

var
  StoppedCore, Installed: Boolean;

function Launcher(): String;
begin
  Result := ExpandConstant('{app}\bin\alweice-hub.cmd');
end;

function AppExe(): String;
begin
  Result := ExpandConstant('{app}\{#AppExe}');
end;

{ The port goes into a cmd.exe command line, so only digits get through }
function ValidPort(S: String): Boolean;
var
  I: Integer;
begin
  Result := (Length(S) >= 1) and (Length(S) <= 5);
  for I := 1 to Length(S) do
    if (S[I] < '0') or (S[I] > '9') then Result := False;
  if Result then Result := (StrToIntDef(S, 0) >= 1) and (StrToIntDef(S, 0) <= 65535);
end;

{ /PORT, else the port an earlier Setup was given, else 7800 }
function Port(): String;
var
  Saved: AnsiString;
begin
  Result := ExpandConstant('{param:PORT|}');
  if (Result = '') and LoadStringFromFile(ExpandConstant('{app}\port.txt'), Saved) then
    Result := Trim(String(Saved));
  if not ValidPort(Result) then Result := '7800';
end;

function PortParamOk(): Boolean;
begin
  Result := (ExpandConstant('{param:PORT|}') = '') or ValidPort(ExpandConstant('{param:PORT|}'));
  if not Result then SuppressibleMsgBox(CustomMessage('BadPort'), mbError, MB_OK, IDOK);
end;

function InitializeSetup(): Boolean;
begin
  Result := PortParamOk();
end;

function InitializeUninstall(): Boolean;
begin
  Result := PortParamOk();
end;

function PortArgs(Param: String): String;
begin
  if Port() = '7800' then Result := '' else Result := '--port ' + Port();
end;

function ValueName(): String;
begin
  Result := GetEnv('HUB_SERVICE_NAME');
  if Result = '' then Result := 'AlweiceHub';
end;

function LogPath(): String;
begin
  if GetEnv('HUB_DATA_DIR') <> '' then
    Result := GetEnv('HUB_DATA_DIR') + '\logs\hub.log'
  else
    Result := ExpandConstant('{%USERPROFILE}') + '\.alweice-hub\logs\hub.log';
end;

{ The login item starts this installation's app: "<app>\Alweice Hub.exe" "--background" ["--port" "<n>"] }
function RunValueIsOurs(): Boolean;
var
  Value: String;
begin
  Result := RegQueryStringValue(HKCU, RunKey, ValueName(), Value)
    and (Pos('"' + Lowercase(AppExe()) + '"', Lowercase(Value)) > 0);
end;

function Hub(Args: String): Integer;
begin
  Result := -1;
  if not FileExists(Launcher()) then Exit;
  if not Exec(ExpandConstant('{cmd}'), '/d /c ""' + Launcher() + '" ' + Args + ' --port ' + Port() + '"', '', SW_HIDE, ewWaitUntilTerminated, Result) then
    Result := -1;
end;

{ status --json of the core on Port(), or '' }
function CoreStatus(): String;
var
  StatusFile: String;
  Status: AnsiString;
  Code: Integer;
begin
  Result := '';
  if not FileExists(Launcher()) then Exit;
  StatusFile := ExpandConstant('{tmp}\status.json');
  DeleteFile(StatusFile);
  if Exec(ExpandConstant('{cmd}'), '/d /c ""' + Launcher() + '" status --json --port ' + Port() + ' > "' + StatusFile + '""', '', SW_HIDE, ewWaitUntilTerminated, Code)
    and LoadStringFromFile(StatusFile, Status) then
    Result := UTF8Decode(Status);
end;

function Running(Status: String): Boolean;
begin
  Result := Pos('"state":"running"', Status) > 0;
end;

{ The running core is this installation's app, whether or not a login item points here }
function RunsFromHere(Status: String): Boolean;
var
  Path: String;
begin
  Path := AppExe();
  StringChangeEx(Path, '\', '\\', True);
  Result := Pos(Lowercase('"runningExecPath":"' + Path + '"'), Lowercase(Status)) > 0;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Status: String;
begin
  { The folder goes into cmd.exe command lines, where %...% would be expanded }
  if Pos('%', ExpandConstant('{app}')) > 0 then
  begin
    Result := CustomMessage('BadDir');
    Exit;
  end;
  Result := '';
  Status := CoreStatus();
  if Running(Status) and (RunValueIsOurs() or RunsFromHere(Status)) then
  begin
    if Hub('stop') <> 0 then
      Result := CustomMessage('StopFailed')
    else
      StoppedCore := True;
  end;
end;

procedure DeinitializeSetup();
begin
  if StoppedCore and not Installed then Hub('start');
end;

procedure SetOnPath(Add: Boolean);
var
  Path, Padded, Dir: String;
  I: Integer;
begin
  if not RegQueryStringValue(HKCU, 'Environment', 'Path', Path) then Path := '';
  Dir := ExpandConstant('{app}\bin');
  Padded := ';' + Path + ';';
  I := Pos(';' + Uppercase(Dir) + ';', Uppercase(Padded));
  if Add and (I = 0) then
  begin
    if (Path <> '') and (Path[Length(Path)] <> ';') then Path := Path + ';';
    RegWriteExpandStringValue(HKCU, 'Environment', 'Path', Path + Dir);
  end
  else if (not Add) and (I > 0) then
  begin
    Delete(Padded, I, Length(Dir) + 1);
    Path := Copy(Padded, 2, Length(Padded) - 2);
    RegWriteExpandStringValue(HKCU, 'Environment', 'Path', Path);
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep <> ssPostInstall then Exit;
  Installed := True;
  if ExpandConstant('{param:PORT|}') <> '' then
    SaveStringToFile(ExpandConstant('{app}\port.txt'), ExpandConstant('{param:PORT|}'), False);
  SetOnPath(True);
  if Hub('install --if-none') <> 0 then
    SuppressibleMsgBox(FmtMessage(CustomMessage('StartFailed'), [LogPath()]), mbError, MB_OK, IDOK);
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Status: String;
begin
  if CurUninstallStep = usUninstall then
  begin
    if RunValueIsOurs() then
    begin
      { uninstall keeps the login item when the core does not stop; it would point at deleted files }
      if (Hub('uninstall') <> 0) and RunValueIsOurs() then RegDeleteValue(HKCU, RunKey, ValueName());
    end
    else
    begin
      Status := CoreStatus();
      if Running(Status) and RunsFromHere(Status) then Hub('stop');
    end;
  end;
  if CurUninstallStep = usPostUninstall then SetOnPath(False);
end;
