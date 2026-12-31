$ErrorActionPreference='Stop'
$keys="$data\ssh\administrators_authorized_keys"
if(Test-Path $keys){[IO.File]::WriteAllLines($keys,[string[]]@([IO.File]::ReadAllLines($keys)|Where-Object{-not $_.Contains('{{KEY}}')}))}
