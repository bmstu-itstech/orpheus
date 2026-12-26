; Inno Setup script for Orpheus. Compiled by `cargo xtask package` on Windows:
;   ISCC /DAppVersion=0.1.0 /DSourceDir=<dist\orpheus-..-windows-x64> /DOutputDir=<dist> /DIconFile=<assets\icons\orpheus.ico> orpheus.iss
; UNVERIFIED: written on macOS, never compiled.

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef ArchSuffix
  #define ArchSuffix "x64"
#endif
#ifndef ArchAllowed
  #define ArchAllowed "x64compatible"
#endif
#ifndef SourceDir
  #error SourceDir must point at the staged dist directory (bin\orpheus.exe, Qt DLLs)
#endif
#ifndef OutputDir
  #define OutputDir "."
#endif
#ifndef IconFile
  #define IconFile "..\..\assets\icons\orpheus.ico"
#endif

[Setup]
AppId={{6F3B2C1E-5D0A-4E57-9C61-0A1B2C3D4E5F}
AppName=Orpheus
AppVersion={#AppVersion}
AppPublisher=Orpheus contributors
DefaultDirName={autopf}\Orpheus
DefaultGroupName=Orpheus
UninstallDisplayIcon={app}\bin\orpheus.exe
SetupIconFile={#IconFile}
OutputDir={#OutputDir}
OutputBaseFilename=Orpheus-{#AppVersion}-windows-{#ArchSuffix}-setup
Compression=lzma2
SolidCompression=yes
ArchitecturesInstallIn64BitMode={#ArchAllowed}
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
LicenseFile={#SourceDir}\LICENSE
WizardStyle=modern
ChangesAssociations=yes

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop shortcut"; GroupDescription: "Additional shortcuts:"; Flags: unchecked
Name: "assoc"; Description: "Associate .sdshow projects with Orpheus"; GroupDescription: "File association:"

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\Orpheus"; Filename: "{app}\bin\orpheus.exe"
Name: "{group}\Uninstall Orpheus"; Filename: "{uninstallexe}"
Name: "{autodesktop}\Orpheus"; Filename: "{app}\bin\orpheus.exe"; Tasks: desktopicon

[Registry]
Root: HKA; Subkey: "Software\Classes\.sdshow"; ValueType: string; ValueName: ""; ValueData: "Orpheus.Show"; Flags: uninsdeletevalue; Tasks: assoc
Root: HKA; Subkey: "Software\Classes\Orpheus.Show"; ValueType: string; ValueName: ""; ValueData: "Orpheus show"; Flags: uninsdeletekey; Tasks: assoc
Root: HKA; Subkey: "Software\Classes\Orpheus.Show\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\bin\orpheus.exe,0"; Tasks: assoc
Root: HKA; Subkey: "Software\Classes\Orpheus.Show\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\bin\orpheus.exe"" ""%1"""; Tasks: assoc

[Run]
Filename: "{app}\bin\orpheus.exe"; Description: "Launch Orpheus"; Flags: nowait postinstall skipifsilent
