; NearMount Windows installer (Inno Setup 6)
; Build through tools/build-windows-release.ps1 so binaries are staged first.
#ifndef NearMountVersion
  #define NearMountVersion "0.1.2"
#endif
#ifndef SourceDir
  #define SourceDir "..\dist\staging-win"
#endif

#define NearMountName "NearMount"
#define NearMountExeName "NearMount.exe"
#define NearMountPublisher "NearMount"
#define NearMountURL "https://github.com/NearMount/nearmount-windows"

[Setup]
AppId={{B7E4D3F2-6C50-4D9E-AF82-4A3B9C7D5E21}
AppName={#NearMountName}
AppVersion={#NearMountVersion}
AppVerName={#NearMountName} {#NearMountVersion}
AppPublisher={#NearMountPublisher}
AppPublisherURL={#NearMountURL}
AppSupportURL={#NearMountURL}/issues
AppUpdatesURL={#NearMountURL}/releases/latest
DefaultDirName={autopf}\{#NearMountName}
DefaultGroupName={#NearMountName}
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist\windows
OutputBaseFilename=NearMount-Setup-{#NearMountVersion}
SetupIconFile=..\rust\ui-winrs\assets\nearmount.ico
UninstallDisplayIcon={app}\{#NearMountExeName}
UninstallDisplayName={#NearMountName}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
PrivilegesRequired=admin
CloseApplications=yes
RestartApplications=no
MinVersion=10.0.17763

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "turkish"; MessagesFile: "compiler:Languages\Turkish.isl"

[CustomMessages]
english.NmLicenseTitle=NearMount License
english.NmLicenseDesc=Read and accept the NearMount license terms to continue.
english.NmAccept=I have read and accept the NearMount license terms.
english.DokanTitle=Dokan 2 Component and Licenses
english.DokanDesc=Separate component required for drive bridging; LGPL-3.0 and MIT licenses are presented for approval.
english.DokanAccept=I have read and accept the Dokan 2 license terms.
english.DokanIntro=Dokan 2 is used to mount the connected device's storage as a drive on Windows. The official, unmodified Dokan_x64.msi package (version 2.3.1.1000) is installed silently in this separate step; if Dokan 2 is already installed, this step is skipped.
english.DokanAlready=Dokan 2 is already installed; installation step skipped.
english.DokanInstalling=Installing Dokan 2 component...
english.DokanStartFailed=The Dokan 2 component could not be started; setup cannot continue.
english.DokanFailed=The Dokan 2 component could not be installed (error code %d); setup cancelled.
english.DokanRebootRequired=A previous Dokan 2 removal is still pending. Restart Windows, then run setup again.
english.DokanRestart=Dokan 2 installed; a restart is required.
english.DokanInstalled=Dokan 2 installed.
english.UninstallRestartPrompt=Dokan 2 was removed. Restart the computer now to finish uninstalling?
turkish.NmLicenseTitle=NearMount Lisansı
turkish.NmLicenseDesc=Kuruluma devam etmek için NearMount lisans koşullarını okuyun ve kabul edin.
turkish.NmAccept=NearMount lisans koşullarını okudum ve kabul ediyorum.
turkish.DokanTitle=Dokan 2 Bileşeni ve Lisansları
turkish.DokanDesc=Sürücü köprüsü için gereken ayrı bileşen; LGPL-3.0 ve MIT lisansları onaya sunulur.
turkish.DokanAccept=Dokan 2 lisans koşullarını okudum ve kabul ediyorum.
turkish.DokanIntro=Dokan 2, bağlı cihazın depolamasını Windows üzerinde sürücü olarak bağlamak için kullanılır. Resmi ve değiştirilmemiş Dokan_x64.msi paketi (sürüm 2.3.1.1000) ayrı adımda sessizce kurulur; Dokan 2 zaten kuruluysa bu adım atlanır.
turkish.DokanAlready=Dokan 2 zaten kurulu; kurulum adımı atlanır.
turkish.DokanInstalling=Dokan 2 bileşeni kuruluyor...
turkish.DokanStartFailed=Dokan 2 bileşeni başlatılamadı; kurulum tamamlanamadı.
turkish.DokanFailed=Dokan 2 bileşeni kurulamadı (hata kodu %d); kurulum iptal edildi.
turkish.DokanRebootRequired=Önceki Dokan 2 kaldırması henüz tamamlanmadı. Windows'u yeniden başlatıp kurulumu tekrar çalıştırın.
turkish.DokanRestart=Dokan 2 kuruldu; yeniden başlatma gerekiyor.
turkish.DokanInstalled=Dokan 2 kuruldu.
turkish.UninstallRestartPrompt=Dokan 2 kaldırıldı. Kaldırma işlemini tamamlamak için bilgisayar şimdi yeniden başlatılsın mı?

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#SourceDir}\{#NearMountExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "nearmount-license.txt"; Flags: dontcopy
Source: "nearmount-license.txt"; DestDir: "{app}\licenses"; DestName: "NearMount-MIT.txt"; Flags: ignoreversion
Source: "third_party\dokan\Dokan_x64.msi"; Flags: dontcopy
Source: "third_party\dokan\license.lgpl.txt"; Flags: dontcopy
Source: "third_party\dokan\license.mit.txt"; Flags: dontcopy
Source: "third_party\dokan\license.lgpl.txt"; DestDir: "{app}\licenses"; DestName: "Dokan-LGPL-3.0.txt"; Flags: ignoreversion
Source: "third_party\dokan\license.mit.txt"; DestDir: "{app}\licenses"; DestName: "Dokan-MIT.txt"; Flags: ignoreversion
Source: "third_party\dokan\BILESENLER.txt"; DestDir: "{app}\licenses"; DestName: "Bilesenler.txt"; Flags: ignoreversion

[InstallDelete]
Type: files; Name: "{app}\dc-discovery-service.exe"
Type: files; Name: "{app}\NearMountDiscovery.exe"

[Icons]
Name: "{autoprograms}\{#NearMountName}"; Filename: "{app}\{#NearMountExeName}"
Name: "{autodesktop}\{#NearMountName}"; Filename: "{app}\{#NearMountExeName}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#NearMountExeName}"; Description: "{cm:LaunchProgram,{#StringChange(NearMountName, '&', '&&')}}"; Flags: nowait postinstall runasoriginaluser

[UninstallRun]
Filename: "{sys}\msiexec.exe"; Parameters: "/x {{9A7325EA-D3C9-0203-0001-250928162350}} /qn /norestart"; Flags: runhidden waituntilterminated; RunOnceId: "RemoveDokan"

[Code]
var
  NearMountLicensePage: TWizardPage;
  NearMountLicenseMemo: TMemo;
  NearMountAccept: TCheckBox;
  DokanLicensePage: TWizardPage;
  DokanLicenseMemo: TMemo;
  DokanAccept: TCheckBox;
  DokanStatus: TNewStaticText;
  DokanRestartNeeded: Boolean;
  DokanRemovalRequested: Boolean;
  ActivePageId: Integer;

function DokanInstalled(): Boolean;
begin
  Result := FileExists(ExpandConstant('{sys}\drivers\dokan2.sys')) and
    FileExists(ExpandConstant('{sys}\dokan2.dll'));
end;

function DokanServiceExists(): Boolean;
begin
  Result := RegKeyExists(HKLM, 'SYSTEM\CurrentControlSet\Services\Dokan2');
end;

function ReadTextFile(const FileName: String): String;
var
  Lines: TStringList;
  I: Integer;
begin
  Result := '';
  if not FileExists(FileName) then
    Exit;
  Lines := TStringList.Create;
  try
    Lines.LoadFromFile(FileName);
    for I := 0 to Lines.Count - 1 do
      Result := Result + Lines[I] + #13#10;
  finally
    Lines.Free;
  end;
end;

procedure UpdateNextButton;
begin
  { Silent updates (in-app updater / unattended installs) cannot display custom
    license pages, so the wizard must be allowed to advance automatically. }
  if WizardSilent then
  begin
    WizardForm.NextButton.Enabled := True;
    Exit;
  end;
  if ActivePageId = NearMountLicensePage.ID then
    WizardForm.NextButton.Enabled := NearMountAccept.Checked
  else if ActivePageId = DokanLicensePage.ID then
    WizardForm.NextButton.Enabled := DokanAccept.Checked
  else
    WizardForm.NextButton.Enabled := True;
end;

function ShouldSkipPage(PageID: Integer): Boolean;
begin
  Result := WizardSilent and
    ((PageID = NearMountLicensePage.ID) or (PageID = DokanLicensePage.ID));
end;

procedure LicenseAcceptClick(Sender: TObject);
begin
  UpdateNextButton;
end;

procedure InitializeWizard;
var
  W: Integer;
begin
  DokanRestartNeeded := False;
  ActivePageId := -1;
  ExtractTemporaryFile('nearmount-license.txt');
  ExtractTemporaryFile('license.lgpl.txt');
  ExtractTemporaryFile('license.mit.txt');

  { NearMount ayrı lisans sayfası }
  NearMountLicensePage := CreateCustomPage(
    wpWelcome,
    CustomMessage('NmLicenseTitle'),
    CustomMessage('NmLicenseDesc'));
  W := NearMountLicensePage.SurfaceWidth;

  NearMountAccept := TCheckBox.Create(NearMountLicensePage.Surface);
  NearMountAccept.Parent := NearMountLicensePage.Surface;
  NearMountAccept.SetBounds(0, NearMountLicensePage.SurfaceHeight - 36, W, 32);
  NearMountAccept.Anchors := [akLeft, akBottom, akRight];
  NearMountAccept.Caption := CustomMessage('NmAccept');
  NearMountAccept.OnClick := @LicenseAcceptClick;

  NearMountLicenseMemo := TMemo.Create(NearMountLicensePage.Surface);
  NearMountLicenseMemo.Parent := NearMountLicensePage.Surface;
  NearMountLicenseMemo.SetBounds(0, 0, W, NearMountAccept.Top - 8);
  NearMountLicenseMemo.ReadOnly := True;
  NearMountLicenseMemo.ScrollBars := ssVertical;
  NearMountLicenseMemo.Anchors := [akLeft, akTop, akRight, akBottom];
  NearMountLicenseMemo.Text := ReadTextFile(ExpandConstant('{tmp}\nearmount-license.txt'));

  { Dokan 2 ayrı lisans ve kurulum sayfası }
  DokanLicensePage := CreateCustomPage(
    wpSelectTasks,
    CustomMessage('DokanTitle'),
    CustomMessage('DokanDesc'));
  W := DokanLicensePage.SurfaceWidth;

  DokanAccept := TCheckBox.Create(DokanLicensePage.Surface);
  DokanAccept.Parent := DokanLicensePage.Surface;
  DokanAccept.SetBounds(0, DokanLicensePage.SurfaceHeight - 36, W, 32);
  DokanAccept.Anchors := [akLeft, akBottom, akRight];
  DokanAccept.Caption := CustomMessage('DokanAccept');
  DokanAccept.OnClick := @LicenseAcceptClick;

  DokanStatus := TNewStaticText.Create(DokanLicensePage.Surface);
  DokanStatus.Parent := DokanLicensePage.Surface;
  DokanStatus.SetBounds(0, DokanAccept.Top - 28, W, 24);
  DokanStatus.AutoSize := False;
  DokanStatus.Anchors := [akLeft, akBottom, akRight];
  DokanStatus.Caption := '';

  DokanLicenseMemo := TMemo.Create(DokanLicensePage.Surface);
  DokanLicenseMemo.Parent := DokanLicensePage.Surface;
  DokanLicenseMemo.SetBounds(0, 0, W, DokanStatus.Top - 8);
  DokanLicenseMemo.ReadOnly := True;
  DokanLicenseMemo.ScrollBars := ssVertical;
  DokanLicenseMemo.Anchors := [akLeft, akTop, akRight, akBottom];
  DokanLicenseMemo.Text :=
    CustomMessage('DokanIntro') + #13#10 + #13#10 +
    '--- LGPL-3.0 ---' + #13#10 +
    ReadTextFile(ExpandConstant('{tmp}\license.lgpl.txt')) + #13#10 +
    '--- MIT ---' + #13#10 +
    ReadTextFile(ExpandConstant('{tmp}\license.mit.txt'));
end;

procedure CurPageChanged(CurPageID: Integer);
var
  SettingsPath: String;
  Content: String;
  LangCode: String;
begin
  ActivePageId := CurPageID;
  UpdateNextButton;
  if CurPageID = wpFinished then
  begin
    { Preselect the interface language chosen in setup on first install only. }
    SettingsPath := ExpandConstant('{userappdata}\NearMount\settings.json');
    if not FileExists(SettingsPath) then
    begin
      LangCode := 'en';
      if ActiveLanguage = 'turkish' then LangCode := 'tr';
      Content := '{' + #13#10 +
        '  "background": false,' + #13#10 +
        '  "notifications": true,' + #13#10 +
        '  "autoConnect": true,' + #13#10 +
        '  "driveLetter": "Z",' + #13#10 +
        '  "language": "' + LangCode + '"' + #13#10 +
        '}' + #13#10;
      ForceDirectories(ExtractFilePath(SettingsPath));
      SaveStringToFile(SettingsPath, Content, False);
    end;
  end;
end;

function NextButtonClick(CurPageID: Integer): Boolean;
begin
  Result := True;
  if WizardSilent then
    Exit;

  if CurPageID = NearMountLicensePage.ID then
  begin
    Result := NearMountAccept.Checked;
    Exit;
  end;

  if CurPageID = DokanLicensePage.ID then
  begin
    Result := DokanAccept.Checked;
    if Result and DokanInstalled() then
      DokanStatus.Caption := CustomMessage('DokanAlready');
    Exit;
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  ResultCode: Integer;
begin
  Result := '';
  DokanRestartNeeded := False;

  { Remove the legacy separate discovery service from older versions. }
  Exec(ExpandConstant('{sys}\sc.exe'), 'stop NearMountDiscovery', '', SW_HIDE,
    ewWaitUntilTerminated, ResultCode);
  Sleep(800);
  Exec(ExpandConstant('{sys}\sc.exe'), 'delete NearMountDiscovery', '', SW_HIDE,
    ewWaitUntilTerminated, ResultCode);
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM NearMountDiscovery.exe', '', SW_HIDE,
    ewWaitUntilTerminated, ResultCode);
  Sleep(500);

  if DokanInstalled() then
    Exit;

  { The driver service remains registered until a reboot finishes a
    previous uninstall; MSI would fail with 1603 in that state. }
  if DokanServiceExists() then
  begin
    Result := CustomMessage('DokanRebootRequired');
    Exit;
  end;

  if not WizardSilent then
    WizardForm.StatusLabel.Caption := CustomMessage('DokanInstalling');
  ExtractTemporaryFile('Dokan_x64.msi');
  if not Exec(
    ExpandConstant('{sys}\msiexec.exe'),
    '/i "' + ExpandConstant('{tmp}\Dokan_x64.msi') + '" /qn /norestart',
    '',
    SW_HIDE,
    ewWaitUntilTerminated,
    ResultCode) then
  begin
    Result := CustomMessage('DokanStartFailed');
    Exit;
  end;

  if (ResultCode <> 0) and (ResultCode <> 3010) then
  begin
    if (ResultCode = 1603) and DokanServiceExists() then
      Result := CustomMessage('DokanRebootRequired')
    else
      Result := Format(CustomMessage('DokanFailed'), [ResultCode]);
    Exit;
  end;

  if ResultCode = 3010 then
  begin
    DokanRestartNeeded := True;
    if not WizardSilent then
      WizardForm.StatusLabel.Caption := CustomMessage('DokanRestart');
  end
  else if not WizardSilent then
    WizardForm.StatusLabel.Caption := CustomMessage('DokanInstalled');

  NeedsRestart := DokanRestartNeeded;
end;

function InitializeUninstall(): Boolean;
begin
  DokanRemovalRequested :=
    RegKeyExists(HKLM, 'SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{9A7325EA-D3C9-0203-0001-250928162350}') or
    RegKeyExists(HKLM, 'SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\{9A7325EA-D3C9-0203-0001-250928162350}') or
    RegKeyExists(HKLM, 'SYSTEM\CurrentControlSet\Services\Dokan2');
  Result := True;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  ResultCode: Integer;
begin
  if (CurUninstallStep = usPostUninstall) and
    (DokanRemovalRequested or DokanServiceExists()) and
    (not UninstallSilent) then
  begin
    if MsgBox(CustomMessage('UninstallRestartPrompt'), mbConfirmation, MB_YESNO) = IDYES then
      Exec(ExpandConstant('{sys}\shutdown.exe'), '/r /t 5', '', SW_HIDE, ewNoWait, ResultCode);
  end;
end;

