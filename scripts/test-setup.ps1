# Run in a dedicated PowerShell process. Only stop the installer and child from this test.
param([Parameter(Mandatory)][string]$Setup)
$ErrorActionPreference = 'Stop'
$source = (Resolve-Path -LiteralPath $Setup).Path
$root = Join-Path ([IO.Path]::GetTempPath()) ("rashy-setup-" + [Guid]::NewGuid())
$oldPath = $env:PATH
$oldHome = $env:USERPROFILE
$oldLocal = $env:LOCALAPPDATA
$oldRoaming = $env:APPDATA
try {
    $env:LOCALAPPDATA = Join-Path $root 'Local'
    $env:APPDATA = Join-Path $root 'Roaming'
    [void][IO.Directory]::CreateDirectory($env:LOCALAPPDATA)
    [void][IO.Directory]::CreateDirectory($env:APPDATA)
    # Do not start subscription CLIs or their background tool servers in this fixture.
    $env:PATH = "$env:SystemRoot\System32;$env:SystemRoot"
    $env:USERPROFILE = $root
    $target = Join-Path $env:LOCALAPPDATA 'Programs\Rashy\rashy.exe'
    $shortcut = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\Rashy.lnk'
    $expected = (Get-FileHash -LiteralPath $source).Hash

    foreach ($scenario in 'Install', 'Replace') {
        # A private console exercises the Explorer launch path missed by --version.
        $installer = Start-Process -FilePath $source -WindowStyle Hidden -PassThru
        try {
            if (!$installer.WaitForExit(20000)) { throw "Setup blocked in $($installer.MainWindowTitle)" }
            if ($installer.ExitCode -ne 0) { throw "Setup exited with $($installer.ExitCode)" }
            Start-Sleep -Milliseconds 1250
            $child = Get-CimInstance Win32_Process -Filter "ParentProcessId = $($installer.Id)" |
                Where-Object { $_.ExecutablePath -eq $target }
            if (!$child) { throw 'Setup did not launch the installed application' }
            if ((Get-FileHash -LiteralPath $target).Hash -ne $expected) { throw 'Installed bytes differ' }
            if (!(Test-Path -LiteralPath $shortcut) -or
                (New-Object -ComObject WScript.Shell).CreateShortcut($shortcut).TargetPath -ne $target) {
                throw 'Incorrect Start menu shortcut'
            }
            Write-Output "$scenario passed. Verified installed bytes, shortcut and running application."
        } finally {
            if (!$installer.HasExited) { $installer.Kill() }
            Get-CimInstance Win32_Process -Filter "ParentProcessId = $($installer.Id)" |
                Where-Object { $_.ExecutablePath -eq $target } |
                ForEach-Object {
                    $app = Get-Process -Id $_.ProcessId -ErrorAction SilentlyContinue
                    if ($app -and $app.Path -eq $target) { $app.Kill(); $app.WaitForExit() }
                }
        }
    }
} finally {
    $env:PATH = $oldPath
    $env:USERPROFILE = $oldHome
    $env:LOCALAPPDATA = $oldLocal
    $env:APPDATA = $oldRoaming
    if (Test-Path -LiteralPath $root) {
        $resolved = (Resolve-Path -LiteralPath $root).Path
        if ($resolved -eq $root -and (Split-Path $resolved -Leaf) -match '^rashy-setup-[a-f0-9-]{36}$') {
            Remove-Item -LiteralPath $resolved -Recurse -Force
        }
    }
}
