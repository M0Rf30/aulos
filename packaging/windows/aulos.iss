; Inno Setup script for the Windows installer (release.yml runs `iscc` on it).
;   iscc /DAppVersion=0.1.0 /DSourceDir=<repo root> /DOutputDir=dist /DOutputName=aulos-0.1.0-setup packaging\windows\aulos.iss
; Per-user install by default (no administrator prompt); the wizard offers an all-users install.

#ifndef AppVersion
  #error AppVersion is not defined: pass /DAppVersion=x.y.z
#endif
#ifndef SourceDir
  #define SourceDir "..\.."
#endif
#ifndef OutputDir
  #define OutputDir "dist"
#endif
#ifndef OutputName
  #define OutputName "aulos-" + AppVersion + "-setup"
#endif

[Setup]
; Never change: Windows tells upgrades from other programs by it.
AppId={{6F3C3B1E-5C0A-4D5B-9C0E-4F7E8A1D2B60}
AppName=Aulos
AppVersion={#AppVersion}
AppPublisher=Gianluca Boiano
AppPublisherURL=https://github.com/M0Rf30/aulos
AppSupportURL=https://github.com/M0Rf30/aulos/issues
DefaultDirName={autopf}\Aulos
DefaultGroupName=Aulos
DisableProgramGroupPage=yes
LicenseFile={#SourceDir}\LICENSE
OutputDir={#OutputDir}
OutputBaseFilename={#OutputName}
SetupIconFile={#SourceDir}\crates\aulos\assets\aulos.ico
UninstallDisplayIcon={app}\aulos.exe
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
Compression=lzma2
SolidCompression=yes
WizardStyle=modern

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#SourceDir}\target\release\aulos.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Aulos"; Filename: "{app}\aulos.exe"
Name: "{autodesktop}\Aulos"; Filename: "{app}\aulos.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\aulos.exe"; Description: "{cm:LaunchProgram,Aulos}"; Flags: nowait postinstall skipifsilent
