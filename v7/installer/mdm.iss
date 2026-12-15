; Media Downloader 7.1 setup (Inno Setup 6). Build: installer\build.ps1
; The same AppId as 7.0: 7.1 installs over it, in its folder, and takes its place.
;
; /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /relaunch=1   what the app's "Update now" runs:
;   setup asks the running app to save and quit (mediadownloader.exe /exit), installs, and
;   starts it again.

#ifndef AppVersion
  #error AppVersion is not set: build with installer\build.ps1
#endif
#define AppName "Media Downloader"
#define AppExe "mediadownloader.exe"
#define Root ".."
#ifndef Bin
  #define Bin Root + "\target\release"
#endif

[Setup]
AppId={{A3DF9218-6BB4-4E3D-B8AA-4EB88F3B5B10}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=Media Downloader
AppPublisherURL=https://github.com/umar-vai/Media-Downloader
AppSupportURL=https://github.com/umar-vai/Media-Downloader/issues
AppUpdatesURL=https://github.com/umar-vai/Media-Downloader/releases
DefaultDirName={autopf}\{#AppName}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
UsedUserAreasWarning=no
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
WizardStyle=modern
SetupIconFile={#Root}\assets\mdm.ico
UninstallDisplayIcon={app}\{#AppExe}
UninstallDisplayName={#AppName}
OutputDir={#Root}\target\dist
OutputBaseFilename=MediaDownloader-{#AppVersion}-setup
Compression=lzma2/ultra64
SolidCompression=yes
CloseApplications=no
VersionInfoVersion={#AppVersion}.0
VersionInfoTextVersion={#AppVersion}
VersionInfoDescription={#AppName} setup
VersionInfoProductName={#AppName}

[CustomMessages]
TaskStartup=Start {#AppName} when &Windows starts
TaskGroupOther=Other:
Launch=Start {#AppName}

[Tasks]
Name: "startup"; Description: "{cm:TaskStartup}"
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:TaskGroupOther}"; Flags: unchecked

[InstallDelete]
; What 7.0 had and 7.1 doesn't (7.1 is one program; it writes the browser extension and
; fetches yt-dlp and ffmpeg itself).
Type: files; Name: "{app}\mediadownloader-nmhost.exe"
Type: files; Name: "{app}\mediadownloader-cli.exe"
Type: files; Name: "{app}\mediadownloader-mcp.exe"
Type: files; Name: "{app}\MediaDownloaderTools.exe"
Type: files; Name: "{app}\com.mediadownloader.host*.json"
Type: filesandordirs; Name: "{app}\extension"
Type: filesandordirs; Name: "{app}\_internal"
Type: filesandordirs; Name: "{app}\browser_extension"
Type: files; Name: "{app}\tmp*.tmp"

[Files]
Source: "{#Bin}\{#AppExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Root}\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "MediaDownloader"; ValueData: """{app}\{#AppExe}"" --tray"; Flags: uninsdeletevalue; Tasks: startup

[Run]
Filename: "{app}\{#AppExe}"; Description: "{cm:Launch}"; Flags: nowait postinstall skipifsilent
Filename: "{app}\{#AppExe}"; Flags: nowait runasoriginaluser; Check: Relaunch

[UninstallDelete]
Type: files; Name: "{app}\com.mediadownloader.host*.json"

[Code]
const
  { 7.1's single-instance mutex, and 7.0's. }
  Mutex71 = 'Local\MediaDownloader71';
  Mutex70 = 'MediaDownloader.Running';

{ /relaunch=1 (the app's Update now): start it again after installing. }
function Relaunch: Boolean;
begin
  Result := ExpandConstant('{param:relaunch|0}') = '1';
end;

function AppRunning: Boolean;
begin
  Result := CheckForMutexes(Mutex71) or CheckForMutexes(Mutex70);
end;

{ Ask a running copy (7.0 or 7.1) to save and quit, and wait up to 15 s for it; then make sure
  nothing still runs the program file. }
procedure ExitRunningApp(Exe: String);
var
  Code, Waited: Integer;
begin
  if AppRunning and FileExists(Exe) then
  begin
    Exec(Exe, '/exit', '', SW_HIDE, ewWaitUntilTerminated, Code);
    Waited := 0;
    while AppRunning and (Waited < 15000) do
    begin
      Sleep(250);
      Waited := Waited + 250;
    end;
  end;
  if AppRunning then
    Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM {#AppExe}', '', SW_HIDE, ewWaitUntilTerminated, Code);
end;

{ 7.0's browser connection (native messaging host): unregistered before its program goes. }
procedure ForgetOldHost;
var
  Host: String;
  Code: Integer;
begin
  Host := ExpandConstant('{app}\mediadownloader-nmhost.exe');
  if FileExists(Host) then
  begin
    if IsAdminInstallMode then
      Exec(Host, '--unregister --all-users', '', SW_HIDE, ewWaitUntilTerminated, Code)
    else
      Exec(Host, '--unregister', '', SW_HIDE, ewWaitUntilTerminated, Code);
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  ExitRunningApp(ExpandConstant('{app}\{#AppExe}'));
  ForgetOldHost;
  Result := '';
end;

function InitializeUninstall(): Boolean;
begin
  ExitRunningApp(ExpandConstant('{app}\{#AppExe}'));
  Result := True;
end;
