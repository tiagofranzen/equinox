# Build release binaries, update %LOCALAPPDATA%\equinox\ if present, and restart Equinox/tray.
$ErrorActionPreference = "Stop"

$repo = Split-Path -Parent $PSScriptRoot
Push-Location $repo
try {
    $releaseDir = Join-Path $repo "target\release"
    $releaseExe = Join-Path $releaseDir "equinox.exe"
    $installDir = Join-Path $env:LOCALAPPDATA "equinox"
    $eqx = Join-Path $releaseDir "eqx.exe"

    $wasAgent = $false
    if (Test-Path $eqx) {
        $status = & $eqx agent status 2>$null
        if ($status -match "running") {
            $wasAgent = $true
        }
    }

    $running = @(Get-Process -Name equinox -ErrorAction SilentlyContinue)
    $hadWindow = $running | Where-Object { $_.MainWindowHandle -ne 0 }

    if ($wasAgent -and (Test-Path $eqx)) {
        Write-Host "Stopping tray agent..."
        & $eqx agent stop | Out-Null
        Start-Sleep -Milliseconds 400
    }

    $stillLocked = @(Get-Process -Name equinox -ErrorAction SilentlyContinue | Where-Object {
        $_.Path -eq $releaseExe -or ($_.Path -and (Test-Path $installDir) -and $_.Path.StartsWith($installDir, [System.StringComparison]::OrdinalIgnoreCase))
    })
    if ($stillLocked.Count -gt 0) {
        Write-Host "Closing running equinox.exe so the binary can be replaced..."
        $stillLocked | Stop-Process -Force
        Start-Sleep -Milliseconds 300
    }

    Write-Host "Building release binaries..."
    cargo build --release
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    if (Test-Path $installDir) {
        Write-Host "Updating $installDir..."
        Copy-Item -Force $releaseExe (Join-Path $installDir "equinox.exe")
        Copy-Item -Force $eqx (Join-Path $installDir "eqx.exe")
    }

    if ($wasAgent) {
        Write-Host "Restarting tray agent..."
        $agentExe = if (Test-Path $installDir) { Join-Path $installDir "equinox.exe" } else { $releaseExe }
        Start-Process -FilePath $agentExe -ArgumentList "--tray"
    }
    if ($hadWindow) {
        Write-Host "Reopening equinox window..."
        Start-Process -FilePath $releaseExe
    }

    Write-Host "Done. Release binary: $releaseExe"
} finally {
    Pop-Location
}
