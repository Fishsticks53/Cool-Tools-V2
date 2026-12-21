# Installs the MSI silently for the current user, checks the program, the
# Start menu shortcut and the removal of the start-at-sign-in entry, then
# uninstalls it. Used by the CI and release workflows on the runner.
param(
    [Parameter(Mandatory = $true)][string]$Msi
)
$ErrorActionPreference = 'Stop'

function Invoke-Msi($msiArgs, $log) {
    $p = Start-Process msiexec.exe -ArgumentList $msiArgs -Wait -PassThru
    if ($p.ExitCode -ne 0) {
        Get-Content $log -Tail 60
        throw "msiexec exited with $($p.ExitCode)"
    }
}

Invoke-Msi "/i `"$Msi`" /qn /l*v install.log" install.log
$exe = Join-Path $env:LOCALAPPDATA 'Programs\Cool Tools\cooltools.exe'
$lnk = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\Cool Tools.lnk'
if (-not (Test-Path $exe)) { throw "cooltools.exe was not installed at $exe" }
if (-not (Test-Path $lnk)) { throw "Start menu shortcut missing at $lnk" }

$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
New-ItemProperty -Path $run -Name 'Cool Tools' -Value "`"$exe`" --background" -PropertyType String -Force | Out-Null

Invoke-Msi "/x `"$Msi`" /qn /l*v uninstall.log" uninstall.log
if (Test-Path $exe) { throw 'cooltools.exe is still there after uninstall' }
if (Test-Path $lnk) { throw 'Start menu shortcut is still there after uninstall' }
if ((Get-ItemProperty -Path $run).PSObject.Properties.Name -contains 'Cool Tools') {
    throw 'The start-at-sign-in entry was not removed'
}
Write-Host 'MSI installed, checked and uninstalled cleanly.'
