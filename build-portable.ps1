# Root wrapper that invokes the pure-Rust build script in DriveSync-Rust
& (Join-Path (Split-Path -Parent $MyInvocation.MyCommand.Path) "DriveSync-Rust\build-portable.ps1")
