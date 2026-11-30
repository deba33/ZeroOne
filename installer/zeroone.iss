; Inno Setup 6 script for ZeroOne.
;
; Build the app first, then compile this script:
;   cargo build --release
;   iscc installer\zeroone.iss
; Output: target\installer\ZeroOne-Setup-<version>.exe
;
; The version is read from the exe (set from Cargo.toml by build.rs),
; so there is nothing to bump here.

#define AppName "ZeroOne"
#define AppExe "zeroone.exe"
#define AppSrc "..\target\release\" + AppExe
#define AppVersion GetStringFileInfo(AppSrc, "ProductVersion")
#define AppUrl "https://github.com/deba33/ZeroOne"

[Setup]
; Never change AppId: Windows uses it to recognise upgrades and the uninstaller.
AppId={{1573927A-885F-4B4B-8643-29FD145F6DA2}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=deba33
AppPublisherURL={#AppUrl}
AppSupportURL={#AppUrl}/issues
AppUpdatesURL={#AppUrl}/releases
VersionInfoVersion={#AppVersion}

; Per-user install by default (no admin prompt) into %LOCALAPPDATA%\Programs;
; the user can choose "install for all users" on the first page.
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
DefaultDirName={autopf}\{#AppName}
DisableProgramGroupPage=yes
UsePreviousAppDir=yes

ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0

; Ask the user to close a running ZeroOne (matches src/platform/single_instance.rs).
AppMutex=Local\ZeroOne.SingleInstance.Mutex
CloseApplications=yes

LicenseFile=..\LICENSE.md
SetupIconFile=..\assets\zeroone.ico
UninstallDisplayIcon={app}\{#AppExe}
UninstallDisplayName={#AppName}
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
OutputDir=..\target\installer
OutputBaseFilename=ZeroOne-Setup-{#AppVersion}

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "startup"; Description: "Start ZeroOne when I sign in to Windows"; GroupDescription: "Startup:"; Flags: unchecked

[Files]
Source: "{#AppSrc}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Registry]
; Same value the in-app "Start with Windows" toggle writes (src/platform/autostart.rs),
; so the setting shows as on inside the app too.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "ZeroOne"; ValueData: """{app}\{#AppExe}"" --minimized"; Tasks: startup

[Run]
Filename: "{app}\{#AppExe}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent

[Code]
// The wizard can only show plain text or RTF, so LICENSE.md is converted to
// RTF when the wizard opens. Handles just the Markdown the license uses:
// # / ## headings, > quotes, <url> lines, [text](link), **bold**, ***bold italic***, `code`.

// Replaces Token alternately with OpenTag and CloseTag.
function ToggleReplace(S, Token, OpenTag, CloseTag: String): String;
var
  P: Integer;
  IsOpen: Boolean;
begin
  Result := '';
  IsOpen := False;
  P := Pos(Token, S);
  while P > 0 do
  begin
    Result := Result + Copy(S, 1, P - 1);
    if IsOpen then Result := Result + CloseTag else Result := Result + OpenTag;
    IsOpen := not IsOpen;
    Delete(S, 1, P + Length(Token) - 1);
    P := Pos(Token, S);
  end;
  Result := Result + S;
end;

// [text](target) -> text
function StripLinks(S: String): String;
var
  A, B, C: Integer;
  Rest: String;
begin
  Result := '';
  A := Pos('[', S);
  while A > 0 do
  begin
    Rest := Copy(S, A + 1, MaxInt);
    B := Pos('](', Rest);
    if B = 0 then Break;
    C := Pos(')', Copy(Rest, B + 2, MaxInt));
    if C = 0 then Break;
    Result := Result + Copy(S, 1, A - 1) + Copy(Rest, 1, B - 1);
    S := Copy(Rest, B + 2 + C, MaxInt);
    A := Pos('[', S);
  end;
  Result := Result + S;
end;

function MdInline(S: String): String;
begin
  StringChangeEx(S, '\', '\\', True);
  StringChangeEx(S, '{', '\{', True);
  StringChangeEx(S, '}', '\}', True);
  StringChangeEx(S, '`', '', True);
  S := StripLinks(S);
  S := ToggleReplace(S, '***', '{\b\i ', '}');
  Result := ToggleReplace(S, '**', '{\b ', '}');
end;

function MarkdownToRtf(Lines: TArrayOfString): String;
var
  I: Integer;
  L: String;
begin
  Result := '{\rtf1\ansi\deff0{\fonttbl{\f0\fswiss Segoe UI;}}\f0\fs17 ';
  for I := 0 to GetArrayLength(Lines) - 1 do
  begin
    L := Trim(Lines[I]);
    if L = '' then Continue;
    if Copy(L, 1, 3) = '## ' then
      Result := Result + '{\pard\sb160\sa60\b\fs19 ' + MdInline(Copy(L, 4, MaxInt)) + '\par}'
    else if Copy(L, 1, 2) = '# ' then
      Result := Result + '{\pard\sb120\sa60\b\fs24 ' + MdInline(Copy(L, 3, MaxInt)) + '\par}'
    else if Copy(L, 1, 2) = '> ' then
      Result := Result + '{\pard\li360\sa120\i ' + MdInline(Copy(L, 3, MaxInt)) + '\par}'
    else if (Copy(L, 1, 1) = '<') and (Copy(L, Length(L), 1) = '>') then
      Result := Result + '{\pard\sa120 ' + MdInline(Copy(L, 2, Length(L) - 2)) + '\par}'
    else
      Result := Result + '{\pard\sa120 ' + MdInline(L) + '\par}';
  end;
  Result := Result + '}';
end;

procedure InitializeWizard;
var
  Lines: TArrayOfString;
begin
  ExtractTemporaryFile('LICENSE.md');
  if LoadStringsFromFile(ExpandConstant('{tmp}\LICENSE.md'), Lines) then
    WizardForm.LicenseMemo.RTFText := MarkdownToRtf(Lines);
end;

// Remove what the app registers by itself at runtime. The user's data in
// %APPDATA%\ZeroOne is intentionally kept, so a reinstall picks it up again.
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
  begin
    RegDeleteValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Run', 'ZeroOne');
    RegDeleteKeyIncludingSubkeys(HKCU, 'Software\Classes\AppUserModelId\ZeroOne.Desktop');
  end;
end;
