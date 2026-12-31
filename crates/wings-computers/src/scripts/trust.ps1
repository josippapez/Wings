# Stops unless only this PC's administrators can have changed what is at $path. Its owner doesn't say that: anyone can move a
# file of the administrators' here that they may write to
function trust($path){
  $sid=[Security.Principal.SecurityIdentifier];$at=Get-Item -LiteralPath $path -Force;$acl=Get-Acl -LiteralPath $path
  # Windows itself, the administrators and Windows' installer
  $ours='S-1-5-18','S-1-5-32-544','S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464'
  # Any right to write, delete or change the rights. S-1-3-0 stands for whoever makes a file in it
  $others=$acl.GetAccessRules($true,$true,$sid)|Where-Object{"$($_.AccessControlType)" -eq 'Allow' -and $_.IdentityReference.Value -notin ($ours+'S-1-3-0') -and ([int]$_.FileSystemRights -band 0x500D0046)}
  if(($at.Attributes -band [IO.FileAttributes]::ReparsePoint) -or $acl.GetOwner($sid).Value -notin $ours -or $others){
    # The folder that comes after this one isn't Wings' until it made it
    Remove-Item $mark -ErrorAction Ignore
    quit 5 "Somebody else on this PC may have changed $path, so its SSH server can't be trusted. Delete it, then try again."
  }
}
