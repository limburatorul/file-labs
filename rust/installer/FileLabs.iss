; Inno Setup script for File Labs 2 (Rust). Build it through build.ps1, which builds the exe first and passes the version in.
; The same AppId, folder, exe name and command-line switches as File Labs 1.0 (installer\FileLabs.iss at the repository's
; root): 1.0's updater installs this over itself, and sister apps keep finding File Labs where it was.

#define AppName "File Labs"
#define AppExe "FileLabs.exe"
#define AppPublisher "Protagonist Labs"
#define AppIdGuid "{7E4C2B9A-3F1D-4C8E-9A6B-51D0C2E8F4A7}"

#ifndef AppVersion
  #define AppVersion "2.0.0"
#endif

[Setup]
; Never change AppId: it ties an update to the installation it replaces, and Shelf, Reel, SpaceScan, Backup Labs and
; Stash find File Labs through its uninstall entry (DisplayIcon) when its card is missing.
AppId={{#AppIdGuid}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
VersionInfoVersion={#AppVersion}

; Per machine (ecosystem v3): Program Files\ProtagonistLabs, data in %AppData%\ProtagonistLabs\File Labs. The HKCU keys
; (default file manager, Run) are per user: the app writes them, started as the signed-in user (runasoriginaluser).
PrivilegesRequired=admin
DefaultDirName={autopf}\ProtagonistLabs\{#AppName}
UsePreviousAppDir=no
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
DisableDirPage=auto
UninstallDisplayIcon={app}\{#AppExe}
UninstallDisplayName={#AppName}
UsedUserAreasWarning=no

ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0

; Tells Explorer to drop its cached icons when setup ends (SHCNE_ASSOCCHANGED): a taskbar pin or shortcut otherwise
; keeps the blank icon it cached for 2.0.0, which had none in the exe.
ChangesAssociations=yes
CloseApplications=force
RestartApplications=no

OutputDir=..\dist
OutputBaseFilename=FileLabs-{#AppVersion}-setup
SetupIconFile=..\assets\app.ico
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
; the build passes the "certum" sign tool when the certificate is there; Inno signs the installer and the uninstaller
#ifdef Signed
SignTool=certum
SignedUninstaller=yes
#endif

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "defaultfm"; Description: "Use File Labs instead of File Explorer (opening folders and drives, Win+E). Can be changed later in Settings."; GroupDescription: "Windows integration:"; Flags: unchecked
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Shortcuts:"; Flags: unchecked

[InstallDelete]
; File Labs 1.0 was .NET: its runtime, libraries, translations of the runtime and the editor's web files go. 2.0 is one exe.
Type: files; Name: "{app}\*.dll"
Type: files; Name: "{app}\*.json"
Type: files; Name: "{app}\*.pdb"
Type: files; Name: "{app}\*.xml"
Type: files; Name: "{app}\createdump.exe"
Type: files; Name: "{app}\File Labs Agent.lnk"
Type: filesandordirs; Name: "{app}\Editor"
Type: filesandordirs; Name: "{app}\runtimes"
Type: filesandordirs; Name: "{app}\cs"
Type: filesandordirs; Name: "{app}\de"
Type: filesandordirs; Name: "{app}\es"
Type: filesandordirs; Name: "{app}\fr"
Type: filesandordirs; Name: "{app}\it"
Type: filesandordirs; Name: "{app}\ja"
Type: filesandordirs; Name: "{app}\ko"
Type: filesandordirs; Name: "{app}\pl"
Type: filesandordirs; Name: "{app}\pt-BR"
Type: filesandordirs; Name: "{app}\ru"
Type: filesandordirs; Name: "{app}\tr"
Type: filesandordirs; Name: "{app}\zh-Hans"
Type: filesandordirs; Name: "{app}\zh-Hant"

[Files]
Source: "..\target\dist\{#AppExe}"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
; what a silent install starts when the app sat in the notification area: explorer.exe passes no arguments, a shortcut does
Name: "{app}\{#AppName} tray"; Filename: "{app}\{#AppExe}"; Parameters: "--tray"
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExe}"
Name: "{group}\Uninstall {#AppName}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Run]
; As the signed-in user: the cards the sister apps read (apps\filelabs.json, data\filelabs.items.json).
Filename: "{app}\{#AppExe}"; Parameters: "--installed"; Flags: runhidden waituntilterminated runasoriginaluser
; The app writes the keys itself (same code as the Settings switch). Not on an update, where Setup remembers the task:
; the keys already name this exe, which kept its path.
Filename: "{app}\{#AppExe}"; Parameters: "--set-default"; StatusMsg: "Setting File Labs as the default file manager..."; Flags: runhidden waituntilterminated runasoriginaluser; Tasks: defaultfm; Check: not WizardSilent
; A silent install is File Labs updating itself or Launchpad: start it again, as the user, through explorer.exe
; (runasoriginaluser alone only works when Setup asked for UAC itself, and Launchpad's elevated copy doesn't).
Filename: "{win}\explorer.exe"; Parameters: """{app}\{#AppExe}"""; Flags: nowait runasoriginaluser; Check: ComesBackOpen
Filename: "{win}\explorer.exe"; Parameters: """{app}\{#AppName} tray.lnk"""; Flags: nowait runasoriginaluser; Check: ComesBackInTray
Filename: "{app}\{#AppExe}"; Description: "Launch {#AppName}"; Flags: nowait postinstall skipifsilent runasoriginaluser

[Registry]
; Settings → "Start with Windows" writes this value; nothing is written here, it only goes on uninstall
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "File Labs"; Flags: uninsdeletevalue dontcreatekey

[UninstallRun]
; Hand folders back to File Explorer before the exe the keys point at disappears.
Filename: "{app}\{#AppExe}"; Parameters: "--unset-default"; Flags: runhidden waituntilterminated; RunOnceId: "UnsetDefault"

[UninstallDelete]
Type: filesandordirs; Name: "{userappdata}\ProtagonistLabs\{#AppName}"
Type: filesandordirs; Name: "{userappdata}\FileLabs"

[Code]
{ How the app was before Setup closed it, so that a silent install (the app's own update, or Launchpad's) leaves it the same
  way: a window comes back as a window, an app that sat in the notification area goes back there, a closed one stays closed. }
function FindWindowExW(Parent, After: HWND; ClassName, Title: Cardinal): HWND; external 'FindWindowExW@user32.dll stdcall';
function IsWindowVisible(Wnd: HWND): BOOL; external 'IsWindowVisible@user32.dll stdcall';
function GetWindowTextLengthW(Wnd: HWND): Integer; external 'GetWindowTextLengthW@user32.dll stdcall';
function GetWindowLongW(Wnd: HWND; Index: Integer): Longint; external 'GetWindowLongW@user32.dll stdcall';
function GetWindowThreadProcessId(Wnd: HWND; var ProcessId: Cardinal): Cardinal; external 'GetWindowThreadProcessId@user32.dll stdcall';
function OpenProcess(Access: Cardinal; Inherit: BOOL; ProcessId: Cardinal): THandle; external 'OpenProcess@kernel32.dll stdcall';
function QueryFullProcessImageNameW(Process: THandle; Flags: Cardinal; Name: String; var Size: Cardinal): BOOL; external 'QueryFullProcessImageNameW@kernel32.dll stdcall';
function CloseHandle(Handle: THandle): BOOL; external 'CloseHandle@kernel32.dll stdcall';

var
  WasRunning, WasOpen: Boolean;

procedure NoteWindows(Exe: String);
var
  Wnd: HWND;
  ProcessId, Size: Cardinal;
  Process: THandle;
  Name: String;
begin
  Wnd := FindWindowExW(0, 0, 0, 0);
  while Wnd <> 0 do
  begin
    ProcessId := 0;
    GetWindowThreadProcessId(Wnd, ProcessId);
    Process := OpenProcess($1000, False, ProcessId);  { PROCESS_QUERY_LIMITED_INFORMATION }
    if Process <> 0 then
    begin
      Size := 1024;
      Name := StringOfChar(' ', Size);
      if QueryFullProcessImageNameW(Process, 0, Name, Size) then if CompareText(ExtractFileName(Copy(Name, 1, Size)), Exe) = 0 then
      begin
        WasRunning := True;
        { on the screen or minimized, with a title, and not a tool window (a flyout, a tooltip, a desktop widget) }
        if IsWindowVisible(Wnd) then if (GetWindowTextLengthW(Wnd) > 0) and ((GetWindowLongW(Wnd, -20) and $80) = 0) then WasOpen := True;
      end;
      CloseHandle(Process);
    end;
    Wnd := FindWindowExW(0, Wnd, 0, 0);
  end;
end;

function ComesBackOpen(): Boolean;
begin
  Result := WizardSilent and WasOpen;
end;

function ComesBackInTray(): Boolean;
begin
  Result := WizardSilent and WasRunning and not WasOpen;
end;

{ Setup cannot replace files the running app holds open, so stop it first. }
procedure StopFileLabs();
var
  ResultCode: Integer;
begin
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM {#AppExe}', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Sleep(300);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  I: Integer;
begin
  NoteWindows('{#AppExe}');
  { an update started from File Labs (always silent): give its window time to save and close before it is stopped }
  if WizardSilent then
  begin
    { past the UAC question: File Labs, waiting for this mutex, saves and closes }
    CreateMutex('FileLabsInstalling-' + GetUserNameString);
    for I := 1 to 50 do
      if CheckForMutexes('FileLabs-' + GetUserNameString) then Sleep(200) else Break;
  end;
  StopFileLabs();
  Result := '';
end;

function InitializeUninstall(): Boolean;
begin
  StopFileLabs();
  Result := True;
end;

{ A silent Setup (the app's own update) that ends without installing, a file it could not replace say, has already closed
  the app: start the copy that is there again, and it offers the update as before. }
var
  UpdateBegun, UpdateIsIn: Boolean;

<event('InitializeWizard')>
procedure NoteBegun();
begin
  UpdateBegun := WizardSilent;
end;

<event('CurStepChanged')>
procedure NoteInstalled(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then UpdateIsIn := True;
end;

<event('DeinitializeSetup')>
procedure StartAgain();
var
  Again: String;
  ResultCode: Integer;
begin
  if UpdateBegun and WasRunning and not UpdateIsIn and FileExists(ExpandConstant('{app}\{#AppExe}')) then
  begin
    Again := ExpandConstant('{app}\{#AppName} tray.lnk');
    if WasOpen or not FileExists(Again) then Again := ExpandConstant('{app}\{#AppExe}');
    ExecAsOriginalUser(ExpandConstant('{win}\explorer.exe'), '"' + Again + '"', '', SW_SHOWNORMAL, ewNoWait, ResultCode);
  end;
end;
