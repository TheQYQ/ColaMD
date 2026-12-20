; ColaMD for Windows - Inno Setup 6 script.
;
; Build from the repository root (after `cargo build --release -p colamd-app --bin colamd_egui`):
;   ISCC.exe /DAppVersion=x.y.z packaging\windows\ColaMD.iss
; The release workflow (.github/workflows/release.yml) runs exactly this,
; taking the version from the release tag.

#define RepoRoot "..\.."

#ifndef AppVersion
  #error AppVersion is not defined - pass it with /DAppVersion=x.y.z
#endif

[Setup]
AppId={{D4718F15-A2EE-4ACF-9E38-5929D1E8D168}
AppName=ColaMD
AppVersion={#AppVersion}
AppVerName=ColaMD {#AppVersion}
AppPublisher=TheQYQ
AppPublisherURL=https://github.com/TheQYQ/ColaMD
AppSupportURL=https://github.com/TheQYQ/ColaMD/issues
AppUpdatesURL=https://github.com/TheQYQ/ColaMD/releases
DefaultDirName={autopf}\ColaMD
DefaultGroupName=ColaMD
DisableProgramGroupPage=yes
LicenseFile={#RepoRoot}\LICENSE
OutputDir={#RepoRoot}\dist
OutputBaseFilename=ColaMD-{#AppVersion}-setup
SetupIconFile={#RepoRoot}\assets\icons\icon.ico
UninstallDisplayIcon={app}\ColaMD.exe
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
VersionInfoVersion={#AppVersion}
VersionInfoProductName=ColaMD

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#RepoRoot}\target\release\colamd_egui.exe"; DestDir: "{app}"; DestName: "ColaMD.exe"; Flags: ignoreversion
Source: "{#RepoRoot}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\ColaMD"; Filename: "{app}\ColaMD.exe"
Name: "{autodesktop}\ColaMD"; Filename: "{app}\ColaMD.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\ColaMD.exe"; Description: "{cm:LaunchProgram,ColaMD}"; Flags: nowait postinstall skipifsilent
