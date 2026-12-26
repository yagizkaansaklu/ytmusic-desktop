$ErrorActionPreference = "Stop"

$ProjectRoot = Split-Path -Parent $PSScriptRoot
Push-Location $ProjectRoot
try {
    $CargoToml = Get-Content "Cargo.toml" -Raw
    if ($CargoToml -notmatch '(?m)^version\s*=\s*"([^"]+)"') {
        throw "Could not read version from Cargo.toml"
    }
    $Version = $Matches[1]

    Write-Host "[1/3] Generating multi-resolution assets\icon.ico..." -ForegroundColor Cyan
    cargo run --example gen_ico -- assets\icon.ico
    if ($LASTEXITCODE -ne 0) { throw "Failed to generate icon.ico" }

    Write-Host "[2/3] Building release binary (v$Version)..." -ForegroundColor Cyan
    cargo build --release
    if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed" }

    if (-not (Test-Path "target\release\ytmusic-desktop.exe")) {
        throw "Missing target\release\ytmusic-desktop.exe"
    }
    if (-not (Test-Path "target\release\WebView2Loader.dll")) {
        throw "Missing target\release\WebView2Loader.dll"
    }

    $IsccCandidates = @(
        (Get-Command iscc -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source -ErrorAction SilentlyContinue),
        "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe",
        "C:\Program Files (x86)\Inno Setup 6\ISCC.exe",
        "C:\Program Files\Inno Setup 6\ISCC.exe"
    ) | Where-Object { $_ -and (Test-Path $_) }

    $Iscc = $IsccCandidates | Select-Object -First 1
    if (-not $Iscc) {
        throw "Inno Setup 6 (ISCC.exe) not found. Please install Inno Setup 6."
    }

    Write-Host "[3/3] Compiling Inno Setup installer via $Iscc..." -ForegroundColor Cyan
    & $Iscc "/DMyAppVersion=$Version" "installer\setup.iss"
    if ($LASTEXITCODE -ne 0) { throw "ISCC.exe failed with exit code $LASTEXITCODE" }

    $SetupExe = Join-Path $ProjectRoot "dist\YouTube-Music-Setup-$Version.exe"
    if (-not (Test-Path $SetupExe)) {
        throw "Expected installer output not found at $SetupExe"
    }
    $Item = Get-Item $SetupExe
    Write-Host "Setup ready: $($Item.FullName) ($($Item.Length) bytes)" -ForegroundColor Green
}
finally {
    Pop-Location
}
