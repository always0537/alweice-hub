; Windows installer for the Alweice Hub desktop app, built by desktop/scripts/dist.ts:
; ISCC /DVersion=<version> /DOutDir=<release folder> setup.iss
; Silent: /VERYSILENT /SUPPRESSMSGBOXES. /PORT=<n> is for tests only.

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
StopFailed=Alweice Hub is running and did not quit, so nothing was changed. Quit Alweice Hub from its tray icon, then run Setup again.
BadPort=/PORT needs a number from 1 to 65535.
BadDir=Alweice Hub can't be installed in a folder whose path contains %.
NpmInstalled=The npm version of Alweice Hub (@alweice0537/alweice-hub) is installed on this computer. Only one kind can be installed.%n- To use the desktop app: run alweice-hub stop, alweice-hub autostart off and npm uninstall -g @alweice0537/alweice-hub, then run this installer again.%n- To keep the npm version: cancel this installation.

[Files]
Source: "..\..\release\win-unpacked\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
; The same AppUserModelID as the app sets, so Windows shows its notifications as Alweice Hub
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"; AppUserModelID: "com.alweice.hub"

[Registry]
; The desktop app's own login item, written at every install and update and removed by the uninstaller
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "{code:DesktopValueName}"; ValueData: """{app}\{#AppExe}"" ""--background""{code:PortRunArgs}"; Flags: uninsdeletevalue

[Run]
Filename: "{app}\{#AppExe}"; Parameters: "{code:PortArgs}"; Description: "{cm:LaunchApp}"; Flags: postinstall nowait skipifsilent; Check: IsFreshInstall

[Code]
var
  FreshInstall, WasRunning, StoppedApp, Installed: Boolean;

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

{ /PORT, or '' without it }
function Port(): String;
begin
  Result := ExpandConstant('{param:PORT|}');
  if not ValidPort(Result) then Result := '';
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

{ ' --port <n>' with /PORT, else '' }
function PortTail(): String;
begin
  if Port() = '' then Result := '' else Result := ' --port ' + Port();
end;

function PortArgs(Param: String): String;
begin
  Result := Trim(PortTail());
end;

{ The Run value's arguments after "--background": ' "--port" "<n>"' with /PORT }
function PortRunArgs(Param: String): String;
begin
  if Port() = '' then Result := '' else Result := ' "--port" "' + Port() + '"';
end;

{ Same rule as the core (service/desktop-login-item.ts): a test name gets -desktop }
function DesktopValueName(Param: String): String;
begin
  Result := GetEnv('HUB_SERVICE_NAME');
  if Result = '' then Result := 'AlweiceHubDesktop' else Result := Result + '-desktop';
end;

function IsFreshInstall(): Boolean;
begin
  Result := FreshInstall;
end;

function DataDir(): String;
begin
  Result := GetEnv('HUB_DATA_DIR');
  if Result = '' then Result := ExpandConstant('{%USERPROFILE}') + '\.alweice-hub';
end;

{ Runs the installed alweice-hub; -1 when it is not there }
function Hub(Args: String): Integer;
begin
  Result := -1;
  if not FileExists(Launcher()) then Exit;
  if not Exec(ExpandConstant('{cmd}'), '/d /c ""' + Launcher() + '" ' + Args + PortTail() + '"', '', SW_HIDE, ewWaitUntilTerminated, Result) then
    Result := -1;
end;

{ status --json of the installed alweice-hub, or '' }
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
  if Exec(ExpandConstant('{cmd}'), '/d /c ""' + Launcher() + '" status --json' + PortTail() + ' > "' + StatusFile + '""', '', SW_HIDE, ewWaitUntilTerminated, Code)
    and LoadStringFromFile(StatusFile, Status) then
    Result := UTF8Decode(Status);
end;

{ The app itself, not through cmd.exe; Setup has no ELECTRON_RUN_AS_NODE to pass on }
procedure StartApp(Args: String);
var
  Code: Integer;
begin
  if not ExecAsOriginalUser(AppExe(), Args + PortTail(), '', SW_SHOWNORMAL, ewNoWait, Code) then
    Log('Could not start ' + AppExe() + ': ' + SysErrorMessage(Code));
end;

function StripQuotes(S: String): String;
begin
  Result := Trim(S);
  if (Length(Result) >= 2) and (Result[1] = '"') and (Result[Length(Result)] = '"') then
    Result := Copy(Result, 2, Length(Result) - 2);
end;

function NoTrailingSlash(S: String): String;
begin
  Result := S;
  while (Length(Result) > 3) and (Result[Length(Result)] = '\') do
    Result := Copy(Result, 1, Length(Result) - 1);
end;

{ An alweice-hub on Setup's own PATH (user and system, expanded) that is not this app's: the npm version }
function NpmOnPath(): Boolean;
var
  Rest, Dir, Own: String;
  I: Integer;
begin
  Result := False;
  Own := Lowercase(NoTrailingSlash(ExpandConstant('{app}\bin')));
  Rest := GetEnv('PATH') + ';';
  while Rest <> '' do
  begin
    I := Pos(';', Rest);
    Dir := NoTrailingSlash(StripQuotes(Copy(Rest, 1, I - 1)));
    Delete(Rest, 1, I);
    if (Dir = '') or (Lowercase(Dir) = Own) then Continue;
    if FileExists(Dir + '\alweice-hub.cmd') or FileExists(Dir + '\alweice-hub.exe') then
    begin
      Log('The npm version is on PATH in ' + Dir);
      Result := True;
      Exit;
    end;
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  { The folder goes into cmd.exe command lines, where %...% would be expanded }
  if Pos('%', ExpandConstant('{app}')) > 0 then
  begin
    Result := CustomMessage('BadDir');
    Exit;
  end;
  FreshInstall := not FileExists(AppExe());
  if FreshInstall then
  begin
    if NpmOnPath() then Result := CustomMessage('NpmInstalled');
    Exit;
  end;
  // The installed copy's status --json comes from JSON.stringify, without spaces
  WasRunning := Pos('"desktop":{"running":true}', CoreStatus()) > 0;
  if WasRunning then
  begin
    if Hub('stop') <> 0 then
      Result := CustomMessage('StopFailed')
    else
      StoppedApp := True;
  end;
end;

procedure DeinitializeSetup();
var
  Code: Integer;
begin
  { Setup failed or was cancelled after it quit the app: bring the app that is there back }
  if StoppedApp and not Installed and FileExists(AppExe()) then
    ExecAsOriginalUser(AppExe(), '--resume' + PortTail(), '', SW_SHOWNORMAL, ewNoWait, Code);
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
  if CurStep = ssPostInstall then
  begin
    Installed := True;
    SetOnPath(True);
  end;
  { After the Finished page, where the Launch box has been read; a checked box opens the app through [Run] }
  if CurStep = ssDone then
  begin
    if FreshInstall then
    begin
      if WizardSilent() then
        StartApp('--background')
      else if (WizardForm.RunList.Items.Count = 0) or not WizardForm.RunList.Checked[0] then
        StartApp('--background');
    end
    else if WasRunning then
      StartApp('--resume');
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Code: Integer;
begin
  if CurUninstallStep = usUninstall then
  begin
    { Quits the whole app, whatever it answers; the Run value goes with uninsdeletevalue }
    Code := Hub('stop');
    Log('alweice-hub stop ended with ' + IntToStr(Code));
    DeleteFile(DataDir() + '\desktop.json');
  end;
  if CurUninstallStep = usPostUninstall then SetOnPath(False);
end;
