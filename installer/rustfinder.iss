; Inno Setup script. Run build.ps1 instead of compiling this directly.

#ifndef Version
  #error Pass /DVersion=x.y.z
#endif
#ifndef Exe
  #error Pass /DExe=path\to\rustfinder.exe
#endif

[Setup]
; Identifies rustfinder to later versions of this installer. Never change it.
AppId={{7E0B7C52-3E0B-4B6C-9C1B-5A1F2D6E8A43}
AppName=rustfinder
AppVersion={#Version}
AppVerName=rustfinder {#Version}
AppPublisher=frankiecodes02
; For the current user only, so no administrator rights are needed.
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\rustfinder
; Versions before 0.1.2 were called quickfind and are in a folder of that name.
UsePreviousAppDir=no
DisableDirPage=yes
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
WizardStyle=modern
SolidCompression=yes
OutputBaseFilename=rustfinder-setup
UninstallDisplayIcon={app}\rustfinder.exe
; rustfinder is closed by the code below, since it has no visible window to close.
CloseApplications=no

[Tasks]
Name: autostart; Description: "Start rustfinder when I sign in to Windows (recommended)"

[InstallDelete]
; What versions before 0.1.2 installed, under the name quickfind.
Type: files; Name: "{localappdata}\Programs\quickfind\quickfind.exe"
Type: files; Name: "{localappdata}\Programs\quickfind\unins000.exe"
Type: files; Name: "{localappdata}\Programs\quickfind\unins000.dat"
Type: dirifempty; Name: "{localappdata}\Programs\quickfind"
Type: files; Name: "{userprograms}\quickfind.lnk"
Type: files; Name: "{localappdata}\quickfind\index.bin"
Type: files; Name: "{localappdata}\quickfind\index.tmp"
Type: files; Name: "{localappdata}\quickfind\lock"
Type: dirifempty; Name: "{localappdata}\quickfind"

[Files]
Source: "{#Exe}"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\rustfinder"; Filename: "{app}\rustfinder.exe"

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "quickfind"; Flags: deletevalue
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "rustfinder"; ValueData: """{app}\rustfinder.exe"" --hidden"; Flags: uninsdeletevalue; Tasks: autostart
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "rustfinder"; Flags: deletevalue; Tasks: not autostart

[Run]
Filename: "{app}\rustfinder.exe"; Description: "Start rustfinder now"; Flags: nowait postinstall skipifsilent
Filename: "{app}\rustfinder.exe"; Flags: nowait; Check: Updating

[UninstallDelete]
; The list of file names that rustfinder keeps to search quickly, and the settings.
Type: files; Name: "{localappdata}\rustfinder\index.bin"
Type: files; Name: "{localappdata}\rustfinder\index.tmp"
Type: files; Name: "{localappdata}\rustfinder\lock"
Type: files; Name: "{localappdata}\rustfinder\settings.txt"
Type: dirifempty; Name: "{localappdata}\rustfinder"

[Code]
{ rustfinder runs the installer with /UPDATE=1 to update itself. }
function Updating: Boolean;
begin
  Result := ExpandConstant('{param:update|0}') = '1';
end;

procedure CloseRustfinder;
var
  Code: Integer;
begin
  { Windows does not let a running program be replaced or removed. }
  if Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM rustfinder.exe /IM quickfind.exe', '', SW_HIDE, ewWaitUntilTerminated, Code) then
    Sleep(500);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  CloseRustfinder;
  Result := '';
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
begin
  if Step = usUninstall then
    CloseRustfinder;
end;
