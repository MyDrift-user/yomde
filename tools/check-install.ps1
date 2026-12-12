<#
.SYNOPSIS
    Installs a YOMDE package, checks that Explorer's menu handler activates and the app starts,
    then removes it again. Needs an elevated prompt (it trusts the certificate machine-wide).
#>
param(
    [Parameter(Mandatory)] [string]$Package,
    [Parameter(Mandatory)] [string]$Certificate,
    [string]$Screenshot
)

$ErrorActionPreference = 'Stop'
$clsid = '23FA4052-873B-4809-8234-0802571EEDC6'

Import-Certificate -FilePath $Certificate -CertStoreLocation Cert:\LocalMachine\TrustedPeople | Out-Null
Add-AppxPackage -Path $Package
try {
    $installed = Get-AppxPackage -Name MyDrift.YOMDE
    if (-not $installed) { throw 'The package did not install.' }
    "Installed $($installed.PackageFullName)"

    # What Explorer does when the menu opens: activate the class out of process in the COM surrogate.
    $handler = [Activator]::CreateInstance([Type]::GetTypeFromCLSID($clsid))
    if (-not $handler) { throw 'The menu handler did not activate.' }
    [Runtime.InteropServices.Marshal]::ReleaseComObject($handler) | Out-Null
    'Menu handler activates.'

    # The app itself, from its install folder, on a real file: it must keep running until closed.
    $sample = Join-Path $env:RUNNER_TEMP 'sample.txt'
    if (-not $env:RUNNER_TEMP) { $sample = Join-Path $env:TEMP 'yomde-sample.txt' }
    Set-Content $sample 'YOMDE check'
    Set-Content -Path $sample -Stream Zone.Identifier -Value "[ZoneTransfer]`r`nZoneId=3"
    $app = Start-Process (Join-Path $installed.InstallLocation 'yomde.exe') -ArgumentList "`"$sample`"" -PassThru
    Start-Sleep -Seconds 8
    if ($app.HasExited) { throw "yomde.exe exited with $($app.ExitCode)." }
    if ($Screenshot) {
        Add-Type -AssemblyName System.Windows.Forms, System.Drawing
        $screen = [Windows.Forms.Screen]::PrimaryScreen.Bounds
        $bitmap = New-Object Drawing.Bitmap $screen.Width, $screen.Height
        [Drawing.Graphics]::FromImage($bitmap).CopyFromScreen($screen.Location, [Drawing.Point]::Empty, $screen.Size)
        $bitmap.Save($Screenshot)
    }
    Stop-Process -Id $app.Id
    'App starts.'

    $exiftool = Join-Path $installed.InstallLocation 'exiftool\exiftool.exe'
    $out = Join-Path ([IO.Path]::GetTempPath()) 'yomde-exiftool.txt'
    $p = Start-Process $exiftool -ArgumentList '-ver' -RedirectStandardOutput $out -NoNewWindow -Wait -PassThru
    $version = (Get-Content $out -Raw).Trim()
    if ($p.ExitCode -ne 0 -or -not $version) { throw 'The bundled ExifTool does not run.' }
    "Bundled ExifTool $version runs."
}
finally {
    Get-AppxPackage -Name MyDrift.YOMDE | Remove-AppxPackage
}
