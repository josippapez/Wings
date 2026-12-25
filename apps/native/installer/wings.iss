; Wings' installer for Windows, for one person and without admin rights. scripts/setup-windows.ps1 compiles it with Inno
; Setup 6.7, and the app runs it again, silently, to update itself (src/updater/windows.rs).
;   Version  the version in Cargo.toml
;   Package  the folder scripts/package-windows.ps1 made; every file in it is installed under its own name
;   Names    those files' names, with commas between them
#ifndef Compression
  #define Compression "lzma2/max"
#endif
; What the app calls itself to Windows (`wings_connect::cli::IDENTIFIER`): notifications and the taskbar go by it.
#define Identifier "dev.wings.app"
; Held by every running Wings (`updater::mark_running`).
#define Running "dev.wings.app.running"

[Setup]
; Never change it: Windows and the installer find an earlier Wings by it.
AppId={{2B8B6B37-0348-4D39-95B7-5EBB8FB967A0}
AppName=Wings
AppVersion={#Version}
AppPublisher=Wings
AppPublisherURL=https://github.com/josippapez/Wings
AppSupportURL=https://github.com/josippapez/Wings/issues
UninstallDisplayName=Wings
UninstallDisplayIcon={app}\wings-native.exe
VersionInfoVersion={#Version}
SetupIconFile=..\assets\icon.ico
WizardStyle=modern dynamic
OutputBaseFilename=Wings-{#Version}-windows-x86_64-setup
Compression={#Compression}
SolidCompression=yes

PrivilegesRequired=lowest
DefaultDirName={autopf}\Wings
DisableDirPage=yes
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; Windows 11: nobody has run Wings on Windows 10.
MinVersion=10.0.22000

; Setup and the uninstaller ask for Wings to be closed instead of closing it, as its terminals end with it. Helpers that
; still run (`wings --mcp` in another terminal) don't matter: their files are moved, not replaced (`PrepareToInstall`).
AppMutex={#Running}
CloseApplications=no
ChangesEnvironment=yes

[Messages]
SetupAppRunningError=%1 is running.%n%nClose it, then click OK to continue. Its terminals and what runs in them end when it closes.
UninstallAppRunningError=%1 is running.%n%nClose it, then click OK to continue. Its terminals and what runs in them end when it closes.

[Tasks]
Name: desktopicon; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked
Name: command; Description: "Add the wings command to PATH"; Flags: unchecked

[Files]
Source: "{#Package}\*"; DestDir: "{app}"; Flags: ignoreversion
; In a folder of its own, so PATH gets only the command and none of the DLLs beside Wings.
Source: "wings.cmd"; DestDir: "{app}\bin"; Tasks: command; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Wings"; Filename: "{app}\wings-native.exe"; AppUserModelID: "{#Identifier}"
Name: "{autodesktop}\Wings"; Filename: "{app}\wings-native.exe"; AppUserModelID: "{#Identifier}"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Environment"; ValueType: expandsz; ValueName: "Path"; ValueData: "{olddata};{app}\bin"; Tasks: command; Check: not OnPath
; Wings' name on its notifications, which GPUI writes with the first one.
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\{#Identifier}"; Flags: dontcreatekey uninsdeletekey

[Run]
Filename: "{app}\wings-native.exe"; Description: "{cm:LaunchProgram,Wings}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
Type: filesandordirs; Name: "{app}\old"

[Code]
var
  // The folder Wings downloaded this setup to and waits in, when it runs it to update itself (`/UPDATE=`). Else empty.
  Update: String;
  // Where the files of the Wings that was installed wait until the new ones are all there.
  Aside: String;
  Installed: Boolean;
  // The files in the folder that are Wings': this version's, and those the installed one put there.
  Names: TStringList;

function InitializeSetup: Boolean;
begin
  Result := True;
  Update := ExpandConstant('{param:UPDATE}');
  if Update = '' then exit;
  // Wings quits once it sees this file, so it never closes for a setup that can't start.
  SaveStringToFile(Update + '\waiting', '', False);
  while CheckForMutexes('{#Running}') do Sleep(100);
  // Wings took it back if it gave up on this update and was closed later.
  Result := FileExists(Update + '\plan.json');
  if not Result then Update := '';
end;

// Kept for the next version, which takes away the files it doesn't have any more. It leaves any other file alone.
procedure RegisterPreviousData(Key: Integer);
begin
  SetPreviousData(Key, 'Names', '{#Names}');
end;

procedure ListNames;
var
  Before: TStringList;
  I: Integer;
begin
  Names := TStringList.Create;
  Names.CommaText := '{#Names}';
  Before := TStringList.Create;
  Before.CommaText := GetPreviousData('Names', '');
  for I := 0 to Before.Count - 1 do
    if Names.IndexOf(Before.Strings[I]) < 0 then Names.Add(Before.Strings[I]);
end;

// Puts back what PrepareToInstall moved. Inno Setup takes the new files away when an install fails, but it can't bring
// back the ones it replaced.
procedure PutBack;
var
  I: Integer;
  Name: String;
begin
  for I := 0 to Names.Count - 1 do begin
    Name := Names.Strings[I];
    if FileExists(Aside + '\' + Name) then begin
      DeleteFile(ExpandConstant('{app}\') + Name);
      RenameFile(Aside + '\' + Name, ExpandConstant('{app}\') + Name);
    end;
  end;
end;

// Moves the installed files out of the way, all of them or none. Windows lets a program that runs be moved but not
// replaced. A virus scanner can hold one for a moment, so each gets a few seconds.
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  I, Tries: Integer;
  Name: String;
begin
  Result := '';
  ListNames;
  DelTree(ExpandConstant('{app}\old'), True, True, True);
  Aside := GenerateUniqueName(ExpandConstant('{app}\old'), '');
  for I := 0 to Names.Count - 1 do begin
    Name := ExpandConstant('{app}\') + Names.Strings[I];
    if not FileExists(Name) then continue;
    ForceDirectories(Aside);
    Tries := 1;
    while not RenameFile(Name, Aside + '\' + Names.Strings[I]) do begin
      if Tries = 10 then begin
        Result := Names.Strings[I] + ' is in use by another program or can''t be replaced. Nothing was changed.';
        if Update <> '' then SaveStringToFile(Update + '\reason', Result, False);
        PutBack;
        exit;
      end;
      Sleep(500);
      Tries := Tries + 1;
    end;
  end;
end;

procedure CurStepChanged(Step: TSetupStep);
begin
  if Step = ssPostInstall then Installed := True;
end;

// Runs however setup ends, so Wings opens again after an update that failed too, and says so.
procedure DeinitializeSetup;
var
  Code: Integer;
begin
  if Aside <> '' then begin
    if not Installed then PutBack;
    // A program that still runs from there stays until the next setup.
    DelTree(ExpandConstant('{app}\old'), True, True, True);
  end;
  if Update <> '' then
    Exec(ExpandConstant('{param:DIR}\wings-native.exe'), '--update-restarted "' + Update + '"', '', SW_SHOWNORMAL, ewNoWait, Code);
end;

function WithoutCommand(const Path: String): String;
begin
  Result := ';' + Path + ';';
  StringChangeEx(Result, ';' + ExpandConstant('{app}\bin') + ';', ';', True);
  Result := Copy(Result, 2, Length(Result) - 2);
end;

function OnPath: Boolean;
var
  Path: String;
begin
  Result := RegQueryStringValue(HKCU, 'Environment', 'Path', Path) and (WithoutCommand(Path) <> Path);
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
var
  Path: String;
begin
  if Step <> usUninstall then exit;
  if RegQueryStringValue(HKCU, 'Environment', 'Path', Path) and (WithoutCommand(Path) <> Path) then
    RegWriteExpandStringValue(HKCU, 'Environment', 'Path', WithoutCommand(Path));
  if not UninstallSilent and (MsgBox('Also delete your Wings data: its projects, tabs, plugins and settings?' + #13#10#13#10 +
      'Choose No to keep it for the next time you install Wings.', mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES) then
    DelTree(ExpandConstant('{localappdata}\{#Identifier}'), True, True, True);
end;
