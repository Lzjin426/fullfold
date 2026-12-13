#ifndef AppVersion
  #define AppVersion "0.0.5"
#endif
#ifndef AppTag
  #define AppTag "v0.0.5"
#endif
#ifndef AppSource
  #define AppSource "..\..\dist\win-stage"
#endif
; AppId / AppName / OutputDir 可被 ISCC /D 覆盖：端到端自测用独立 AppId 与名称，
; 避免覆盖真实安装的卸载注册与快捷方式。
#ifndef AppId
  #define AppId "{{16F176D4-D85F-42EF-990C-BC9937219A84}"
#endif
#ifndef AppName
  #define AppName "Fullfold"
#endif
#ifndef AppOutputDir
  #define AppOutputDir "..\..\dist\windows"
#endif

[Setup]
AppId={#AppId}
AppName={#AppName}
AppVersion={#AppVersion}
AppPublisher=Fullfold
AppPublisherURL=https://github.com/Lzjin426/fullfold
AppSupportURL=https://github.com/Lzjin426/fullfold/issues
DefaultDirName={localappdata}\Programs\Fullfold
DisableDirPage=no
DisableProgramGroupPage=yes
DisableWelcomePage=yes
DisableReadyPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
ShowLanguageDialog=no
LanguageDetectionMethod=uilanguage
OutputDir={#AppOutputDir}
OutputBaseFilename=Fullfold-{#AppTag}-windows-x64-setup
SetupIconFile=..\..\assets\icons\fullfold.ico
UninstallDisplayIcon={app}\Fullfold.exe
UninstallDisplayName={#AppName}
WizardStyle=modern
WizardSmallImageFile=wizard-logo.bmp
WizardSmallImageBackColor=$FFFFFF
WizardImageStretch=no
WizardSizePercent=105,105
Compression=lzma2
SolidCompression=yes
CloseApplications=yes
CloseApplicationsFilter=Fullfold.exe,fullfold-cli.exe
RestartApplications=no
ChangesEnvironment=yes
SetupLogging=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "chinesesimplified"; MessagesFile: "compiler:Default.isl,ChineseSimplified.isl"

[Messages]
english.SelectDirLabel3=Choose an install folder. Your local library and settings are stored separately and will not be touched on upgrade or uninstall.
english.SelectTasksLabel2=Choose optional shortcuts and command-line integration.
english.FinishedLabel=Fullfold is ready. Your web clips and visual library stay on your own computer.
english.ConfirmUninstall=Remove %1? Your local library (web clips and visual library) stays on this computer and will not be deleted.
chinesesimplified.SelectDirLabel3=选择安装位置。你的本地储存库与设置保存在其他位置，更新或卸载都不会动它们。
chinesesimplified.SelectTasksLabel2=选择可选的快捷方式与命令行集成。
chinesesimplified.FinishedLabel=Fullfold 已就绪。你的剪藏与图库素材始终保存在你自己的电脑上。
chinesesimplified.ConfirmUninstall=要卸载 %1 吗？你的本地储存库（内含剪藏与图库素材）会原样保留在电脑上，绝不会被删除。
chinesesimplified.UninstallAppLabel=卸载 Fullfold
chinesesimplified.UninstallStatusLabel=正在从电脑中移除 Fullfold（本地储存库会保留）…

[CustomMessages]
english.CreateDesktopIcon=Create a desktop shortcut
chinesesimplified.CreateDesktopIcon=创建桌面快捷方式
english.AddCliToPath=Add fullfold-cli to user PATH (for terminal and AI agents)
chinesesimplified.AddCliToPath=将 fullfold-cli 加入用户 PATH（便于终端与 AI 工具调用）
english.LaunchFullfold=Launch Fullfold
chinesesimplified.LaunchFullfold=立即启动 Fullfold

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"
Name: "addtopath"; Description: "{cm:AddCliToPath}"; Flags: unchecked

[Files]
Source: "{#AppSource}\Fullfold.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#AppSource}\fullfold-cli.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#AppSource}\vcruntime140.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#AppSource}\vcruntime140_1.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#AppSource}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#AppSource}\THIRD_PARTY.md"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist

[Icons]
Name: "{userprograms}\{#AppName}"; Filename: "{app}\Fullfold.exe"; WorkingDir: "{app}"; Check: ShouldCreateStartMenuIcon
Name: "{userdesktop}\{#AppName}"; Filename: "{app}\Fullfold.exe"; WorkingDir: "{app}"; Tasks: desktopicon

[Run]
Filename: "{app}\Fullfold.exe"; Description: "{cm:LaunchFullfold}"; Flags: nowait postinstall skipifsilent
; 应用内自动更新：/FULLFOLD_RESTART=1 时静默安装完成后立即拉起新版（唯一实例）。
Filename: "{app}\Fullfold.exe"; WorkingDir: "{app}"; Flags: nowait; Check: UpdateRestartRequested

[Code]
const
  EnvKey = 'Environment';

function UpdateRestartRequested: Boolean;
begin
  Result := ExpandConstant('{param:FULLFOLD_RESTART|0}') = '1';
end;

// 自动更新的成功凭据：安装完成（ssPostInstall）后写 ok，供更新助手 / 新版首启校验。
procedure WriteUpdateResult;
var
  ResultPath: String;
begin
  ResultPath := ExpandConstant('{param:FULLFOLD_UPDATE_RESULT|__none__}');
  if ResultPath <> '__none__' then
    SaveStringToFile(ResultPath, 'ok', False);
end;

function ShouldCreateStartMenuIcon: Boolean;
begin
  Result := (ExpandConstant('{param:NOICONS|0}') <> '1') and (not WizardNoIcons);
end;

function NormalizeDir(Dir: String): String;
begin
  Result := Trim(Dir);
  if (Length(Result) >= 2) and (Result[1] = '"') and (Result[Length(Result)] = '"') then
    Result := Trim(Copy(Result, 2, Length(Result) - 2));
  while (Length(Result) > 3) and (Result[Length(Result)] = '\') do
    Delete(Result, Length(Result), 1);
end;

function SplitAndFilterPath(const RawPaths, TargetDir: String; var Found: Boolean): String;
var
  Remaining, Segment, NormTarget, NormSeg: String;
  SepPos: Integer;
begin
  Found := False;
  Result := '';
  NormTarget := Uppercase(NormalizeDir(TargetDir));
  Remaining := RawPaths;
  while Remaining <> '' do
  begin
    SepPos := Pos(';', Remaining);
    if SepPos > 0 then
    begin
      Segment := Copy(Remaining, 1, SepPos - 1);
      Delete(Remaining, 1, SepPos);
    end
    else
    begin
      Segment := Remaining;
      Remaining := '';
    end;

    NormSeg := Uppercase(NormalizeDir(Segment));
    if NormSeg = '' then
      Continue;
    if NormSeg = NormTarget then
    begin
      Found := True;
      Continue;
    end;

    if Result <> '' then
      Result := Result + ';';
    Result := Result + Segment;
  end;
end;

procedure AddToPath(Dir: String);
var
  Paths, Filtered, CleanDir: String;
  Found: Boolean;
begin
  CleanDir := NormalizeDir(Dir);
  if CleanDir = '' then Exit;
  if not RegQueryStringValue(HKCU, EnvKey, 'Path', Paths) then
    Paths := '';
  Filtered := SplitAndFilterPath(Paths, CleanDir, Found);
  if Found then Exit;
  if Filtered <> '' then
    Filtered := Filtered + ';' + CleanDir
  else
    Filtered := CleanDir;
  RegWriteExpandStringValue(HKCU, EnvKey, 'Path', Filtered);
end;

procedure RemoveFromPath(Dir: String);
var
  Paths, Filtered, CleanDir: String;
  Found: Boolean;
begin
  CleanDir := NormalizeDir(Dir);
  if CleanDir = '' then Exit;
  if not RegQueryStringValue(HKCU, EnvKey, 'Path', Paths) then
    Exit;
  Filtered := SplitAndFilterPath(Paths, CleanDir, Found);
  if not Found then Exit;
  RegWriteExpandStringValue(HKCU, EnvKey, 'Path', Filtered);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
  begin
    if WizardIsTaskSelected('addtopath') then
      AddToPath(ExpandConstant('{app}'))
    else
      RemoveFromPath(ExpandConstant('{app}'));
    WriteUpdateResult;
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
    RemoveFromPath(ExpandConstant('{app}'));
end;

procedure InitializeWizard;
begin
  WizardForm.Caption := '{#AppName}';
end;
