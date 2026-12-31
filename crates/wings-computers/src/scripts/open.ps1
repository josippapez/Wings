$ErrorActionPreference='Stop';$ProgressPreference='SilentlyContinue'
$dir="$data\ssh";$conf="$dir\sshd_config";$system=[Environment]::SystemDirectory
function server{Get-Service sshd -ErrorAction SilentlyContinue}
# What its files let only some people do, which wins over the rest
function passwords{
  foreach($file in Get-ChildItem $dir -Recurse -File|Where-Object{$_.Name -eq 'sshd_config' -or $_.Extension -eq '.conf'}){
    $some=$file.Extension -eq '.conf'
    foreach($line in Get-Content -LiteralPath $file.FullName){if($line -match '^\s*match\b'){$some=$true};if($some -and $line -match $yes){$line}}
  }
}
$yes='^\s*(password|kbdinteractive|challengeresponse)authentication[\s="]+(?![\s="]|no\b)'
$takes="This PC's SSH server lets people sign in with a password, so it wasn't opened to your network. Set PasswordAuthentication and KbdInteractiveAuthentication to no in $conf and restart it, then try again."
# A server that runs already is yours and stays as it is. One Windows installs now, or that never ran, is made safe first
$fresh="$((server).Status)" -ne 'Running'
if($fresh){
  # Its folder says who may sign in, and anyone here may make one of that name. So it is made locked, with the rights the
  # server itself gives it, and marked as Wings' where only administrators can. One without the mark isn't trusted: who made
  # it may have set its rights right afterwards
  $rights=New-Object Security.AccessControl.DirectorySecurity
  $rights.SetSecurityDescriptorSddlForm('O:BAD:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;AU)')
  if((Test-Path -LiteralPath $dir) -and -not(Test-Path $mark)){
    if(Get-ChildItem -LiteralPath $dir -Force){quit 7 "$dir has the settings of an SSH server that isn't running, and Wings didn't make them. If they are yours, start that server. If not, delete the folder. Then try again."}
    [IO.Directory]::Delete($dir)
  }
  if(-not(Test-Path $dir)){
    # PowerShell 7 has it elsewhere
    $made=if('IO.FileSystemAclExtensions' -as [type]){[IO.FileSystemAclExtensions]::CreateDirectory($rights,$dir)}else{[IO.Directory]::CreateDirectory($dir,$rights)}
  }
  trust $dir
  Set-Acl -LiteralPath $dir $rights
  if(-not(Test-Path $mark)){New-Item $mark|Out-Null}
  if(-not(server)){try{Add-WindowsCapability -Online -Name 'OpenSSH.Server~~~~0.0.1.0'|Out-Null}catch{}}
  if(-not(server)){quit 3 "Windows couldn't install its SSH server. Add 'OpenSSH Server' in Windows Settings, System, Optional features, then try again."}
  trust $dir
  Get-ChildItem $dir -Force|Where-Object{$_.Name -match '^(sshd_config|administrators_authorized_keys|ssh_host_.*)$'}|ForEach-Object{trust $_.FullName}
  if(passwords){quit 6 $takes}
  # Keys only, no passwords, and only from this network, before it first starts
  if(-not(Test-Path $conf)){
    Copy-Item "$system\OpenSSH\sshd_config_default" $conf
    # With Windows' permission prompt turned off it belongs to the account, and wouldn't be trusted the next time
    $its=Get-Acl -LiteralPath $conf;$its.SetOwner([Security.Principal.SecurityIdentifier]'S-1-5-32-544');Set-Acl -LiteralPath $conf $its
  }
  $text=[IO.File]::ReadAllText($conf);$only="PasswordAuthentication no`r`nChallengeResponseAuthentication no`r`n"
  if(-not $text.StartsWith($only)){[IO.File]::WriteAllText($conf,$only+$text)}
  Set-NetFirewallRule -Name 'OpenSSH-Server-In-TCP' -RemoteAddress LocalSubnet -ErrorAction SilentlyContinue
}
Set-Service sshd -StartupType Automatic
try{Start-Service sshd}catch{quit 4 "This PC's SSH server doesn't start. Look for sshd in Windows' Event Viewer."}
$port=@(Select-String -Path $conf -Pattern '^\s*Port\s+(\d+)'|ForEach-Object{$_.Matches[0].Groups[1].Value})+22|Select-Object -First 1
# It has to be reachable from this network, unless a rule of yours lets it through already
$net=@(Get-NetConnectionProfile|ForEach-Object{"$($_.NetworkCategory)" -replace 'DomainAuthenticated','Domain'}|Select-Object -Unique)
$on=@(Get-NetFirewallPortFilter -Protocol TCP|Where-Object{$_.LocalPort -contains $port})
# Asked about no rule at all, Windows answers with every one
$mine=@(if($on){$on|Get-NetFirewallRule})|Where-Object{$_.Name -ne 'wings-ssh' -and "$($_.Enabled) $($_.Direction) $($_.Action)" -eq 'True Inbound Allow'}
$closed=@($net|Where-Object{$n=$_;-not($mine|Where-Object{"$($_.Profile)" -eq 'Any' -or "$($_.Profile)" -split ', ' -contains $n})}).Count
# A server of yours that takes passwords isn't opened: anyone on this network could try some
if($closed -and -not $fresh){
  $own=Get-CimInstance Win32_Service -Filter "Name='sshd'"
  $exe=if($own.PathName -match '^"?(.*?sshd\.exe)'){$Matches[1]}
  $says=@(& $exe -T)
  # It goes by its files as they were when it started
  $since=(Get-Process -Id $own.ProcessId).StartTime
  $changed=Get-ChildItem $dir -Recurse -File|Where-Object{($_.Name -eq 'sshd_config' -or $_.Extension -eq '.conf') -and $_.LastWriteTime -gt $since}
  if((passwords) -or ($says -match $yes) -or $says -notcontains 'passwordauthentication no' -or $changed){quit 6 $takes}
}
# The key of the computer that is let in, for an administrator: it signs in as any of them. Everyone else has a file of their own
if($admin){
  $keys="$dir\administrators_authorized_keys"
  # Its rights are set below, so one that somebody else made there would pass for the administrators' own
  trust $dir
  if(Test-Path -LiteralPath $keys){trust $keys}else{New-Item $keys -ItemType File|Out-Null}
  # The server doesn't take the file when anybody else has rights to it
  $only=New-Object Security.AccessControl.FileSecurity
  $only.SetSecurityDescriptorSddlForm('O:BAD:PAI(A;;FA;;;SY)(A;;FA;;;BA)')
  Set-Acl -LiteralPath $keys $only
  $had=[IO.File]::ReadAllText($keys)
  if(($had -split "`r?`n") -notcontains '{{KEY}}'){
    $gap=if($had -and -not $had.EndsWith("`n")){"`r`n"}else{''}
    [IO.File]::AppendAllText($keys,$gap+"{{KEY}}`r`n")
  }
}
# Wings compares it with the key of who answers, and doesn't run as administrator: newer servers let nobody else read theirs
$copy="$dir\wings_host_key.pub"
if(Test-Path -LiteralPath $copy){Remove-Item -LiteralPath $copy -Force}
if(Test-Path -LiteralPath "$dir\ssh_host_ed25519_key.pub"){
  New-Item $copy -ItemType File|Out-Null
  $all=New-Object Security.AccessControl.FileSecurity
  $all.SetSecurityDescriptorSddlForm('O:BAD:PAI(A;;FA;;;SY)(A;;FA;;;BA)(A;;FR;;;AU)')
  Set-Acl -LiteralPath $copy $all
  [IO.File]::WriteAllText($copy,[IO.File]::ReadAllText("$dir\ssh_host_ed25519_key.pub"))
}
if($closed){
  Remove-NetFirewallRule -Name wings-ssh -ErrorAction SilentlyContinue
  New-NetFirewallRule -Name wings-ssh -DisplayName 'Wings: your other computers on this network' -Direction Inbound -Protocol TCP -LocalPort $port -RemoteAddress LocalSubnet -Action Allow -Profile $net|Out-Null
}
