$ErrorActionPreference='Stop'
$keys="$data\ssh\administrators_authorized_keys"
if(Test-Path -LiteralPath $keys){
  trust "$data\ssh";trust $keys
  [IO.File]::WriteAllLines($keys,[string[]]@([IO.File]::ReadAllLines($keys)|Where-Object{-not $_.Contains('{{KEY}}')}))
}
# With nobody left that Wings let in, the network isn't let in either
$own=@(Get-CimInstance Win32_UserProfile|ForEach-Object{"$($_.LocalPath)\.ssh\authorized_keys"})
if(-not(@($keys)+$own|Where-Object{(Test-Path -LiteralPath $_) -and [IO.File]::ReadAllText($_).Contains(' wings-')})){Remove-NetFirewallRule -Name wings-ssh -ErrorAction SilentlyContinue}
