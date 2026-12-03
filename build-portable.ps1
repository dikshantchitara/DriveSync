# Builds a single shareable DriveSync.exe with UI, WebView2 DLLs, and rclone embedded.
# Output: D:\DriveSync\dist\DriveSync.exe
# Does NOT embed config.json or OAuth secrets.

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $MyInvocation.MyCommand.Path
$Dist = Join-Path $Root "dist"
$Csc = "C:\Windows\Microsoft.NET\Framework64\v4.0.30319\csc.exe"
$WvRef = Join-Path $Root "webview2-sdk\pkg\lib\net462"
$OutExe = Join-Path $Dist "DriveSync.exe"

if (!(Test-Path $Csc)) { throw "csc.exe not found at $Csc" }
if (!(Test-Path (Join-Path $WvRef "Microsoft.Web.WebView2.Core.dll"))) {
    throw "WebView2 SDK DLLs missing under $WvRef"
}

$Rclone = Join-Path $Root "rclone.exe"
if (!(Test-Path $Rclone)) {
    $winget = Join-Path $env:LOCALAPPDATA "Microsoft\WinGet\Packages"
    if (Test-Path $winget) {
        $hit = Get-ChildItem -Path $winget -Recurse -Filter rclone.exe -ErrorAction SilentlyContinue |
            Sort-Object Length -Descending |
            Select-Object -First 1
        if ($hit) { $Rclone = $hit.FullName }
    }
}
if (!(Test-Path $Rclone)) {
    Write-Host "rclone.exe not found locally. Downloading current Windows amd64 build..."
    $zip = Join-Path $env:TEMP "drivesync-rclone-build.zip"
    $extract = Join-Path $env:TEMP "drivesync-rclone-build"
    Invoke-WebRequest -Uri "https://downloads.rclone.org/rclone-current-windows-amd64.zip" -OutFile $zip
    if (Test-Path $extract) { Remove-Item $extract -Recurse -Force }
    Expand-Archive -Path $zip -DestinationPath $extract -Force
    $hit = Get-ChildItem -Path $extract -Recurse -Filter rclone.exe | Select-Object -First 1
    if (!$hit) { throw "Downloaded rclone zip did not contain rclone.exe" }
    $Rclone = $hit.FullName
}

$Loader = Join-Path $Root "WebView2Loader.dll"
if (!(Test-Path $Loader)) {
    $alt = Get-ChildItem -Path (Join-Path $Root "webview2-sdk") -Recurse -Filter WebView2Loader.dll -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -match "x64|win-x64|runtimes" } |
        Select-Object -First 1
    if (!$alt) {
        $alt = Get-ChildItem -Path (Join-Path $Root "webview2-sdk") -Recurse -Filter WebView2Loader.dll -ErrorAction SilentlyContinue |
            Select-Object -First 1
    }
    if ($alt) { $Loader = $alt.FullName }
}
if (!(Test-Path $Loader)) { throw "WebView2Loader.dll not found" }

New-Item -ItemType Directory -Force -Path $Dist | Out-Null
if (Test-Path $OutExe) {
    try { Remove-Item $OutExe -Force }
    catch { throw "Cannot overwrite $OutExe. Close DriveSync if it is running from dist\." }
}

$UiFiles = @(
    "index.html",
    "app.js",
    "app.css",
    "base.css",
    "tokens.css"
)
foreach ($f in $UiFiles) {
    $p = Join-Path $Root "ui\$f"
    if (!(Test-Path $p)) { throw "Missing UI file: $p" }
}

$CoreDll = Join-Path $WvRef "Microsoft.Web.WebView2.Core.dll"
$FormsDll = Join-Path $WvRef "Microsoft.Web.WebView2.WinForms.dll"

$res = @(
    "/resource:`"$Root\ui\index.html`",DriveSyncApp.ui.index.html",
    "/resource:`"$Root\ui\app.js`",DriveSyncApp.ui.app.js",
    "/resource:`"$Root\ui\app.css`",DriveSyncApp.ui.app.css",
    "/resource:`"$Root\ui\base.css`",DriveSyncApp.ui.base.css",
    "/resource:`"$Root\ui\tokens.css`",DriveSyncApp.ui.tokens.css",
    "/resource:`"$CoreDll`",DriveSyncApp.runtime.Microsoft.Web.WebView2.Core.dll",
    "/resource:`"$FormsDll`",DriveSyncApp.runtime.Microsoft.Web.WebView2.WinForms.dll",
    "/resource:`"$Loader`",DriveSyncApp.runtime.WebView2Loader.dll",
    "/resource:`"$Rclone`",DriveSyncApp.runtime.rclone.exe"
)

Write-Host "Embedding rclone from: $Rclone"
Write-Host ("rclone size: {0:N1} MB" -f ((Get-Item $Rclone).Length / 1MB))
Write-Host "Output: $OutExe"

$args = @(
    "/nologo",
    "/target:winexe",
    "/platform:anycpu",
    "/optimize+",
    "/warn:4",
    "/out:$OutExe",
    "/reference:$CoreDll",
    "/reference:$FormsDll",
    "/reference:System.Windows.Forms.dll",
    "/reference:System.Drawing.dll",
    "/reference:System.Web.Extensions.dll",
    "/reference:System.IO.Compression.dll",
    "/reference:System.IO.Compression.FileSystem.dll"
) + $res + @(
    "$Root\src\DriveSync.cs",
    "$Root\src\DriveSync.Extra.cs"
)

& $Csc @args
if ($LASTEXITCODE -ne 0) { throw "csc failed with exit $LASTEXITCODE" }

$readme = @"
DriveSync portable build
========================

Give someone only this file: DriveSync.exe

First launch next to it will create:
  Microsoft.Web.WebView2.Core.dll
  Microsoft.Web.WebView2.WinForms.dll
  WebView2Loader.dll
  rclone.exe
  portable.txt
  config.json / exclude.txt / logs\  (after they use the app)

No separate rclone or UI folder install is required.

Needs on the other PC:
  - Windows 10 or 11 (includes .NET Framework 4.x)
  - Microsoft Edge WebView2 Runtime (already on most PCs with Edge)
  - Internet access for Google sign-in and Drive uploads

Optional:
  - WinFsp only if they want a Drive letter (G:). Upload/copy works without it.

Do not copy your own config.json if it contains your Google client secret.
A fresh DriveSync.exe starts with empty settings; the other person signs in themselves.
"@
Set-Content -Path (Join-Path $Dist "README.txt") -Value $readme -Encoding UTF8

$info = Get-Item $OutExe
Write-Host ("Build OK: {0} ({1:N1} MB)" -f $info.FullName, ($info.Length / 1MB))

Add-Type -AssemblyName System.Reflection
$asm = [System.Reflection.Assembly]::LoadFile($info.FullName)
$names = $asm.GetManifestResourceNames() | Sort-Object
Write-Host "Embedded resources:"
$names | ForEach-Object { Write-Host "  $_" }
$need = @(
    "DriveSyncApp.ui.index.html",
    "DriveSyncApp.runtime.rclone.exe",
    "DriveSyncApp.runtime.WebView2Loader.dll",
    "DriveSyncApp.runtime.Microsoft.Web.WebView2.Core.dll",
    "DriveSyncApp.runtime.Microsoft.Web.WebView2.WinForms.dll"
)
foreach ($n in $need) {
    if ($names -notcontains $n) { throw "Missing embedded resource: $n" }
}
Write-Host "All required resources present."
