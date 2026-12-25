# Puts what Wings needs on Windows in the folder $Out: the programs `cargo build --release` made in $Built, and the
# terminal host Microsoft ships apart from Windows, which is newer than the one in it.
param([Parameter(Mandatory)][string]$Built, [Parameter(Mandatory)][string]$Out)
$ErrorActionPreference = 'Stop'

$version = '1.25.261218001'
$sha512 = '1qE3NT/DoiVqTCjLiorAA96ZzGf1q5mHV1epbpf3TvqTiMwi5Vm2UlDg/SJJT43NWSQdmJIrLg2Ra+B9A/T1aQ=='
$package = 'microsoft.windows.console.conpty'

if (Test-Path $Out) { throw "$Out is already there" }
New-Item -ItemType Directory $Out | Out-Null
'wings-native.exe', 'wings.exe', 'wings-plugin-worker.exe', 'wings-embed.exe' | ForEach-Object { Copy-Item "$Built/$_" $Out }
Copy-Item "$PSScriptRoot/../../../LICENSE", "$PSScriptRoot/../../../THIRD-PARTY-NOTICES" $Out

$work = Join-Path ([System.IO.Path]::GetTempPath()) "wings-conpty-$PID"
New-Item -ItemType Directory $work | Out-Null
try {
    Invoke-WebRequest "https://api.nuget.org/v3-flatcontainer/$package/$version/$package.$version.nupkg" -OutFile "$work/conpty.zip"
    $hash = [Convert]::ToBase64String([Convert]::FromHexString((Get-FileHash "$work/conpty.zip" -Algorithm SHA512).Hash))
    if ($hash -ne $sha512) { throw "The terminal host's package isn't the pinned one: its SHA-512 is $hash" }
    Expand-Archive "$work/conpty.zip" "$work/conpty"
    # Beside each other and Wings: `conpty.dll` looks for its host there first.
    Copy-Item "$work/conpty/runtimes/win-x64/native/conpty.dll", "$work/conpty/build/native/runtimes/x64/OpenConsole.exe" $Out
} finally {
    Remove-Item -Recurse -Force $work
}

# What of Microsoft's C++ runtime these need goes beside them, as not every PC has it. It can't be linked in: the ONNX
# Runtime in `wings-embed` is made for the separate files.
$studio = & "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products * -property installationPath
$runtime = Get-Item "$studio\VC\Redist\MSVC\*\x64\Microsoft.VC*.CRT" | Sort-Object { [version]$_.Parent.Parent.Name } | Select-Object -Last 1
$read = @{}
while ($file = Get-ChildItem "$Out/*" -Include *.exe, *.dll | Where-Object { -not $read[$_.Name] } | Select-Object -First 1) {
    $needs = & "$env:ProgramFiles\LLVM\bin\llvm-objdump.exe" -p $file | Select-String 'DLL Name: (.+)' | ForEach-Object { $_.Matches.Groups[1].Value.Trim() }
    if (-not $needs) { throw "Couldn't read what $($file.Name) needs" }
    "$($file.Name): $needs"
    $needs | Where-Object { $_ -match '^(vcruntime|msvcp|concrt)' -and -not (Test-Path "$Out/$_") } | ForEach-Object { Copy-Item "$runtime/$_" $Out }
    $read[$file.Name] = $true
}
Get-ChildItem $Out | Format-Table Name, Length
