; Sprawl's installer, built with Inno Setup 6 by `sprawl-release build`:
;   ISCC /DAppVersion=<x.y.z> /DSourceDir=<folder with sprawl.exe and the bootstrap DLL> /O<out> sprawl.iss
; Since 2.0 sprawl.exe is the port (crates/sprawl-next), which needs no Windows App Runtime.
; AppId, DefaultDirName, CloseApplications and the [Run] entries are what installed copies of
; 1.0.16 count on when they run this Setup to update (and AppId makes the Apps entry
; Sprawl_is1): they stay as they are, so 2.0 upgrades the same installation in place.
; For all users, in Program Files: only administrators can change Sprawl's files there, so an
; elevated Sprawl can't be changed by other programs running as the user (until 1.0.4 Sprawl
; installed per user, in %LOCALAPPDATA%\Programs). Updates run this Setup silently, after Sprawl
; has checked it against the release's signed manifest; the copy it starts runs as the user.

#ifndef AppVersion
  #error Pass /DAppVersion=x.y.z
#endif
#ifndef SourceDir
  #error Pass /DSourceDir=<folder with sprawl.exe>
#endif

[Setup]
AppId=Sprawl
AppName=Sprawl
AppVersion={#AppVersion}
AppVerName=Sprawl {#AppVersion}
AppPublisher=Sprawl
AppPublisherURL=https://github.com/Kaan88/sprawl
AppSupportURL=https://github.com/Kaan88/sprawl/issues
AppUpdatesURL=https://github.com/Kaan88/sprawl/releases
VersionInfoVersion={#AppVersion}
DefaultDirName={autopf}\Sprawl
; always Program Files: a per-user folder from before must not be picked up again
UsePreviousAppDir=no
DisableDirPage=yes
DefaultGroupName=Sprawl
DisableProgramGroupPage=yes
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputBaseFilename=Sprawl-Setup-{#AppVersion}
SetupIconFile=..\assets\sprawl.ico
UninstallDisplayIcon={app}\sprawl.exe
UninstallDisplayName=Sprawl
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
CloseApplications=yes
RestartApplications=no
MinVersion=10.0.17763

[Files]
Source: "{#SourceDir}\sprawl.exe"; DestDir: "{app}"; Flags: ignoreversion
; Not loaded by 2.0, but one of the files Sprawl's own updates and recovery copy expect in its
; folder (sprawl_install::FILES): the same file 1.0.16 installed.
Source: "{#SourceDir}\Microsoft.WindowsAppRuntime.Bootstrap.dll"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Sprawl"; Filename: "{app}\sprawl.exe"; Comment: "Disk space analyser"
Name: "{autodesktop}\Sprawl"; Filename: "{app}\sprawl.exe"; Tasks: desktopicon

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; Flags: unchecked

[Registry]
; the Apps entry of Sprawl 0.2.0-0.2.2's own installer, replaced by Inno's
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Uninstall\Sprawl"; Flags: deletekey
; "Scan with Sprawl" in Explorer, if it was turned on, goes with Sprawl
Root: HKCU; Subkey: "Software\Classes\Directory\shell\Sprawl"; Flags: dontcreatekey uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\Drive\shell\Sprawl"; Flags: dontcreatekey uninsdeletekey

[InstallDelete]
Type: files; Name: "{app}\sprawl.exe.old"
Type: files; Name: "{app}\Microsoft.WindowsAppRuntime.Bootstrap.dll.old"
Type: files; Name: "{app}\.sprawl-update\sprawl.exe"; Check: CanCleanStage
Type: files; Name: "{app}\.sprawl-update\Microsoft.WindowsAppRuntime.Bootstrap.dll"; Check: CanCleanStage
Type: dirifempty; Name: "{app}\.sprawl-update"; Check: CanCleanStage

[UninstallDelete]
Type: files; Name: "{app}\sprawl.exe.old"
Type: files; Name: "{app}\Microsoft.WindowsAppRuntime.Bootstrap.dll.old"
Type: files; Name: "{app}\.sprawl-update\sprawl.exe"; Check: CanCleanStage
Type: files; Name: "{app}\.sprawl-update\Microsoft.WindowsAppRuntime.Bootstrap.dll"; Check: CanCleanStage
Type: dirifempty; Name: "{app}\.sprawl-update"; Check: CanCleanStage
; the recovery copy of a previous update: only the names Sprawl writes there, so a runnable
; old sprawl.exe doesn't stay behind after uninstall
Type: files; Name: "{app}\.sprawl-recovery\sprawl.exe"; Check: CanCleanRecovery
Type: files; Name: "{app}\.sprawl-recovery\Microsoft.WindowsAppRuntime.Bootstrap.dll"; Check: CanCleanRecovery
Type: files; Name: "{app}\.sprawl-recovery\recovery.json"; Check: CanCleanRecovery
Type: files; Name: "{app}\.sprawl-recovery\READY"; Check: CanCleanRecovery
Type: files; Name: "{app}\.sprawl-recovery\README.txt"; Check: CanCleanRecovery
Type: dirifempty; Name: "{app}\.sprawl-recovery"; Check: CanCleanRecovery

[Run]
; as the user who started Setup, never with Setup's administrator rights
Filename: "{app}\sprawl.exe"; Parameters: "--from-setup"; Description: "Start Sprawl"; Flags: nowait postinstall skipifsilent runasoriginaluser
; an update from Sprawl (silent, /RESTARTSPRAWL): Sprawl opens again. Sprawl started this Setup
; already elevated, so there is no original user here: Sprawl, seeing --from-setup, opens again
; as the user itself
Filename: "{app}\sprawl.exe"; Parameters: "--from-setup"; Flags: nowait runasoriginaluser; Check: RestartWanted

[Messages]
WelcomeLabel2=This installs Sprawl {#AppVersion}, a disk space analyser, for all users of this PC, in Program Files. Windows asks for administrator rights.%n%nA copy of Sprawl installed only for you (1.0.4 and before) is removed the first time the new one starts.%n%nYour settings and scan history are kept.

[Code]
function RestartWanted: Boolean;
begin
  Result := WizardSilent and (Pos('/RESTARTSPRAWL', Uppercase(GetCmdTail)) > 0);
end;

function GetFileAttributesW(Name: String): Cardinal;
  external 'GetFileAttributesW@kernel32.dll stdcall';

{ A plain folder: there, a directory, and not a reparse point or an offline placeholder. }
function PlainDir(Path: String): Boolean;
var Attr: Cardinal;
begin
  Attr := GetFileAttributesW(Path);
  Result := (Attr <> $FFFFFFFF) and ((Attr and $10) <> 0) and
    ((Attr and ($400 or $1000 or $40000 or $400000)) = 0);
end;

function CanCleanStage: Boolean;
begin
  Result := PlainDir(ExpandConstant('{app}\.sprawl-update'));
end;

function CanCleanRecovery: Boolean;
begin
  Result := PlainDir(ExpandConstant('{app}\.sprawl-recovery'));
end;

function CurrentAccountSid: String;
var Output: TExecOutput; Code, I, J: Integer; Line, Sid: String;
begin
  Result := '';
  if not ExecAndCaptureOutput(ExpandConstant('{sys}\whoami.exe'), '/user /fo csv /nh', '', SW_HIDE, ewWaitUntilTerminated, Code, Output) then exit;
  if (Code <> 0) or Output.Error or (GetArrayLength(Output.StdOut) <> 1) then exit;
  Line := Trim(Output.StdOut[0]);
  J := Length(Line);
  while (J > 0) and (Line[J] <> ',') do J := J - 1;
  if J = 0 then exit;
  Sid := Trim(Copy(Line, J + 1, Length(Line)));
  if Length(Sid) < 6 then exit;
  if (Sid[1] <> '"') or (Sid[Length(Sid)] <> '"') then exit;
  Sid := Copy(Sid, 2, Length(Sid) - 2);
  if Copy(Sid, 1, 4) <> 'S-1-' then exit;
  for I := 5 to Length(Sid) do if not (((Sid[I] >= '0') and (Sid[I] <= '9')) or (Sid[I] = '-')) then exit;
  Result := Sid;
end;

function ExactTaskPrincipal(Xml, Sid: String): Boolean;
var StartAt, EndAt: Integer; Rest, Owner: String;
begin
  Result := False;
  StartAt := Pos('<UserId>', Xml);
  if StartAt = 0 then exit;
  Rest := Copy(Xml, StartAt + Length('<UserId>'), Length(Xml));
  EndAt := Pos('</UserId>', Rest);
  if EndAt = 0 then exit;
  Owner := Trim(Copy(Rest, 1, EndAt - 1));
  Rest := Copy(Rest, EndAt + Length('</UserId>'), Length(Rest));
  Result := (Owner = Sid) and (Pos('<UserId>', Rest) = 0);
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
var Sid, Xml: String; Code, I: Integer; Output: TExecOutput;
begin
  if Step <> usUninstall then exit;
  Sid := CurrentAccountSid;
  if Sid = '' then exit;
  Exec(ExpandConstant('{sys}\schtasks.exe'), '/Delete /TN "Sprawl low-space check ' + Sid + '" /F', '', SW_HIDE, ewWaitUntilTerminated, Code);
  { The old shared name is removed only when its principal is this exact account. }
  if not ExecAndCaptureOutput(ExpandConstant('{sys}\schtasks.exe'), '/Query /TN "Sprawl low-space check" /XML', '', SW_HIDE, ewWaitUntilTerminated, Code, Output) then exit;
  if (Code <> 0) or Output.Error then exit;
  Xml := '';
  for I := 0 to GetArrayLength(Output.StdOut) - 1 do Xml := Xml + Trim(Output.StdOut[I]);
  if ExactTaskPrincipal(Xml, Sid) then
    Exec(ExpandConstant('{sys}\schtasks.exe'), '/Delete /TN "Sprawl low-space check" /F', '', SW_HIDE, ewWaitUntilTerminated, Code);
end;
