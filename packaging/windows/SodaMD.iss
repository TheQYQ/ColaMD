; SodaMD for Windows - Inno Setup 6 script.
;
; Build from the repository root (after `cargo build --release -p sodamd-app --bin sodamd`):
;   ISCC.exe /DAppVersion=x.y.z packaging\windows\SodaMD.iss
; The release workflow (.github/workflows/release.yml) runs exactly this,
; taking the version from the release tag.
; Chinese translations are vendored unmodified from jrsoftware/issrc
; (Files/Languages, commit d65fe00f2fbe05acad95cf810c3b28b5402853a4).

#define RepoRoot "..\.."

#ifndef AppVersion
  #error AppVersion is not defined - pass it with /DAppVersion=x.y.z
#endif

[Setup]
AppId={{D4718F15-A2EE-4ACF-9E38-5929D1E8D168}
AppName=SodaMD
AppVersion={#AppVersion}
AppVerName=SodaMD {#AppVersion}
AppPublisher=TheQYQ
AppPublisherURL=https://github.com/TheQYQ/SodaMD
AppSupportURL=https://github.com/TheQYQ/SodaMD/issues
AppUpdatesURL=https://github.com/TheQYQ/SodaMD/releases
DefaultDirName={autopf}\SodaMD
; Always let the user confirm or change the destination, including upgrades.
DisableDirPage=no
DefaultGroupName=SodaMD
DisableProgramGroupPage=yes
LicenseFile={#RepoRoot}\LICENSE
OutputDir={#RepoRoot}\dist
OutputBaseFilename=SodaMD-{#AppVersion}-setup
SetupIconFile={#RepoRoot}\assets\icons\icon.ico
UninstallDisplayIcon={app}\SodaMD.exe
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
VersionInfoVersion={#AppVersion}
VersionInfoProductName=SodaMD
; Follow the current Windows display language, not a previous install's choice.
LanguageDetectionMethod=uilanguage
ShowLanguageDialog=auto
UsePreviousLanguage=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "chinesesimplified"; MessagesFile: "ChineseSimplified.isl"
Name: "chinesetraditional"; MessagesFile: "ChineseTraditional.isl"

[CustomMessages]
english.OpenMarkdown=Open Markdown files with SodaMD (.md, .markdown)
english.FileAssociations=File associations:
chinesesimplified.OpenMarkdown=使用 SodaMD 打开 Markdown 文件（.md、.markdown）
chinesesimplified.FileAssociations=文件关联：
chinesetraditional.OpenMarkdown=使用 SodaMD 開啟 Markdown 檔案（.md、.markdown）
chinesetraditional.FileAssociations=檔案關聯：

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "markdownassociation"; Description: "{cm:OpenMarkdown}"; GroupDescription: "{cm:FileAssociations}"; Flags: unchecked

[Files]
Source: "{#RepoRoot}\target\release\sodamd.exe"; DestDir: "{app}"; DestName: "SodaMD.exe"; Flags: ignoreversion
Source: "{#RepoRoot}\assets\icons\document.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#RepoRoot}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[InstallDelete]
; Clean up legacy ColaMD executable and shortcuts left behind by pre-0.4.0 installs.
Type: files; Name: "{app}\ColaMD.exe"
Type: files; Name: "{commondesktop}\ColaMD.lnk"
Type: files; Name: "{userdesktop}\ColaMD.lnk"
Type: files; Name: "{autodesktop}\ColaMD.lnk"
Type: files; Name: "{group}\ColaMD.lnk"
Type: files; Name: "{commonprograms}\ColaMD\ColaMD.lnk"
Type: files; Name: "{commonprograms}\SodaMD\ColaMD.lnk"
Type: files; Name: "{commonprograms}\ColaMD.lnk"
Type: files; Name: "{userprograms}\ColaMD\ColaMD.lnk"
Type: files; Name: "{userprograms}\SodaMD\ColaMD.lnk"
Type: files; Name: "{userprograms}\ColaMD.lnk"
Type: dirifempty; Name: "{commonprograms}\ColaMD"
Type: dirifempty; Name: "{userprograms}\ColaMD"

[Registry]
; Clean up legacy ColaMD file-association registry entries on upgrade.
Root: HKCU; Subkey: "Software\Classes\ColaMD.Markdown"; Flags: deletekey dontcreatekey
Root: HKCU; Subkey: "Software\Classes\.md\OpenWithProgids"; ValueType: none; ValueName: "ColaMD.Markdown"; Flags: deletevalue dontcreatekey
Root: HKCU; Subkey: "Software\Classes\.markdown\OpenWithProgids"; ValueType: none; ValueName: "ColaMD.Markdown"; Flags: deletevalue dontcreatekey
Root: HKCU; Subkey: "Software\Classes\SodaMD.Markdown"; ValueType: string; ValueName: ""; ValueData: "Markdown document"; Flags: uninsdeletekey; Tasks: markdownassociation
Root: HKCU; Subkey: "Software\Classes\SodaMD.Markdown\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\document.ico,0"; Tasks: markdownassociation
Root: HKCU; Subkey: "Software\Classes\SodaMD.Markdown\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\SodaMD.exe"" ""%1"""; Tasks: markdownassociation
Root: HKCU; Subkey: "Software\Classes\.md\OpenWithProgids"; ValueType: string; ValueName: "SodaMD.Markdown"; ValueData: ""; Flags: uninsdeletevalue; Tasks: markdownassociation
Root: HKCU; Subkey: "Software\Classes\.markdown\OpenWithProgids"; ValueType: string; ValueName: "SodaMD.Markdown"; ValueData: ""; Flags: uninsdeletevalue; Tasks: markdownassociation
; The icon of a .md file comes from its default handler, so the association
; task also makes SodaMD that handler. Windows keeps a per-user "UserChoice"
; that wins over this key; the user can still switch in Settings > Apps.
Root: HKCU; Subkey: "Software\Classes\.md"; ValueType: string; ValueName: ""; ValueData: "SodaMD.Markdown"; Flags: uninsdeletevalue; Tasks: markdownassociation
Root: HKCU; Subkey: "Software\Classes\.markdown"; ValueType: string; ValueName: ""; ValueData: "SodaMD.Markdown"; Flags: uninsdeletevalue; Tasks: markdownassociation

[Icons]
Name: "{group}\SodaMD"; Filename: "{app}\SodaMD.exe"
Name: "{autodesktop}\SodaMD"; Filename: "{app}\SodaMD.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\SodaMD.exe"; Description: "{cm:LaunchProgram,SodaMD}"; Flags: nowait postinstall skipifsilent
