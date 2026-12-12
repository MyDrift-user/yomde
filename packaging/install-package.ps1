# Installs YOMDE.msix for the user who runs it. Started by YOMDE.iss as that user.
# A package of the version already installed is removed first: Add-AppxPackage would
# otherwise report success and keep the old files.
param(
    [Parameter(Mandatory)] [string]$Package,
    [Parameter(Mandatory)] [string]$Log
)

$ErrorActionPreference = 'Stop'

try {
    $installed = Get-AppxPackage -Name MyDrift.YOMDE
    if ($installed) {
        Remove-AppxPackage -Package $installed.PackageFullName
    }
    Add-AppxPackage -Path $Package -ForceApplicationShutdown
    if (-not (Get-AppxPackage -Name MyDrift.YOMDE)) {
        throw 'Windows reports YOMDE as not installed after installing it.'
    }
}
catch {
    $_ | Out-File $Log
    exit 1
}
