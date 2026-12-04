; Windows installer for Alweice Agent Hub, built by scripts/package.ts:
; iscc /DVersion=<v> /DCore=<core folder> /DDesktop=<unpacked desktop app> /DOutDir=<release> setup.iss
; Silent: /VERYSILENT [/MERGETASKS="!desktop"]. /PORT=<n> is for tests only.

#define AppName "Alweice Agent Hub"
#define DesktopExe "Alweice Agent Hub.exe"

[Setup]
AppId={{6B8A1F0E-2C4D-4E7A-9B1F-5A3C7D2E9F41}
AppName={#AppName}
AppVersion={#Version}
AppPublisher=Alweice
AppPublisherURL=https://github.com/always0537/alweice-agent-hub
DefaultDirName={localappdata}\Programs\AlweiceHub
DisableDirPage=yes
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#OutDir}
OutputBaseFilename=alweice-hub-{#Version}-win-x64
SetupIconFile=..\icon.ico
UninstallDisplayIcon={app}\icon.ico
UninstallDisplayName={#AppName}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ChangesEnvironment=yes
CloseApplications=force
RestartApplications=no
UsedUserAreasWarning=no
ShowLanguageDialog=no

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "zhtw"; MessagesFile: "ChineseTraditional.isl"

[CustomMessages]
en.TaskDesktop=Desktop app (a window and a tray icon)
zhtw.TaskDesktop=桌面程式（視窗與系統匣圖示）
en.TaskPath=Add the alweice-hub command to PATH
zhtw.TaskPath=把 alweice-hub 指令加進 PATH
en.OpenHub=Open Alweice Agent Hub
zhtw.OpenHub=開啟 Alweice Agent Hub
en.StopFailed=The running Hub did not stop, so nothing was changed. Close it with alweice-hub stop and run Setup again.
zhtw.StopFailed=執行中的 Hub 沒有停下來，所以沒有做任何更改。請先執行 alweice-hub stop 再重新安裝。
en.StartFailed=The Hub was installed but did not start. See %1
zhtw.StartFailed=Hub 已經安裝，但沒有啟動。請看 %1

[Tasks]
Name: "desktop"; Description: "{cm:TaskDesktop}"
Name: "path"; Description: "{cm:TaskPath}"

[InstallDelete]
Type: filesandordirs; Name: "{app}\runtime"
Type: filesandordirs; Name: "{app}\app"
Type: filesandordirs; Name: "{app}\bin"
Type: filesandordirs; Name: "{app}\desktop"

[Files]
Source: "{#Core}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "{#Desktop}\*"; DestDir: "{app}\desktop"; Tasks: desktop; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "..\icon.ico"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\desktop\{#DesktopExe}"; Tasks: desktop
; conhost --headless keeps a console window from flashing
Name: "{autoprograms}\{#AppName}"; Filename: "{sys}\conhost.exe"; Parameters: "--headless ""{app}\runtime\node.exe"" ""{app}\app\server\cli.ts"" open {code:PortArg}"; IconFilename: "{app}\icon.ico"; Comment: "{cm:OpenHub}"; Tasks: not desktop

[Run]
Filename: "{app}\desktop\{#DesktopExe}"; Description: "{cm:OpenHub}"; Tasks: desktop; Flags: postinstall nowait skipifsilent

[UninstallRun]
Filename: "{app}\runtime\node.exe"; Parameters: """{app}\app\server\cli.ts"" uninstall {code:PortArg}"; Flags: runhidden waituntilterminated; RunOnceId: "HubUninstall"

[Code]
var
  WasRunning, Installed: Boolean;

function PortArg(Param: String): String;
begin
  Result := ExpandConstant('{param:PORT|}');
  if Result <> '' then Result := '--port ' + Result;
end;

function Hub(Command: String): Integer;
var
  Node: String;
begin
  Result := 0;
  Node := ExpandConstant('{app}\runtime\node.exe');
  if not FileExists(Node) then Exit;
  if not Exec(Node, '"' + ExpandConstant('{app}\app\server\cli.ts') + '" ' + Command + ' ' + PortArg(''), '', SW_HIDE, ewWaitUntilTerminated, Result) then
    Result := -1;
end;

function HubRunning(): Boolean;
var
  StatusFile: String;
  Status: AnsiString;
  Code: Integer;
begin
  Result := False;
  StatusFile := ExpandConstant('{tmp}\status.json');
  if not FileExists(ExpandConstant('{app}\runtime\node.exe')) then Exit;
  if Exec(ExpandConstant('{cmd}'), '/d /c ""' + ExpandConstant('{app}\runtime\node.exe') + '" "' + ExpandConstant('{app}\app\server\cli.ts') + '" status --json ' + PortArg('') + ' > "' + StatusFile + '""', '', SW_HIDE, ewWaitUntilTerminated, Code)
    and LoadStringFromFile(StatusFile, Status) then
    Result := Pos('"state":"running"', String(Status)) > 0;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  WasRunning := HubRunning();
  if Hub('stop') <> 0 then Result := CustomMessage('StopFailed');
end;

procedure DeinitializeSetup();
begin
  if WasRunning and not Installed then Hub('start');
end;

function BinDir(): String;
begin
  Result := ExpandConstant('{app}\bin');
end;

function PathParts(): String;
begin
  if not RegQueryStringValue(HKCU, 'Environment', 'Path', Result) then Result := '';
end;

procedure SetOnPath(Add: Boolean);
var
  Path, Padded, Dir: String;
  I: Integer;
begin
  Path := PathParts();
  Dir := BinDir();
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
  SetOnPath(WizardIsTaskSelected('path'));
  if Hub('install') <> 0 then
    SuppressibleMsgBox(FmtMessage(CustomMessage('StartFailed'), [ExpandConstant('{%USERPROFILE}') + '\.alweice-agent-hub\logs\hub.log']), mbError, MB_OK, IDOK);
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then SetOnPath(False);
end;
