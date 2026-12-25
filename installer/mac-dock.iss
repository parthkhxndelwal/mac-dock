; Inno Setup script for mac-dock. Build with:
;   ISCC.exe /DAppVersion=0.1.0 installer\mac-dock.iss
; The setup.exe is per-user, needs no admin rights, and registers itself in
; Settings > Apps like any other Windows program.

#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif

#define AppName "mac-dock"
#define AppPublisher "Parth Khandelwal"
#define AppURL "https://github.com/parthkhxndelwal/mac-dock"

[Setup]
AppId={{516AEE67-2742-4DEB-A0C6-9E3451B6454E}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#AppURL}
AppSupportURL={#AppURL}/issues
AppUpdatesURL={#AppURL}/releases
VersionInfoVersion={#AppVersion}
VersionInfoCompany={#AppPublisher}
VersionInfoDescription={#AppName} installer
VersionInfoProductName={#AppName}
VersionInfoProductVersion={#AppVersion}
DefaultDirName={localappdata}\Programs\mac-dock
DefaultGroupName={#AppName}
DisableWelcomePage=yes
DisableDirPage=yes
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=no
RestartApplications=no
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
OutputDir=..\dist
OutputBaseFilename=mac-dock-setup
UninstallDisplayName={#AppName}
UninstallDisplayIcon={app}\mac-dock.exe

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "startup"; Description: "Start mac-dock automatically when I sign in"; GroupDescription: "Startup:"; Flags: checkedonce

[Files]
Source: "..\target\release\mac-dock.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{userstartup}\mac-dock"; Filename: "{app}\mac-dock.exe"; WorkingDir: "{app}"; Comment: "Start mac-dock when you sign in"; Tasks: startup
Name: "{group}\mac-dock"; Filename: "{app}\mac-dock.exe"; WorkingDir: "{app}"; Comment: "A macOS-style dock for Windows 11"
Name: "{group}\Uninstall mac-dock"; Filename: "{uninstallexe}"

[Run]
Filename: "{app}\mac-dock.exe"; Description: "Start mac-dock"; WorkingDir: "{app}"; Flags: nowait postinstall skipifsilent

[Code]
// Ask a running copy to quit and wait for its dock window to disappear.
// --quit only posts a message, so wait for the window and then give the
// guard process a moment to bring the taskbar back and exit before files
// are replaced or removed.
function StopDock(const Exe: String): Boolean;
var
  ResultCode: Integer;
  I: Integer;
begin
  Result := True;
  if not FileExists(Exe) then
    Exit;
  if FindWindowByClassName('MacDockWnd') = 0 then
    Exit;

  Log('Asking mac-dock to quit');
  Exec(Exe, '--quit', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  for I := 1 to 50 do
  begin
    if FindWindowByClassName('MacDockWnd') = 0 then
      Break;
    Sleep(100);
  end;
  if FindWindowByClassName('MacDockWnd') <> 0 then
  begin
    Result := False;
    Exit;
  end;

  Sleep(500);
  Exec(Exe, '--restore', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  if not StopDock(ExpandConstant('{app}\mac-dock.exe')) then
    Result := 'mac-dock is still running. Close it and try again.';
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
  begin
    if not StopDock(ExpandConstant('{app}\mac-dock.exe')) then
    begin
      // Let the uninstaller continue; Windows will remove the exe on reboot.
      Log('mac-dock did not close in time; continuing uninstall');
    end;
  end;
end;
