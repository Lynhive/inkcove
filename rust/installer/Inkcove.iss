; 正式 Windows 安装包。构建变量由 package-native.ps1 注入，避免把开发机路径
; 或用户名写入发布产物。
#define AppVersion GetEnv("MOCHI_PACKAGE_VERSION")
#define AppSource GetEnv("MOCHI_PACKAGE_STAGE")
#define AppOutput GetEnv("MOCHI_PACKAGE_OUTPUT")

[Setup]
AppId={{B7972D74-8E6F-4C22-82A4-B92B7439C1A5}
AppName=Inkcove
AppVersion={#AppVersion}
AppVerName=Inkcove {#AppVersion}
AppPublisher=Lynhive
AppPublisherURL=https://inkcove.org/
AppSupportURL=https://github.com/Lynhive/inkcove/issues
AppUpdatesURL=https://download.inkcove.org/inkcove.exe
DefaultDirName={localappdata}\Programs\Inkcove
DefaultGroupName={cm:AppDisplayName}
DisableProgramGroupPage=yes
DisableWelcomePage=no
DisableDirPage=no
UsePreviousAppDir=yes
OutputDir={#AppOutput}
OutputBaseFilename=Inkcove-{#AppVersion}-x64-Setup
SetupIconFile={#AppSource}\Inkcove.ico
UninstallDisplayIcon={app}\Inkcove.exe
VersionInfoVersion={#AppVersion}
VersionInfoCompany=Lynhive
VersionInfoProductName=Inkcove
VersionInfoDescription=Inkcove — Local-first Personal Knowledge Workspace
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
WizardStyle=modern
ShowLanguageDialog=auto
Compression=lzma2/ultra64
SolidCompression=yes
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "chinesesimplified"; MessagesFile: "lang\ChineseSimplified.isl"

[CustomMessages]
english.AppDisplayName=Inkcove
english.DesktopIconTask=Create a desktop shortcut
english.ContextMenuTask=Add "Open with Inkcove" to Windows Explorer file context menu
english.AdditionalIconsGroup=Additional shortcuts:
english.LaunchApp=Launch Inkcove
chinesesimplified.AppDisplayName=墨池
chinesesimplified.DesktopIconTask=在桌面创建快捷方式
chinesesimplified.ContextMenuTask=添加到 Windows 资源管理器右键菜单（通过墨池打开）
chinesesimplified.AdditionalIconsGroup=附加图标:
chinesesimplified.LaunchApp=启动墨池

[Tasks]
Name: "desktopicon"; Description: "{cm:DesktopIconTask}"; GroupDescription: "{cm:AdditionalIconsGroup}"; Flags: checkedonce
Name: "contextmenu"; Description: "{cm:ContextMenuTask}"; GroupDescription: "{cm:AdditionalIconsGroup}"; Flags: checkedonce

[Files]
Source: "{#AppSource}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#AppSource}\Inkcove.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#AppSource}\inkcove-mcp.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#AppSource}\inkcove-clipper-host.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#AppSource}\Inkcove.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#AppSource}\licenses\*"; DestDir: "{app}\licenses"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "{#AppSource}\resources\browser-extension\*"; DestDir: "{app}\resources\browser-extension"; Flags: ignoreversion recursesubdirs createallsubdirs skipifsourcedoesntexist
Source: "{#AppSource}\official-packs\*"; DestDir: "{app}\official-packs"; Flags: ignoreversion recursesubdirs createallsubdirs

[InstallDelete]
Type: files; Name: "{app}\official-packs\inkcove-pack-mochi-ai.zip"
Type: files; Name: "{app}\official-packs\inkcove-pack-mochi-ai.zip.sha256"
Type: files; Name: "{app}\official-packs\inkcove-pack-agenda.zip"
Type: files; Name: "{app}\official-packs\inkcove-pack-agenda.zip.sha256"
Type: files; Name: "{app}\official-packs\inkcove-pack-peers.zip"
Type: files; Name: "{app}\official-packs\inkcove-pack-peers.zip.sha256"
Type: files; Name: "{app}\Mochi.exe"
Type: files; Name: "{app}\mochi-app.exe"
Type: files; Name: "{app}\Mochi.ico"
Type: files; Name: "{app}\inkcove-workflow.exe"
Type: files; Name: "{app}\inkcove-community.exe"
Type: files; Name: "{app}\inkcove-plugin.exe"
Type: files; Name: "{app}\inkcove_surface_pack.dll"
Type: filesandordirs; Name: "{app}\runtime\python"
Type: files; Name: "{autoprograms}\墨池 (Inkcove).lnk"
Type: files; Name: "{autodesktop}\墨池 (Inkcove).lnk"

[Icons]
Name: "{autoprograms}\{cm:AppDisplayName}"; Filename: "{app}\Inkcove.exe"; WorkingDir: "{app}"; IconFilename: "{app}\Inkcove.ico"
Name: "{autodesktop}\{cm:AppDisplayName}"; Filename: "{app}\Inkcove.exe"; WorkingDir: "{app}"; IconFilename: "{app}\Inkcove.ico"; Tasks: desktopicon

[Run]
Filename: "{app}\Inkcove.exe"; Parameters: "--register-web-clipper"; Flags: runhidden waituntilterminated
Filename: "{app}\Inkcove.exe"; Parameters: "--register-shell-menu"; Tasks: contextmenu; Flags: runhidden waituntilterminated
Filename: "{app}\Inkcove.exe"; Description: "{cm:LaunchApp}"; Flags: nowait postinstall skipifsilent
Filename: "{app}\Inkcove.exe"; Flags: nowait skipifnotsilent; Check: RestartAfterUpdate

[UninstallDelete]
Type: files; Name: "{localappdata}\Inkcove\NativeMessaging\com.inkcove.web_clipper.json"
Type: files; Name: "{localappdata}\Mochi\NativeMessaging\com.mochi.web_clipper.json"
Type: filesandordirs; Name: "{localappdata}\Inkcove\extensions"
Type: filesandordirs; Name: "{localappdata}\Inkcove\pack-cache"

[Code]
function RestartAfterUpdate: Boolean;
begin
  Result := (ExpandConstant('{param:INKCOVERESTART|0}') = '1') or
    (ExpandConstant('{param:MOCHIRESTART|0}') = '1');
end;
// 此处的每用户启动项由应用管理。卸载时清除旧命令，
// 但保留 StartupApproved 中的设置，
// 让用户在 Windows 中关闭自启动的选择在重新安装后仍然生效。
procedure CurUninstallStepChanged(UninstallStep: TUninstallStep);
begin
  if UninstallStep = usUninstall then
  begin
    RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, 'Software\Google\Chrome\NativeMessagingHosts\com.inkcove.web_clipper');
    RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, 'Software\Microsoft\Edge\NativeMessagingHosts\com.inkcove.web_clipper');
    RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, 'Software\Classes\inkcove');
    RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, 'Software\Classes\inkcove-clipper');
    RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, 'Software\Classes\*\shell\Inkcove');
    RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, 'Software\Classes\Inkcove.Document');
    RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, 'Software\Classes\Applications\Inkcove.exe');
    RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, 'Software\Inkcove\Capabilities');
    RegDeleteValue(HKEY_CURRENT_USER, 'Software\RegisteredApplications', 'Inkcove');
    RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, 'Software\Google\Chrome\NativeMessagingHosts\com.mochi.web_clipper');
    RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, 'Software\Microsoft\Edge\NativeMessagingHosts\com.mochi.web_clipper');
    RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, 'Software\Classes\mochi');
    RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, 'Software\Classes\mochi-clipper');
    RegDeleteValue(
      HKEY_CURRENT_USER,
      'Software\Microsoft\Windows\CurrentVersion\Run',
      'Mochi');
    RegDeleteValue(
      HKEY_CURRENT_USER,
      'Software\Microsoft\Windows\CurrentVersion\Run',
      'Inkcove');
  end;
end;
