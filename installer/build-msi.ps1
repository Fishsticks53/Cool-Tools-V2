# Builds the per-user MSI from target\release\cooltools.exe and prints its
# path. Used by both the CI and release workflows.
#
# WiX Toolset 5.0.2 (MS-RL) is pinned: versions 6 and later add the Open
# Source Maintenance Fee terms for revenue-generating products.
param(
    [string]$OutName = ''
)
$ErrorActionPreference = 'Stop'

if (-not (Get-Command wix -ErrorAction SilentlyContinue)) {
    dotnet tool install --global wix --version 5.0.2 | Out-Host
    if ($LASTEXITCODE -ne 0) { throw 'Installing WiX failed' }
}

$meta = cargo metadata --no-deps --format-version 1 | ConvertFrom-Json
$version = ($meta.packages | Where-Object { $_.name -eq 'cooltools' }).version
if (-not $version) { throw 'Could not read the cooltools version' }
if (-not $OutName) { $OutName = "CoolTools-$version-x64.msi" }

New-Item -ItemType Directory -Force target\installer | Out-Null
$msi = Join-Path 'target\installer' $OutName
wix build -arch x64 -d "Version=$version" -d 'ExePath=target\release\cooltools.exe' `
    -d 'IconPath=crates\app\assets\cooltools.ico' installer\cooltools.wxs -o $msi | Out-Host
if ($LASTEXITCODE -ne 0) { throw "wix build failed ($LASTEXITCODE)" }
$msi
