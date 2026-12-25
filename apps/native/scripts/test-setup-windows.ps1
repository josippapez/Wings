# Tries Wings' installer on a throwaway Windows, such as a GitHub runner: it installs, updates and uninstalls Wings for
# the person who runs it, and stops it. It installs an older copy, opens it, updates it to $Setup as the app does (the
# `update_check` example, $Checker, stands in for the app's dialog), lets two updates fail, and uninstalls it. $Package
# is the folder $Setup was made from. Logs and pictures of the screen go to $Out.
param([Parameter(Mandatory)][string]$Package, [Parameter(Mandatory)][string]$Setup, [Parameter(Mandatory)][string]$Checker, [Parameter(Mandatory)][string]$Out)
$ErrorActionPreference = 'Stop'
# Some of what it runs is meant to fail.
$PSNativeCommandUseErrorActionPreference = $false
Add-Type -AssemblyName System.Windows.Forms, System.Drawing

$app = "$env:LOCALAPPDATA\Programs\Wings"
$data = "$env:LOCALAPPDATA\dev.wings.app"
$programs = [Environment]::GetFolderPath('Programs')
$entry = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{2B8B6B37-0348-4D39-95B7-5EBB8FB967A0}_is1'
if (Test-Path $app) { throw "Wings is installed here: this is for a computer that has none" }
$Out = (New-Item -ItemType Directory -Force $Out).FullName
$Package = (Resolve-Path $Package).Path
$Checker = (Resolve-Path $Checker).Path
$real = Get-Item $Setup
$work = (New-Item -ItemType Directory (Join-Path ([System.IO.Path]::GetTempPath()) "wings-setup-$PID")).FullName
$project = (New-Item -ItemType Directory "$work\Example project").FullName
$version = $real.Name -replace '^Wings-(.+)-windows-x86_64-setup\.exe$', '$1'

# Each check runs even after one that failed, so one run says all there is to fix.
$failed = @()
function Check([string]$what, $ok) {
    if ($ok) { "ok      $what" | Out-Host } else { "FAILED  $what" | Out-Host; $script:failed += $what }
}
function Wait-For([int]$seconds, [scriptblock]$done) {
    foreach ($try in 1..($seconds * 2)) {
        if (& $done) { return $true }
        Start-Sleep -Milliseconds 500
    }
    $false
}
function Save-Screen([string]$name) {
    $screen = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $picture = New-Object System.Drawing.Bitmap $screen.Width, $screen.Height
    [System.Drawing.Graphics]::FromImage($picture).CopyFromScreen($screen.Location, [System.Drawing.Point]::Empty, $screen.Size)
    $picture.Save("$Out\$name.png")
}
# The program's exit code. It doesn't wait for what the program leaves running.
function Run([string]$program, [string[]]$arguments) {
    $process = Start-Process $program -ArgumentList $arguments -PassThru
    $null = $process.Handle
    if (-not $process.WaitForExit(300000)) { throw "$program still runs after 5 minutes" }
    $process.ExitCode
}
function Install([System.IO.FileInfo]$setup, [string]$log, [string[]]$more = @()) {
    Run $setup.FullName (@('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', "/LOG=`"$Out\$log.log`"") + $more)
}
# A copy of the uninstaller goes on after it ends, and the folder is about the last thing to go.
function Uninstall {
    $null = Run "$app\unins000.exe" @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART')
    Wait-For 60 { -not (Test-Path $app) }
    Start-Sleep -Seconds 3
}
function Installed-Version { (Get-ItemProperty $entry -ErrorAction SilentlyContinue).DisplayVersion }
# As it is written, with its variables' names.
function User-Path { (Get-Item HKCU:\Environment).GetValue('Path', '', 'DoNotExpandEnvironmentNames') }
function Whole { -not (Get-ChildItem $Package -File | Where-Object { (Get-FileHash $_.FullName).Hash -ne (Get-FileHash "$app\$($_.Name)" -ErrorAction SilentlyContinue).Hash }) }
function Opened { Get-Process wings-native -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq "$app\wings-native.exe" -and $_.MainWindowHandle -ne 0 } }
function Close-Wings { Opened | ForEach-Object { $_.Kill($true); $_.WaitForExit() } }
# The older and newer installers hold the same app: what they say they are differs, and the older one has a file more.
function Make([string]$made, [string]$from) { & "$PSScriptRoot/setup-windows.ps1" -Package $from -Out "$work\$made" -Version $made -Compression zip/1 }

# A release's files as release-windows.sh makes them, signed with the key of the updater's tests.
function Release([System.IO.FileInfo]$setup, [string]$of) {
    $folder = (New-Item -ItemType Directory "$work\release $([guid]::NewGuid())").FullName
    Copy-Item $setup.FullName $folder
    $feed = "$folder\wings-latest-windows-x86_64.json"
    [System.IO.File]::WriteAllText($feed, ([ordered]@{
        bundle_identifier = 'dev.wings.app'; version = $of; platform = 'windows-x86_64'; artifact = $setup.Name
        size = $setup.Length; sha256 = (Get-FileHash $setup.FullName).Hash.ToLower(); notes = ''
    } | ConvertTo-Json -Compress))
    Start-Process node -ArgumentList "`"$PSScriptRoot\..\src\updater_test_sign.mjs`"" -RedirectStandardInput $feed -RedirectStandardOutput "$work\signed.json" -NoNewWindow -Wait
    $signed = Get-Content "$work\signed.json" | ConvertFrom-Json
    [System.IO.File]::WriteAllText("$feed.sig", $signed.signature)
    $env:WINGS_UPDATE_FROM = $folder
    $env:WINGS_UPDATE_KEY = $signed.key
}
# What Wings' "Install and restart" does: it ends as soon as the installer waits for it.
function Update {
    $said = & "$app\update_check.exe" --project $project 2>&1 | Out-String
    $said | Out-Host
    $LASTEXITCODE -eq 0
}

$path = User-Path
try {
    Copy-Item -Recurse $Package "$work\older"
    'Not in the version after it' | Set-Content "$work\older\retired.dll"
    $older = Make '0.0.1' "$work\older"
    $newer = Make '99.0.0' $Package

    '--- Install' | Out-Host
    Check 'a silent install ends well' ((Install $older 'install') -eq 0)
    Check 'every file is there under its own name' ((Whole) -and (Test-Path "$app\retired.dll"))
    Check 'Windows lists its version' ((Installed-Version) -eq '0.0.1')
    Check 'Windows lists its icon' ((Get-ItemProperty $entry).DisplayIcon -eq "$app\wings-native.exe")
    $shortcut = (New-Object -ComObject Shell.Application).Namespace($programs).ParseName('Wings.lnk')
    Check "the Start menu's shortcut has the app's id" ($shortcut -and $shortcut.ExtendedProperty('System.AppUserModel.ID') -eq 'dev.wings.app')
    Check 'no shortcut on the desktop unasked' (-not (Test-Path "$([Environment]::GetFolderPath('Desktop'))\Wings.lnk"))
    Check 'PATH stays as it was unasked' ((User-Path) -eq $path)

    '--- Open' | Out-Host
    try { & "$PSScriptRoot/smoke-windows.ps1" -Exe "$app\wings-native.exe" -Plugin "$PSScriptRoot/../../../plugins/changes" -Out $Out | Out-Host } catch { Check "the installed Wings opens: $_" $false }

    '--- Update' | Out-Host
    Release $real $version
    $said = & $Checker 2>&1 | Out-String
    Check "a copy that isn't installed refuses to update" ($LASTEXITCODE -ne 0 -and $said -match "can't update itself")
    Copy-Item $Checker "$app\update_check.exe"
    # As the one Claude Code in another terminal keeps running.
    $helper = [System.Diagnostics.Process]::Start([System.Diagnostics.ProcessStartInfo]@{ FileName = "$app\wings.exe"; Arguments = '--mcp none'; RedirectStandardInput = $true; UseShellExecute = $false })
    Check 'the update starts' (Update)
    Check 'Wings opens again' (Wait-For 180 { Opened })
    Check 'Windows lists the new version' ((Installed-Version) -eq $version)
    Check 'every file is the new one' (Whole)
    Check 'a file only the older version had is gone, and one that is not from Wings stays' (-not (Test-Path "$app\retired.dll") -and (Test-Path "$app\update_check.exe"))
    Check 'a wings command that ran went on running' (-not $helper.HasExited)
    Check "the update's download is gone" (Wait-For 60 { -not (Get-ChildItem "$data\updates" -ErrorAction SilentlyContinue) })
    Start-Sleep -Seconds 10
    Save-Screen 'updated'
    if (Opened) {
        $null = (New-Object -ComObject WScript.Shell).AppActivate((Opened).Id)
        [System.Windows.Forms.SendKeys]::SendWait('echo updated > updated.txt{ENTER}')
    }
    Check 'it opened with the arguments it had: the terminal is in the project' (Wait-For 20 { Test-Path "$project\updated.txt" })
    Check "an installer doesn't touch an open Wings" ((Install $newer 'open') -ne 0 -and (Installed-Version) -eq $version -and (Opened))
    Close-Wings
    $helper.Kill()

    '--- Update with a file in use' | Out-Host
    Release $newer '99.0.0'
    $held = [System.IO.File]::Open("$app\wings.exe", 'Open', 'Read', 'Read')
    Check 'the update starts' (Update)
    Check 'Wings opens again' (Wait-For 180 { Opened })
    Check 'Wings is the one it was' ((Installed-Version) -eq $version -and (Whole))
    Check 'the reason is kept' ((Get-Content "$data\updates\*\reason" -ErrorAction SilentlyContinue) -match '^wings\.exe is in use')
    Start-Sleep -Seconds 10
    Save-Screen 'update-in-use'
    $held.Close()
    Close-Wings

    '--- Update with an installer that fails halfway' | Out-Host
    $bytes = [System.IO.File]::ReadAllBytes($newer.FullName)
    $middle = [int]($bytes.Length / 2)
    foreach ($i in 0..4095) { $bytes[$middle + $i] = $bytes[$middle + $i] -bxor 0xff }
    [System.IO.File]::WriteAllBytes($newer.FullName, $bytes)
    $newer.Refresh()
    Release $newer '99.0.0'
    Check 'the update starts' (Update)
    Check 'Wings opens again' (Wait-For 180 { Opened })
    Check 'Wings is the one it was' ((Installed-Version) -eq $version -and (Whole))
    Check 'nothing of the update is left beside it' (-not (Test-Path "$app\old"))
    Start-Sleep -Seconds 10
    Save-Screen 'update-failed'
    Get-ChildItem "$data\updates\*\install.log" -ErrorAction SilentlyContinue | Copy-Item -Destination "$Out\update-failed.log"
    Close-Wings

    '--- Uninstall' | Out-Host
    Remove-Item "$app\update_check.exe"
    $kept = (Get-ChildItem $data).Name -join ', '
    # As Wings' first notification makes it.
    $null = New-Item -Force 'HKCU:\Software\Classes\AppUserModelId\dev.wings.app'
    Check 'the folder is gone' (Uninstall)
    Check "Windows doesn't list it any more" (-not (Test-Path $entry))
    Check 'the shortcut is gone' (-not (Test-Path "$programs\Wings.lnk"))
    Check "the notifications' name is gone" (-not (Test-Path 'HKCU:\Software\Classes\AppUserModelId\dev.wings.app'))
    Check 'PATH is as it was' ((User-Path) -eq $path)
    Check "the data is left: $kept" ($kept -and ((Get-ChildItem $data).Name -join ', ') -eq $kept)

    '--- The wings command' | Out-Host
    Check 'an install with the command ends well' ((Install $older 'command' @('/TASKS=command')) -eq 0)
    Check 'PATH has it' ((User-Path) -eq "$path;$app\bin")
    Check 'it runs' ((& "$app\bin\wings.cmd" 2>&1 | Out-String) -match 'Usage: wings')
    Check 'a second install adds it once' ((Install $older 'again') -eq 0 -and (User-Path) -eq "$path;$app\bin")
    Check 'the folder is gone' (Uninstall)
    Check 'PATH is as it was' ((User-Path) -eq $path)
} finally {
    Get-ChildItem $app -ErrorAction SilentlyContinue | Format-Table Name, Length | Out-Host
    Close-Wings
}
if ($failed) { throw "Failed:`n$($failed -join "`n")" }
'The installer works' | Out-Host
# Not the exit code of the last program that was meant to fail, which GitHub's step would take for its own.
exit 0
