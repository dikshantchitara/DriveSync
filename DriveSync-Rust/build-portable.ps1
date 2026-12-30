# Builds the pure-Rust DriveSync.exe from DriveSync-Rust and packages it to:
#   - D:\DriveSync\DriveSync-Rust\dist\DriveSync.exe
#   - D:\DriveSync\dist\DriveSync.exe
#   - D:\DriveSync\DriveSync.exe (if not locked by running process)
# Does NOT embed config.json or OAuth secrets.

$ErrorActionPreference = "Stop"
$RustDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$WorkspaceRoot = Split-Path -Parent $RustDir
$DistLocal = Join-Path $RustDir "dist"
$DistRoot = Join-Path $WorkspaceRoot "dist"

$CargoBin = Join-Path $env:USERPROFILE ".cargo\bin"
if (Test-Path $CargoBin) {
    $env:PATH = "$CargoBin;$env:PATH"
}
$WinLibs = Get-ChildItem "$env:LOCALAPPDATA\Microsoft\WinGet\Packages\BrechtSanders.WinLibs.POSIX.MSVCRT*" -Recurse -Filter "gcc.exe" -ErrorAction SilentlyContinue |
    Select-Object -First 1 -ExpandProperty DirectoryName
if ($WinLibs) {
    $env:PATH = "$WinLibs;$env:PATH"
}

if (!(Get-Command cargo.exe -ErrorAction SilentlyContinue)) {
    throw "cargo.exe not found. Install Rust (x86_64-pc-windows-gnu) first."
}

Push-Location $RustDir
try {
    Write-Host "Running Rust unit tests..."
    cargo test
    if ($LASTEXITCODE -ne 0) { throw "cargo test failed with exit $LASTEXITCODE" }

    Write-Host "Building DriveSync (release)..."
    cargo build --release
    if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed with exit $LASTEXITCODE" }
} finally {
    Pop-Location
}

$BuiltExe = Join-Path $RustDir "target\release\DriveSync.exe"
if (!(Test-Path $BuiltExe)) { throw "Expected release binary at $BuiltExe" }

foreach ($dir in @($DistLocal, $DistRoot)) {
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    Copy-Item -Path $BuiltExe -Destination (Join-Path $dir "DriveSync.exe") -Force
    # The same exe installs itself when it has this name.
    Copy-Item -Path $BuiltExe -Destination (Join-Path $dir "DriveSync-Setup.exe") -Force
}

$RootExe = Join-Path $WorkspaceRoot "DriveSync.exe"
try {
    Copy-Item -Path $BuiltExe -Destination $RootExe -Force
} catch {
    Write-Warning "Could not overwrite running $RootExe. Close DriveSync first or copy from $DistLocal\DriveSync.exe."
}

$readme = @"
DriveSync portable build (Pure Rust)
====================================

A native Windows app written in Rust. It needs neither .NET nor WebView2.

DriveSync-Setup.exe installs it, with shortcuts and an entry under Installed apps.
DriveSync.exe is the same program without installing: run it from anywhere.
Either one is the only file needed. rclone is inside.

Signature: ~DC27 (Dikshant Chitara)
GitHub:    https://github.com/dikshantchitara
Repo:      https://github.com/dikshantchitara/DriveSync

Free to use. Copyright (c) 2026 DC27. It may not be copied, changed or sold.
"@
Set-Content -Path (Join-Path $DistLocal "README.txt") -Value $readme -Encoding UTF8
Set-Content -Path (Join-Path $DistRoot "README.txt") -Value $readme -Encoding UTF8

$sizeMb = (Get-Item $BuiltExe).Length / 1MB
Write-Host ("Built DriveSync.exe ({0:N2} MB) -> {1}, {2}, {3}" -f $sizeMb, $DistLocal, $DistRoot, $RootExe)
