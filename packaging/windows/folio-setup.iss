; Folio-Setup.exe: a graphical wrapper around install.ps1.
; Design: docs/superpowers/specs/2026-12-22-folio-windows-setup-design.md
;
; Build it with scripts/build-setup.ps1, which passes:
;   /DAppVersion=<x.y.z>   version of the embedded archive
;   /DArchive=<path>       release zip (folio-<x.y.z>-x86_64-pc-windows-msvc.zip)
;   /DSums=<path>          SHA256SUMS file that lists the zip
;
; install.ps1 owns the installed layout, PATH, shortcut and dependencies. This
; file only runs it and registers the entry in "Installed apps".

#ifndef AppVersion
  #error AppVersion is not defined. Build with scripts/build-setup.ps1.
#endif
#ifndef Archive
  #error Archive is not defined. Build with scripts/build-setup.ps1.
#endif
#ifndef Sums
  #error Sums is not defined. Build with scripts/build-setup.ps1.
#endif
#if Ver < EncodeVer(6, 7, 0)
  #error Inno Setup 6.7 or newer is required.
#endif

; VersionInfoVersion accepts numbers only: 0.4.0-rc.1 becomes 0.4.0.
#define NumericVersion Pos("-", AppVersion) > 0 ? Copy(AppVersion, 1, Pos("-", AppVersion) - 1) : AppVersion
#define RepoUrl "https://github.com/GustavoCardilho/folio"

[Setup]
; Never change AppId: updates and the uninstall entry are found through it.
AppId={{B0020073-8396-43D3-A2E1-10A4426D38C3}
AppName=Folio
AppVersion={#AppVersion}
AppPublisher=GustavoCardilho
AppPublisherURL={#RepoUrl}
AppSupportURL={#RepoUrl}/issues
AppUpdatesURL={#RepoUrl}/releases
AppCopyright=Copyright (C) GustavoCardilho. AGPL-3.0-only.
VersionInfoVersion={#NumericVersion}
VersionInfoTextVersion={#AppVersion}
LicenseFile=..\..\LICENSE
SetupIconFile=..\..\app\src-tauri\icons\icon.ico
UninstallDisplayName=Folio
UninstallDisplayIcon={uninstallexe}

PrivilegesRequired=lowest
; On by default since Inno Setup 6.7. It keeps this process and install.ps1 from
; following junctions made without administrator rights, and current\ is one: an
; ordinary user got "The installed files were not found". It protects programs
; that run elevated; this one never asks to, and only writes to the user's folder.
RedirectionGuard=no
ArchitecturesAllowed=x64os
ArchitecturesInstallIn64BitMode=x64os
MinVersion=10.0

; Only the uninstaller and install.ps1 live here. It must stay outside the
; install root, which install.ps1 deletes while the uninstaller is running.
DefaultDirName={localappdata}\Programs\FolioSetup
UsePreviousAppDir=no
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableWelcomePage=no
; install.ps1 closes the app; nothing in FolioSetup is ever in use.
CloseApplications=no
SetupMutex=FolioSetupMutex

WizardStyle=modern
ShowLanguageDialog=auto
#if FileExists(AddBackslash(SourcePath) + "assets\wizard.bmp")
WizardImageFile=assets\wizard.bmp
#endif
#if FileExists(AddBackslash(SourcePath) + "assets\wizard-small.bmp")
WizardSmallImageFile=assets\wizard-small.bmp
#endif

OutputBaseFilename=Folio-Setup
Compression=lzma2
SolidCompression=no

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "ptbr"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"

[CustomMessages]
en.ReadyLocation=Folio will be installed for your user only, in:
ptbr.ReadyLocation=O Folio será instalado só para o seu usuário, em:
en.ReadyDownloads=If they are missing, these are downloaded from the internet:
ptbr.ReadyDownloads=Se ainda não existirem, estes itens serão baixados da internet:
en.ReadyDownloadsList=uv and the image engine, Microsoft Edge WebView2
ptbr.ReadyDownloadsList=uv e o motor de imagens, Microsoft Edge WebView2
en.InstallingTitle=Installing Folio
ptbr.InstallingTitle=Instalando o Folio
en.InstallingDescription=Copying Folio and downloading its image engine.
ptbr.InstallingDescription=Copiando o Folio e baixando o motor de imagens.
en.InstallingStatus=This can take a few minutes. Please wait...
ptbr.InstallingStatus=Isso pode levar alguns minutos. Aguarde...
en.AppRunningInstall=Folio is open. Setup needs to close it to continue.%n%nFinish what you are doing in Folio, then click OK. Click Cancel to go back.
ptbr.AppRunningInstall=O Folio está aberto. O instalador precisa fechá-lo para continuar.%n%nTermine o que está fazendo no Folio e clique em OK. Clique em Cancelar para voltar.
en.AppRunningUninstall=Folio is open. It needs to be closed to be removed.%n%nFinish what you are doing in Folio, then click OK. Click Cancel to keep Folio.
ptbr.AppRunningUninstall=O Folio está aberto. Ele precisa ser fechado para ser removido.%n%nTermine o que está fazendo no Folio e clique em OK. Clique em Cancelar para manter o Folio.
en.InstallFailed=Folio could not be installed.%n%n%1%n%nDetails are in this file:%n%2
ptbr.InstallFailed=Não foi possível instalar o Folio.%n%n%1%n%nOs detalhes estão neste arquivo:%n%2
en.UninstallFailed=Folio could not be removed.%n%n%1%n%nDetails are in this file:%n%2
ptbr.UninstallFailed=Não foi possível remover o Folio.%n%n%1%n%nOs detalhes estão neste arquivo:%n%2
en.ScriptExitCode=The PowerShell script ended with code %1.
ptbr.ScriptExitCode=O script do PowerShell terminou com o código %1.
en.ScriptNotStarted=Windows PowerShell could not be started: %1
ptbr.ScriptNotStarted=Não foi possível iniciar o Windows PowerShell: %1
en.ScriptMissing=This file is missing: %1
ptbr.ScriptMissing=Este arquivo não foi encontrado: %1
en.RepairThenUninstall=To fix this, run Folio-Setup.exe again to repair Folio. Then uninstall it.
ptbr.RepairThenUninstall=Para resolver, execute o Folio-Setup.exe de novo para reparar o Folio. Depois, desinstale-o.
en.FilesMissing=The installed files were not found in %1.
ptbr.FilesMissing=Os arquivos instalados não foram encontrados em %1.
en.EngineMissing=Folio is installed, but its image engine could not be downloaded. Converting text works; figures do not yet.%n%nConnect to the internet and run Folio-Setup.exe again. Details are in this file:%n%1
ptbr.EngineMissing=O Folio foi instalado, mas não foi possível baixar o motor de imagens. A conversão de texto funciona; as figuras, ainda não.%n%nConecte-se à internet e execute o Folio-Setup.exe de novo. Os detalhes estão neste arquivo:%n%1
en.WebViewMissing=Folio is installed, but Microsoft Edge WebView2 could not be installed. The Folio window needs it to open.%n%nConnect to the internet and run Folio-Setup.exe again. Details are in this file:%n%1
ptbr.WebViewMissing=O Folio foi instalado, mas não foi possível instalar o Microsoft Edge WebView2. A janela do Folio precisa dele para abrir.%n%nConecte-se à internet e execute o Folio-Setup.exe de novo. Os detalhes estão neste arquivo:%n%1
en.OpenFolio=Open Folio
ptbr.OpenFolio=Abrir o Folio

[Files]
; Extracted to {tmp} by PrepareToInstall, never copied by the normal install.
Source: "{#Archive}"; Flags: dontcopy nocompression
Source: "{#Sums}"; Flags: dontcopy
; Also extracted to {tmp}; this copy is what the uninstaller runs.
Source: "..\..\install.ps1"; DestDir: "{app}"; Flags: ignoreversion

[Run]
; Through Explorer, so the app gets the refreshed PATH and finds a new uv.
Filename: "{win}\explorer.exe"; Parameters: """{code:GetAppExe}"""; Description: "{cm:OpenFolio}"; Flags: nowait postinstall skipifsilent; Check: CanOpenFolio

[Code]
const
  AppProcessName = 'folio-app.exe';
  SetupLogName = 'Folio-Setup.log';
  ScriptErrorPrefix = 'Error: ';
  WebView2Key = 'Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}';

var
  ProgressPage: TOutputMarqueeProgressWizardPage;
  ScriptLog: String;
  ScriptError: String;

function SetEnvironmentVariable(lpName, lpValue: String): BOOL;
external 'SetEnvironmentVariableW@kernel32.dll stdcall';

// Same function with a null value, which deletes the variable.
function DeleteEnvironmentVariable(lpName: String; lpValue: INT_PTR): BOOL;
external 'SetEnvironmentVariableW@kernel32.dll stdcall';

procedure PutEnv(const Name, Value: String);
begin
  if Value = '' then
    DeleteEnvironmentVariable(Name, 0)
  else
    SetEnvironmentVariable(Name, Value);
end;

// The same root install.ps1 uses, including its FOLIO_PREFIX override.
function InstallRoot: String;
begin
  Result := GetEnv('FOLIO_PREFIX');
  if Trim(Result) = '' then
    Result := ExpandConstant('{localappdata}\Programs\Folio');
end;

function GetAppExe(Param: String): String;
begin
  Result := AddBackslash(InstallRoot) + 'current\bin\' + AppProcessName;
end;

// install.ps1 removes current\ first, so a removal that stopped halfway leaves
// only versions\ behind.
function HasFolioFiles: Boolean;
begin
  Result := DirExists(AddBackslash(InstallRoot) + 'current') or
    DirExists(AddBackslash(InstallRoot) + 'versions');
end;

// uv creates the environment before it downloads anything, so look for the
// library itself and not only for the .venv folder.
function HasImageEngine: Boolean;
begin
  Result := DirExists(AddBackslash(InstallRoot) + 'current\engine\.venv\Lib\site-packages\pymupdf');
end;

function HasWebView2In(const RootKey: Integer): Boolean;
var
  Version: String;
begin
  Result := RegQueryStringValue(RootKey, 'SOFTWARE\' + WebView2Key, 'pv', Version) and
    (Version <> '') and (Version <> '0.0.0.0');
end;

function HasWebView2: Boolean;
begin
  Result := HasWebView2In(HKLM32) or HasWebView2In(HKLM64) or HasWebView2In(HKCU);
end;

function CanOpenFolio: Boolean;
begin
  Result := FileExists(GetAppExe('')) and HasWebView2;
end;

function IsFolioRunning: Boolean;
var
  ResultCode, I: Integer;
  Output: TExecOutput;
  Lines: TArrayOfString;
begin
  Result := False;
  try
    if ExecAndCaptureOutput(ExpandConstant('{sys}\tasklist.exe'),
      '/NH /FO CSV /FI "IMAGENAME eq ' + AppProcessName + '"', '', SW_SHOWNORMAL,
      ewWaitUntilTerminated, ResultCode, Output) then begin
      Lines := Output.StdOut;
      for I := 0 to GetArrayLength(Lines) - 1 do
        if Pos(AppProcessName, Lowercase(Lines[I])) > 0 then
          Result := True;
    end;
  except
    Log('Could not list processes: ' + GetExceptionMessage);
  end;
end;

procedure AppendToScriptLog(const Line: String);
var
  Lines: TArrayOfString;
begin
  SetArrayLength(Lines, 1);
  Lines[0] := Line;
  SaveStringsToUTF8File(ScriptLog, Lines, True);
end;

procedure OnScriptOutput(const S: String; const Error, FirstLine: Boolean);
begin
  Log('install.ps1: ' + S);
  AppendToScriptLog(S);
  if Pos(ScriptErrorPrefix, S) = 1 then
    ScriptError := Copy(S, Length(ScriptErrorPrefix) + 1, Length(S));
end;

// Runs install.ps1 hidden and waits for it while the window keeps repainting.
// Returns True when it exits with 0. On failure ScriptError holds the reason.
// All output goes to ScriptLog, in the user's TEMP folder.
function RunInstallScript(const Script, Arguments, Archive, Sums, LogName: String): Boolean;
var
  Params: String;
  OldModulePath, OldArchive, OldSums, OldVersion: String;
  ResultCode: Integer;
begin
  Result := False;
  ScriptError := '';
  ScriptLog := AddBackslash(GetTempDir) + LogName;
  DeleteFile(ScriptLog);

  if not FileExists(Script) then begin
    ScriptError := FmtMessage(CustomMessage('ScriptMissing'), [Script]);
    AppendToScriptLog(ScriptError);
    Exit;
  end;

  // The outer PowerShell only switches the output to UTF-8, which Setup reads,
  // so names with accents are right in the log. The script path travels in a
  // variable: no quoting is needed, whatever the user name is. "-File" makes
  // the exit code the script's own, not that of the last tool it called.
  // {sys} is the 64-bit System32 here because of ArchitecturesInstallIn64BitMode.
  Params := '-NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "' +
    'try { [Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false } catch { } ' +
    '$global:LASTEXITCODE = 1; ' +
    '& (Join-Path $PSHOME ''powershell.exe'') -NoProfile -NonInteractive -ExecutionPolicy Bypass ' +
    '-File $env:FOLIO_SETUP_SCRIPT ' + Arguments + '; exit $LASTEXITCODE"';

  OldModulePath := GetEnv('PSModulePath');
  OldArchive := GetEnv('FOLIO_ARCHIVE');
  OldSums := GetEnv('FOLIO_SHA256SUMS');
  OldVersion := GetEnv('FOLIO_VERSION');
  try
    // A child process inherits this one's variables, so set them just for the
    // call. FOLIO_PREFIX and FOLIO_SKIP_DEPS are inherited untouched.
    PutEnv('FOLIO_SETUP_SCRIPT', Script);
    PutEnv('FOLIO_ARCHIVE', Archive);
    PutEnv('FOLIO_SHA256SUMS', Sums);
    PutEnv('FOLIO_VERSION', '');
    // When Setup is started from PowerShell 7 this points to its modules, and
    // Windows PowerShell cannot load them. Unset, it uses its own default.
    PutEnv('PSModulePath', '');
    try
      Result := ExecAndLogOutput(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'),
        Params, '', SW_SHOWNORMAL, ewWaitUntilTerminated, ResultCode, @OnScriptOutput);
      if not Result then
        ScriptError := FmtMessage(CustomMessage('ScriptNotStarted'), [SysErrorMessage(ResultCode)])
      else if ResultCode <> 0 then begin
        Result := False;
        if ScriptError = '' then
          ScriptError := FmtMessage(CustomMessage('ScriptExitCode'), [IntToStr(ResultCode)]);
      end;
    except
      Result := False;
      ScriptError := FmtMessage(CustomMessage('ScriptNotStarted'), [GetExceptionMessage]);
    end;
  finally
    PutEnv('FOLIO_SETUP_SCRIPT', '');
    PutEnv('FOLIO_ARCHIVE', OldArchive);
    PutEnv('FOLIO_SHA256SUMS', OldSums);
    PutEnv('FOLIO_VERSION', OldVersion);
    PutEnv('PSModulePath', OldModulePath);
  end;

  if not Result then
    AppendToScriptLog(ScriptError);
end;

procedure InitializeWizard;
begin
  ProgressPage := CreateOutputMarqueeProgressPage(CustomMessage('InstallingTitle'),
    CustomMessage('InstallingDescription'));
end;

function UpdateReadyMemo(Space, NewLine, MemoUserInfoInfo, MemoDirInfo, MemoTypeInfo,
  MemoComponentsInfo, MemoGroupInfo, MemoTasksInfo: String): String;
begin
  Result := CustomMessage('ReadyLocation') + NewLine + Space + InstallRoot + NewLine + NewLine +
    CustomMessage('ReadyDownloads') + NewLine + Space + CustomMessage('ReadyDownloadsList');
end;

function NextButtonClick(CurPageID: Integer): Boolean;
begin
  Result := True;
  if (CurPageID = wpReady) and not WizardSilent then
    if IsFolioRunning then
      Result := MsgBox(CustomMessage('AppRunningInstall'), mbConfirmation, MB_OKCANCEL) = IDOK;
end;

// The whole installation happens here because this is the last point where
// Setup can stop cleanly: a non-empty result ends it with exit code 7 before
// anything is registered. Errors in ssPostInstall come too late for that.
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Installed: Boolean;
begin
  Result := '';
  Installed := False;
  ProgressPage.SetText(CustomMessage('InstallingStatus'), '');
  ProgressPage.Show;
  try
    try
      ExtractTemporaryFile('install.ps1');
      ExtractTemporaryFile('{#ExtractFileName(Archive)}');
      ExtractTemporaryFile('{#ExtractFileName(Sums)}');
      ProgressPage.Animate;
      Installed := RunInstallScript(ExpandConstant('{tmp}\install.ps1'), 'install -Yes -Force',
        ExpandConstant('{tmp}\{#ExtractFileName(Archive)}'),
        ExpandConstant('{tmp}\{#ExtractFileName(Sums)}'), SetupLogName);
      if Installed and not FileExists(AddBackslash(InstallRoot) + 'current\bin\folio.exe') then begin
        Installed := False;
        ScriptError := FmtMessage(CustomMessage('FilesMissing'), [InstallRoot]);
        AppendToScriptLog(ScriptError);
      end;
    except
      // The script did not get to run; a log there is from an earlier attempt.
      Installed := False;
      ScriptError := GetExceptionMessage;
      ScriptLog := AddBackslash(GetTempDir) + SetupLogName;
      DeleteFile(ScriptLog);
      AppendToScriptLog(ScriptError);
    end;
  finally
    ProgressPage.Hide;
  end;
  if not Installed then
    Result := FmtMessage(CustomMessage('InstallFailed'), [ScriptError, ScriptLog]);
end;

procedure WarnAboutMissing(const MessageName: String);
begin
  Log('Warning: ' + MessageName);
  if not WizardSilent then
    MsgBox(FmtMessage(CustomMessage(MessageName), [ScriptLog]), mbInformation, MB_OK);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then begin
    if not HasImageEngine then
      WarnAboutMissing('EngineMissing');
    if not HasWebView2 then
      WarnAboutMissing('WebViewMissing');
  end;
end;

// An exception in these two steps ends the uninstaller with a non-zero exit
// code before it removes anything, so the entry stays and it can be retried.
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Script: String;
begin
  if (CurUninstallStep = usAppMutexCheck) and not UninstallSilent then begin
    if IsFolioRunning then
      if MsgBox(CustomMessage('AppRunningUninstall'), mbConfirmation, MB_OKCANCEL) <> IDOK then
        Abort;
  end;

  if CurUninstallStep = usUninstall then begin
    Script := ExpandConstant('{app}\install.ps1');
    // Without the script there is nothing left to do if Folio is gone too.
    if not FileExists(Script) and not HasFolioFiles then
      Exit;
    if not RunInstallScript(Script, 'uninstall -Yes', '', '', 'Folio-Uninstall.log') then begin
      // Trying again cannot help here: only Setup can put the script back.
      if not FileExists(Script) then begin
        AppendToScriptLog(CustomMessage('RepairThenUninstall'));
        ScriptError := ScriptError + #13#10#13#10 + CustomMessage('RepairThenUninstall');
      end;
      SuppressibleMsgBox(FmtMessage(CustomMessage('UninstallFailed'), [ScriptError, ScriptLog]),
        mbCriticalError, MB_OK, IDOK);
      Abort;
    end;
  end;
end;
