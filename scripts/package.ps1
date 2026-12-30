# Build the single executable used by setup and the GitHub updater.
$ErrorActionPreference = 'Stop'
Push-Location (Split-Path -Parent $PSScriptRoot)
try {
    cargo rustc --locked --release -p rashy-app --bin rashy -j 2 -- -C target-feature=+crt-static
    if ($LASTEXITCODE -ne 0) { throw 'Release build failed' }
    $app = Join-Path $PWD 'target\release\rashy.exe'
    $setup = Join-Path $PWD 'target\release\Rashy-Setup.exe'
    Copy-Item -LiteralPath $app -Destination $setup -Force
    & $setup --version
    if ($LASTEXITCODE -ne 0) { throw 'Installer version check failed' }
    Get-FileHash -LiteralPath $setup -Algorithm SHA256
} finally {
    Pop-Location
}
