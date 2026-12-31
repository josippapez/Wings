$ErrorActionPreference='Stop';$ProgressPreference='SilentlyContinue'
$dir="$data\ssh";$conf="$dir\sshd_config";$system=[Environment]::SystemDirectory
function server{Get-Service sshd -ErrorAction SilentlyContinue}
# A server that runs already is yours and stays as it is. One Windows installs now, or that never ran, is made safe first
$fresh="$((server).Status)" -ne 'Running'
if($fresh){
  # Its folder says who may sign in, and anyone here may make one of that name. So it is made locked, with the rights the
  # server itself gives it, and nothing that somebody without administrator rights made there before is trusted
  function trust($path){
    $at=Get-Item -LiteralPath $path -Force
    if(($at.Attributes -band [IO.FileAttributes]::ReparsePoint) -or (Get-Acl -LiteralPath $path).GetOwner([Security.Principal.SecurityIdentifier]).Value -notin 'S-1-5-18','S-1-5-32-544'){
      quit 5 "$path isn't owned by this PC's administrators, so its SSH server can't be trusted. Delete it, then try again."
    }
  }
  $rights=New-Object Security.AccessControl.DirectorySecurity
  $rights.SetSecurityDescriptorSddlForm('O:BAD:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;AU)')
  if(-not(Test-Path $dir)){
    # PowerShell 7 has it elsewhere
    $made=if('IO.FileSystemAclExtensions' -as [type]){[IO.FileSystemAclExtensions]::CreateDirectory($rights,$dir)}else{[IO.Directory]::CreateDirectory($dir,$rights)}
  }
  trust $dir
  Set-Acl -LiteralPath $dir $rights
  if(-not(server)){try{Add-WindowsCapability -Online -Name 'OpenSSH.Server~~~~0.0.1.0'|Out-Null}catch{}}
  if(-not(server)){quit 3 "Windows couldn't install its SSH server. Add 'OpenSSH Server' in Windows Settings, System, Optional features, then try again."}
  trust $dir
  Get-ChildItem $dir -Force|Where-Object{$_.Name -match '^(sshd_config|administrators_authorized_keys|ssh_host_.*)$'}|ForEach-Object{trust $_.FullName}
  # Keys only, no passwords, and only from this network, before it first starts
  if(-not(Test-Path $conf)){Copy-Item "$system\OpenSSH\sshd_config_default" $conf}
  $text=[IO.File]::ReadAllText($conf);$only="PasswordAuthentication no`r`nChallengeResponseAuthentication no`r`n"
  if(-not $text.StartsWith($only)){[IO.File]::WriteAllText($conf,$only+$text)}
  Set-NetFirewallRule -Name 'OpenSSH-Server-In-TCP' -RemoteAddress LocalSubnet -ErrorAction SilentlyContinue
}
Set-Service sshd -StartupType Automatic
try{Start-Service sshd}catch{quit 4 "This PC's SSH server doesn't start. Look for sshd in Windows' Event Viewer."}
$port=@(Select-String -Path $conf -Pattern '^\s*Port\s+(\d+)'|ForEach-Object{$_.Matches[0].Groups[1].Value})+22|Select-Object -First 1
# Reachable from this network, unless a rule of yours lets it through already
$net=@(Get-NetConnectionProfile|ForEach-Object{"$($_.NetworkCategory)" -replace 'DomainAuthenticated','Domain'}|Select-Object -Unique)
$on=@(Get-NetFirewallPortFilter -Protocol TCP|Where-Object{$_.LocalPort -contains $port})
# Asked about no rule at all, Windows answers with every one
$mine=@(if($on){$on|Get-NetFirewallRule})|Where-Object{$_.Name -ne 'wings-ssh' -and "$($_.Enabled) $($_.Direction) $($_.Action)" -eq 'True Inbound Allow'}
if($net|Where-Object{$n=$_;-not($mine|Where-Object{"$($_.Profile)" -eq 'Any' -or "$($_.Profile)" -split ', ' -contains $n})}){
  # A server of yours that takes passwords isn't opened: anyone on this network could try some
  if(-not $fresh){
    $exe=if((Get-CimInstance Win32_Service -Filter "Name='sshd'").PathName -match '^"?(.*?sshd\.exe)'){$Matches[1]}
    if(@(& $exe -T|Where-Object{$_ -match '^(password|kbdinteractive|challengeresponse)authentication no$'}).Count -lt 2){
      quit 6 "This PC's SSH server lets people sign in with a password, so it wasn't opened to your network. Set PasswordAuthentication and KbdInteractiveAuthentication to no in $conf and restart it, then try again."
    }
  }
  Remove-NetFirewallRule -Name wings-ssh -ErrorAction SilentlyContinue
  New-NetFirewallRule -Name wings-ssh -DisplayName 'Wings: your other computers on this network' -Direction Inbound -Protocol TCP -LocalPort $port -RemoteAddress LocalSubnet -Action Allow -Profile $net|Out-Null
}
# The key of the computer that is let in, for an administrator: it signs in as any of them. Everyone else has a file of their own
if($admin){
  $keys="$dir\administrators_authorized_keys"
  $had=if(Test-Path $keys){[IO.File]::ReadAllText($keys)}else{''}
  if(($had -split "`r?`n") -notcontains '{{KEY}}'){
    $gap=if($had -and -not $had.EndsWith("`n")){"`r`n"}else{''}
    [IO.File]::AppendAllText($keys,$gap+"{{KEY}}`r`n")
  }
  # The server doesn't take the file when anybody else has rights to it
  $only=New-Object Security.AccessControl.FileSecurity
  $only.SetSecurityDescriptorSddlForm('O:BAD:PAI(A;;FA;;;SY)(A;;FA;;;BA)')
  Set-Acl -LiteralPath $keys $only
}
