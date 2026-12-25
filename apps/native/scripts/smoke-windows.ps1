# Starts Wings on Windows, waits for its window, types a command into its terminal and splits it, saves pictures of the
# screen in $Out and stops it. Fails when no window opens, Wings ends by itself, or the shell never ran the command.
param([Parameter(Mandatory)][string]$Exe, [Parameter(Mandatory)][string]$Out)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
New-Item -ItemType Directory -Force $Out | Out-Null
$project = Join-Path ([System.IO.Path]::GetTempPath()) "wings-smoke-$PID\Example project"
New-Item -ItemType Directory $project | Out-Null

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
        [System.Windows.Forms.SendKeys]::SendWait('echo typed > typed.txt; dir{ENTER}')
        $typed = Wait-For 20 { Test-Path "$project\typed.txt" }
        # Ctrl+Shift+D splits the terminal.
        [System.Windows.Forms.SendKeys]::SendWait('^+d')
        Start-Sleep -Seconds 5
        Save-Screen 'typed'
    }
    Get-Content "$Out\stderr.txt"
    $app.Refresh()
    if ($app.HasExited) { throw "Wings ended by itself with exit code $($app.ExitCode)" }
    if ($app.MainWindowHandle -eq 0) { throw 'Wings opened no window in 30 seconds' }
    "Window: '$($app.MainWindowTitle)', $([math]::Round($app.WorkingSet64 / 1MB)) MB"
    Get-CimInstance Win32_Process -Filter "ParentProcessId = $($app.Id)" | ForEach-Object { "Started: $($_.Name)" }
    if (-not $typed) { throw "The terminal didn't run the command that was typed into it" }
} finally {
    if (-not $app.HasExited) { $app.Kill($true) }
}
