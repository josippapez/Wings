# Lets Wings on your other computer run commands on this PC.
& {
function quit($code,$why){throw $why}
if(-not([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)){quit 1 'Open PowerShell as administrator, then paste this again.'}
$data=[Environment]::GetFolderPath('CommonApplicationData');$mark='HKLM:\SOFTWARE\Wings SSH';$admin=$true
{{OPEN}}
# Shows Wings that this is the PC you pasted it on
$hmac=New-Object Security.Cryptography.HMACSHA256 (,[Text.Encoding]::ASCII.GetBytes('{{TOKEN}}'))
$host_key=[IO.File]::ReadAllText("$dir\ssh_host_ed25519_key.pub").Split(' ')[1]
[IO.File]::WriteAllText("$dir\wings-{{PAIR}}",[BitConverter]::ToString($hmac.ComputeHash([Text.Encoding]::ASCII.GetBytes($host_key))).Replace('-','').ToLower())
$ip=(Get-NetIPConfiguration|Where-Object{$_.IPv4DefaultGateway}|Select-Object -First 1).IPv4Address.IPAddress
Write-Host "Done. Type this in Wings: $env:USERNAME@$ip"
}
