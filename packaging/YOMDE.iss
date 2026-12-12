; YOMDE setup, built by the Release workflow:
;   ISCC.exe /DAppVersion=0.0.1 /DPayload=<folder with YOMDE.msix and YOMDE.cer> /DThumbprint=<sha1> packaging\YOMDE.iss
;
; It trusts the certificate the package is signed with, installs the package for the
; user who ran it and registers an uninstaller that undoes both.

#ifndef AppVersion
  #error Pass /DAppVersion=x.y.z
#endif
#ifndef Payload
  #error Pass /DPayload=<folder>
#endif
#ifndef Thumbprint
  #error Pass /DThumbprint=<signing certificate SHA-1 thumbprint>
#endif

[Setup]
AppId={{9E0C4B7A-31D2-4F6B-8A5E-6C1D2B3F4A90}
AppName=YOMDE
AppVersion={#AppVersion}
AppVerName=YOMDE {#AppVersion}
AppPublisher=MyDrift
AppPublisherURL=https://github.com/MyDrift-user/yomde
AppSupportURL=https://github.com/MyDrift-user/yomde/issues
AppUpdatesURL=https://github.com/MyDrift-user/yomde/releases
DefaultDirName={autopf}\YOMDE
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableReadyPage=yes
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.19041
OutputDir=..\release
OutputBaseFilename=YOMDE-{#AppVersion}-Setup
SetupIconFile=..\assets\yomde.ico
UninstallDisplayIcon={app}\yomde.ico
UninstallDisplayName=YOMDE
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes

[Messages]
WelcomeLabel2=This installs [name/ver], which edits the metadata of any file from the Explorer right-click menu.%n%nWindows will be asked once to trust YOMDE's signing certificate.

[Files]
Source: "..\assets\yomde.ico"; DestDir: "{app}"
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"
Source: "..\THIRD-PARTY-NOTICES.md"; DestDir: "{app}"
Source: "{#Payload}\YOMDE.cer"; DestDir: "{tmp}"; Flags: deleteafterinstall
Source: "install-package.ps1"; DestDir: "{tmp}"; Flags: deleteafterinstall
Source: "{#Payload}\YOMDE.msix"; DestDir: "{tmp}"; Flags: deleteafterinstall; AfterInstall: InstallPackage

[UninstallRun]
Filename: "powershell.exe"; Parameters: "-NoProfile -NonInteractive -ExecutionPolicy Bypass -Command ""Get-AppxPackage -AllUsers -Name 'MyDrift.YOMDE' | Remove-AppxPackage -AllUsers"""; Flags: runhidden waituntilterminated; RunOnceId: "RemovePackage"
Filename: "certutil.exe"; Parameters: "-delstore TrustedPeople {#Thumbprint}"; Flags: runhidden waituntilterminated; RunOnceId: "RemoveCertificate"

[Code]
function Run(const FileName, Params: String; AsOriginalUser: Boolean; var Code: Integer): Boolean;
begin
  if AsOriginalUser then
    Result := ExecAsOriginalUser(FileName, Params, '', SW_HIDE, ewWaitUntilTerminated, Code)
  else
    Result := Exec(FileName, Params, '', SW_HIDE, ewWaitUntilTerminated, Code);
  Result := Result and (Code = 0);
end;

procedure InstallPackage();
var
  Code: Integer;
begin
  WizardForm.StatusLabel.Caption := 'Trusting the signing certificate...';
  if not Run('certutil.exe', '-f -addstore TrustedPeople "' + ExpandConstant('{tmp}\YOMDE.cer') + '"', False, Code) then
    RaiseException('Windows did not accept YOMDE''s signing certificate (code ' + IntToStr(Code) + ').');

  // As the user who started the setup, not an administrator account used to elevate it:
  // a package is registered per user.
  WizardForm.StatusLabel.Caption := 'Installing YOMDE...';
  if not Run('powershell.exe',
      '-NoProfile -NonInteractive -ExecutionPolicy Bypass -File "' + ExpandConstant('{tmp}\install-package.ps1') + '"' +
      ' -Package "' + ExpandConstant('{tmp}\YOMDE.msix') + '"' +
      ' -Log "' + ExpandConstant('{tmp}\install.log') + '"', True, Code) then
    RaiseException('YOMDE could not be installed (code ' + IntToStr(Code) + ').');
end;
