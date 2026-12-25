# Starts Wings on Windows, waits for its window, types a command into its terminal and splits it, turns the Changes plugin
# ($Plugin, its folder) on and asks it for the project's changed files, saves pictures of the screen in $Out and stops it.
# Fails when no window opens, Wings ends by itself, the shell never ran the command, or the plugin didn't answer.
param([Parameter(Mandatory)][string]$Exe, [Parameter(Mandatory)][string]$Plugin, [Parameter(Mandatory)][string]$Out)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
New-Item -ItemType Directory -Force $Out | Out-Null
$project = Join-Path ([System.IO.Path]::GetTempPath()) "wings-smoke-$PID\Example project"
New-Item -ItemType Directory $project | Out-Null
git -C $project init --quiet
'one' | Set-Content "$project\kept.txt"
git -C $project add kept.txt
git -C $project -c user.name=Test -c user.email=test@example.com commit --quiet -m 'First'
if ($LASTEXITCODE -ne 0) { throw "git couldn't make the example project" }
$wings = Join-Path (Split-Path $Exe) 'wings.exe'

function Save-Screen([string]$name) {
    $screen = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $picture = New-Object System.Drawing.Bitmap $screen.Width, $screen.Height
    [System.Drawing.Graphics]::FromImage($picture).CopyFromScreen($screen.Location, [System.Drawing.Point]::Empty, $screen.Size)
    $picture.Save("$Out\$name.png")
}
function Wait-For([int]$seconds, [scriptblock]$done) {
    foreach ($try in 1..($seconds * 2)) {
        if (& $done) { return $true }
        Start-Sleep -Milliseconds 500
    }
    $false
}

$app = Start-Process $Exe -ArgumentList '--project', "`"$project`"" -PassThru -RedirectStandardError "$Out\stderr.txt"
# Without this read of it, a process that has ended has no exit code.
$null = $app.Handle
try {
    $null = Wait-For 30 { $app.Refresh(); $app.HasExited -or $app.MainWindowHandle -ne 0 }
    # Time for the shell to start and its prompt to be drawn.
    Start-Sleep -Seconds 10
    Save-Screen 'window'
    $typed = $false
    if (-not $app.HasExited) {
        $null = (New-Object -ComObject WScript.Shell).AppActivate($app.Id)
        # A new install is asked about the official plugins, over the terminal.
        [System.Windows.Forms.SendKeys]::SendWait('{ESC}')
        Start-Sleep -Seconds 1
        [System.Windows.Forms.SendKeys]::SendWait('echo typed > typed.txt; dir{ENTER}')
        $typed = Wait-For 20 { Test-Path "$project\typed.txt" }
        # Ctrl+Shift+D splits the terminal.
        [System.Windows.Forms.SendKeys]::SendWait('^+d')
        Start-Sleep -Seconds 5
        Save-Screen 'typed'
        & $wings plugin link $Plugin 2>&1 | Out-Host
        Start-Sleep -Seconds 3
        Save-Screen 'plugin-review'
        # Past "Cancel" to "Turn on".
        [System.Windows.Forms.SendKeys]::SendWait('{TAB}{TAB}{ENTER}')
        $answered = Wait-For 60 {
            $script:said = & $wings changes changed_files "cwd=$project" 2>&1 | Out-String
            $said -match 'typed\.txt'
        }
        "The Changes plugin said: $said"
        Save-Screen 'plugin'
    }
    Get-Content "$Out\stderr.txt"
    $app.Refresh()
    if ($app.HasExited) { throw "Wings ended by itself with exit code $($app.ExitCode)" }
    if ($app.MainWindowHandle -eq 0) { throw 'Wings opened no window in 30 seconds' }
    "Window: '$($app.MainWindowTitle)', $([math]::Round($app.WorkingSet64 / 1MB)) MB"
    Get-CimInstance Win32_Process -Filter "ParentProcessId = $($app.Id)" | ForEach-Object { "Started: $($_.Name)" }
    if (-not $typed) { throw "The terminal didn't run the command that was typed into it" }
    if (-not $answered) { throw "The Changes plugin didn't list the file that changed" }
} finally {
    if (-not $app.HasExited) { $app.Kill($true) }
}
