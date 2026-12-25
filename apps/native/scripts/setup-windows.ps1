# Makes Wings' installer (installer/wings.iss) in $Out from the folder package-windows.ps1 made, with Inno Setup 6, which
# GitHub's Windows runners have. $Version and $Compression are for test-setup-windows.ps1.
param([Parameter(Mandatory)][string]$Package, [Parameter(Mandatory)][string]$Out, [string]$Version, [string]$Compression = 'lzma2/max')
$ErrorActionPreference = 'Stop'

$compiler = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
if (-not (Test-Path $compiler)) { throw "Inno Setup 6 isn't installed: https://jrsoftware.org/isdl.php" }
if (-not $Version) {
    $Version = (Select-String -Path "$PSScriptRoot/../Cargo.toml" -Pattern '^version = "(.+)"$')[0].Matches.Groups[1].Value
    # An app that thinks it's older than its installer would offer itself the same update for ever.
    $built = (Get-Item "$Package/wings-native.exe").VersionInfo.ProductVersion
    if ($built -ne $Version) { throw "The app in $Package is $built, and Cargo.toml says $Version" }
}
$Out = (New-Item -ItemType Directory -Force $Out).FullName
$names = (Get-ChildItem $Package -File).Name -join ','
& $compiler /Q "/DVersion=$Version" "/DPackage=$((Resolve-Path $Package).Path)" "/DNames=$names" "/DCompression=$Compression" "/O$Out" "$PSScriptRoot/../installer/wings.iss" | Out-Host
if ($LASTEXITCODE -ne 0) { throw "Inno Setup ended with $LASTEXITCODE" }
Get-Item "$Out/Wings-$Version-windows-x86_64-setup.exe"
