$ErrorActionPreference='Stop'
foreach($keys in "$env:USERPROFILE\.ssh\authorized_keys","$env:ProgramData\ssh\administrators_authorized_keys"){
  # The second is only for administrators to read, and to sign in with
  try{if(Test-Path $keys){[IO.File]::WriteAllLines($keys,[string[]]@([IO.File]::ReadAllLines($keys)|Where-Object{-not $_.Contains('{{KEY}}')}))}}catch [UnauthorizedAccessException]{}
}
