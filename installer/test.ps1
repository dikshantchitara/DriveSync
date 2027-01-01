# Installs, updates and removes the real app, so it only runs on the throwaway machines of GitHub.
if (!$env:GITHUB_ACTIONS) { throw 'This changes the installed app of whoever runs it.' }
$ErrorActionPreference = 'Stop'
trap { "::error::$_ (line $($_.InvocationInfo.ScriptLineNumber))"; exit 1 }
$app = 'DriveSync'
$entry = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$app"
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
if (!(Test-Path $run)) { New-Item $run | Out-Null }  # missing until something starts with Windows
$links = "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\$app.lnk", "$([Environment]::GetFolderPath('Desktop'))\$app.lnk"
$ping = "$env:SystemRoot\System32\PING.EXE"

function Check($what, $ok) { if ($ok) { "ok    $what" } else { throw "FAILED: $what" } }
function Setup($file) { $p = Start-Process ".\$file" '/S' -Wait -PassThru; Check "$file ends well" ($p.ExitCode -eq 0) }
function Target($link) { (New-Object -ComObject WScript.Shell).CreateShortcut($link).TargetPath }
# With _? the uninstaller stays where it is, so that it can be waited for.
function Remove-App($dir) { (Start-Process "$dir\uninstall.exe" "/S _?=$dir" -Wait -PassThru).ExitCode }
function Check-Installed($dir) {
    Check 'the app is the published one' ((Get-FileHash "$dir\$app.exe").Hash -eq (Get-FileHash "app\$app.exe").Hash)
    Check 'nothing is left of the update' (!(Test-Path "$dir\$app.part") -and !(Test-Path "$dir\$app.old.exe"))
    foreach ($link in $links) { Check "shortcut $link" ((Target $link) -eq "$dir\$app.exe") }
    $e = Get-ItemProperty $entry
    $e | Format-List Display*, Publisher, Install*, *Uninstall*, EstimatedSize | Out-String
    Check 'the version is that of the app' ((Get-Item "app\$app.exe").VersionInfo.FileVersion -like "$($e.DisplayVersion)*")
    Check 'Windows removes it with the uninstaller' ($e.UninstallString -eq "`"$dir\uninstall.exe`"")
}
function Check-Gone($dir) {
    Check 'the app, its shortcuts and its entry are gone' (!(Test-Path "$dir\$app.exe") -and !(Test-Path $links[0]) -and !(Test-Path $links[1]) -and !(Test-Path $entry))
    Check 'it does not start with Windows' (!(Get-ItemProperty $run).$app)
}

$dir = "$env:LOCALAPPDATA\Programs\$app"
$data = "$env:LOCALAPPDATA\$app"

'--- on a clean PC'
Setup "$app-Setup.exe"
Check-Installed $dir
Set-Content "$dir\$app.exe" 'damaged'
Remove-Item $links
Setup "$app-Setup.exe"
'--- repaired'
Check-Installed $dir
$p = Start-Process "$dir\$app.exe" '--headless' -PassThru
for ($i = 0; $i -lt 60 -and !$state; $i++) { Start-Sleep 1; $state = Invoke-RestMethod http://127.0.0.1:48219/api/state -TimeoutSec 2 -ErrorAction SilentlyContinue }
Check 'the app runs and answers' ($null -ne $state.sync -and !$p.HasExited)
Check 'it unpacked rclone' ((& "$data\rclone.exe" version | Out-String) -match 'rclone v')
Check 'it does not start with Windows unasked' (!(Get-ItemProperty $run).$app)
New-Item "$data\logs", "$data\vfs-cache" -ItemType Directory -Force | Out-Null
Set-Content "$data\config.json" '{}'
Set-Content "$data\vfs-cache\unsent.txt" 'not on Drive yet'
Check 'the uninstaller ends well' ((Remove-App $dir) -eq 0)
Check-Gone $dir
Check 'the settings stay' (Test-Path "$data\config.json")

'--- a copy with its settings beside it, which is running'
$own = "$env:SystemDrive\It's my & DriveSync"
New-Item $own, "$env:TEMP\other" -ItemType Directory -Force | Out-Null
New-Item $entry -Force | New-ItemProperty -Name InstallLocation -Value $own | Out-Null
New-ItemProperty $run $app -Value '"C:\Downloads\DriveSync.exe" --minimized' -Force | Out-Null
Set-Content "$own\config.json" 'mine'
Copy-Item $ping "$own\$app.exe"
Copy-Item $ping "$env:TEMP\other\$app.exe"
$ours = Start-Process "$own\$app.exe" '-t 127.0.0.1' -PassThru -WindowStyle Hidden
$other = Start-Process "$env:TEMP\other\$app.exe" '-t 127.0.0.1' -PassThru -WindowStyle Hidden
Setup "$app-Setup.exe"
Check-Installed $own
Check 'the running one was closed' $ours.HasExited
Check 'another copy goes on' (!$other.HasExited)
Check 'it starts with Windows from its place' ((Get-ItemProperty $run).$app -eq "`"$own\$app.exe`" --minimized")
Check 'the settings beside it stay' ((Get-Content "$own\config.json") -eq 'mine')

'--- removing everything'
Setup 'small.exe'
$ours = Start-Process "$own\$app.exe" '-t 127.0.0.1' -PassThru -WindowStyle Hidden
schtasks /Create /TN DriveSync_Hourly /TR notepad /SC HOURLY /F | Out-Null
Check 'the uninstaller ends well' ((Remove-App $own) -eq 0)
Check-Gone $own
Check 'the running one was closed' $ours.HasExited
Check 'another copy goes on' (!$other.HasExited)
Check 'the hourly copy is gone' (!(Get-ScheduledTask DriveSync_Hourly -ErrorAction SilentlyContinue))
Check 'the settings beside it stay' ((Get-Content "$own\config.json") -eq 'mine')
Check 'the settings of this user are gone' (!(Test-Path "$data\config.json") -and !(Test-Path "$data\logs"))
Check 'unsent files stay' (Test-Path "$data\vfs-cache\unsent.txt")
$other.Kill()
