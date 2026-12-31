$ProgressPreference='SilentlyContinue';$u=New-Object Text.UTF8Encoding $false;[Console]::OutputEncoding=$u;$OutputEncoding=$u
$w=[PowerShell]::Create().AddScript({param($id)$n='';while($n -notlike 'sshd*'){$top=$id;$id=(Get-CimInstance Win32_Process -Filter "ProcessId=$id").ParentProcessId;$n=(Get-Process -Id $id -ErrorAction Stop).ProcessName};while(Get-Process -Id $id -ErrorAction SilentlyContinue){Start-Sleep 1};taskkill /t /f /pid $top}).AddArgument($PID)
$global:LASTEXITCODE=0;$ok=$true
function say($e){[Console]::Error.WriteLine(($e|Out-String -Width 200).TrimEnd())}
try{$s=[ScriptBlock]::Create($u.GetString([Convert]::FromBase64String([Console]::In.ReadLine())))}catch{say $_.Exception.InnerException.Message;exit 1}
[void]$w.BeginInvoke()
try{. $s 2>&1|%{if($_ -is [Management.Automation.ErrorRecord]){if($_.FullyQualifiedErrorId -like 'NativeCommandError*'){[Console]::Error.WriteLine($_.Exception.Message)}else{$ok=$false;say $_}}else{$_}}|Out-String -Stream -Width 200|%{[Console]::Out.WriteLine($_.TrimEnd())}}catch{say $_;$ok=$false}finally{$w.Stop()}
if($LASTEXITCODE){exit $LASTEXITCODE};if(!$ok){exit 1}
