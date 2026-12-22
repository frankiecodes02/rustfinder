; Inno Setup script. Run build.ps1 instead of compiling this directly.

#ifndef Version
  #error Pass /DVersion=x.y.z
#endif
#ifndef Exe
  #error Pass /DExe=path\to\quickfind.exe
#endif

[Setup]
; Identifies quickfind to later versions of this installer. Never change it.
AppId={{7E0B7C52-3E0B-4B6C-9C1B-5A1F2D6E8A43}
AppName=quickfind
AppVersion={#Version}
AppVerName=quickfind {#Version}
AppPublisher=frankiecodes02
; For the current user only, so no administrator rights are needed.
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\quickfind
DisableDirPage=yes
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
WizardStyle=modern
SolidCompression=yes
OutputBaseFilename=quickfind-setup
UninstallDisplayIcon={app}\quickfind.exe
; quickfind is closed by the code below, since it has no visible window to close.
CloseApplications=no

[Tasks]
Name: autostart; Description: "Start quickfind when I sign in to Windows (recommended)"

[Files]
Source: "{#Exe}"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\quickfind"; Filename: "{app}\quickfind.exe"

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "quickfind"; ValueData: """{app}\quickfind.exe"" --hidden"; Flags: uninsdeletevalue; Tasks: autostart
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "quickfind"; Flags: deletevalue; Tasks: not autostart

[Run]
Filename: "{app}\quickfind.exe"; Description: "Start quickfind now"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; The list of file names that quickfind keeps to search quickly.
Type: files; Name: "{localappdata}\quickfind\index.bin"
Type: files; Name: "{localappdata}\quickfind\index.tmp"
Type: files; Name: "{localappdata}\quickfind\lock"
Type: dirifempty; Name: "{localappdata}\quickfind"

[Code]
procedure CloseQuickfind;
var
  Code: Integer;
begin
  { Windows does not let a running program be replaced or removed. }
  if Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM quickfind.exe', '', SW_HIDE, ewWaitUntilTerminated, Code) and (Code = 0) then
    Sleep(500);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  CloseQuickfind;
  Result := '';
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
begin
  if Step = usUninstall then
    CloseQuickfind;
end;
