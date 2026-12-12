<#
.SYNOPSIS
    Builds YOMDE and packs it as build\YOMDE.msix, signed when a certificate is given.

.EXAMPLE
    ./tools/package.ps1 -Version 0.0.1 -CertificatePath build\release.pfx -CertificatePassword $env:PFX_PASSWORD
#>
param(
    [Parameter(Mandatory)] [string]$Version,
    [string]$CertificatePath,
    [string]$CertificatePassword
)

$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot)

# ExifTool is pinned by version and checksum. SourceForge keeps every version; exiftool.org only the latest.
$exiftoolVersion = '13.68'
$exiftoolSha256 = '5a8826d52ecbf52147ad97326b00b35e00168b83fa068931f11be3984295b7bf'

$build = Join-Path $PWD 'build'
$layout = Join-Path $build 'layout'
New-Item -ItemType Directory -Force $build | Out-Null
if (Test-Path $layout) { Remove-Item -Recurse -Force $layout }
New-Item -ItemType Directory -Force $layout | Out-Null

$zip = Join-Path $build "exiftool-$exiftoolVersion.zip"
if (-not (Test-Path $zip)) {
    Invoke-WebRequest -UseBasicParsing -Uri "https://sourceforge.net/projects/exiftool/files/exiftool-${exiftoolVersion}_64.zip/download" -OutFile $zip -UserAgent 'curl/8'
}
if ((Get-FileHash $zip -Algorithm SHA256).Hash -ne $exiftoolSha256) { Remove-Item $zip; throw 'The ExifTool download does not match its checksum.' }
Expand-Archive $zip -DestinationPath (Join-Path $build 'exiftool-unpacked') -Force
$unpacked = Join-Path $build "exiftool-unpacked\exiftool-${exiftoolVersion}_64"
New-Item -ItemType Directory -Force "$layout\exiftool" | Out-Null
Copy-Item "$unpacked\exiftool(-k).exe" "$layout\exiftool\exiftool.exe"
Copy-Item -Recurse "$unpacked\exiftool_files" "$layout\exiftool\exiftool_files"

cargo build --release --workspace --locked
if ($LASTEXITCODE -ne 0) { throw 'cargo build failed.' }
Copy-Item target\release\yomde.exe, target\release\yomde_shell.dll $layout
Copy-Item -Recurse packaging\Assets "$layout\Assets"
Copy-Item LICENSE "$layout\LICENSE.txt"
Copy-Item THIRD-PARTY-NOTICES.md $layout
(Get-Content packaging\AppxManifest.xml -Raw).Replace('Version="0.0.0.0"', "Version=""$Version.0""") | Set-Content "$layout\AppxManifest.xml" -Encoding utf8

$kit = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.*\x64\makeappx.exe" |
    Sort-Object { [version]$_.Directory.Parent.Name } -Descending | Select-Object -First 1 -ExpandProperty Directory
if (-not $kit) { throw 'No Windows SDK with makeappx found.' }
$msix = Join-Path $build 'YOMDE.msix'
& "$($kit.FullName)\makeappx.exe" pack /o /d $layout /p $msix
if ($LASTEXITCODE -ne 0) { throw 'makeappx failed.' }

if ($CertificatePath) {
    $signed = $false
    foreach ($server in 'http://timestamp.digicert.com', 'http://timestamp.sectigo.com') {
        & "$($kit.FullName)\signtool.exe" sign /fd SHA256 /f $CertificatePath /p $CertificatePassword /tr $server /td SHA256 $msix
        if ($LASTEXITCODE -eq 0) { $signed = $true; break }
    }
    if (-not $signed) { throw 'The package could not be signed.' }
    $cert = New-Object System.Security.Cryptography.X509Certificates.X509Certificate2 (Resolve-Path $CertificatePath).Path, $CertificatePassword
    [IO.File]::WriteAllBytes((Join-Path $build 'YOMDE.cer'), $cert.Export('Cert'))
}
Get-Item $msix | Format-Table Name, Length
