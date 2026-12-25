param(
    [string]$Image = (Join-Path $PSScriptRoot '../local-data/note.img'),
    [string]$Output = (Join-Path $PSScriptRoot '../local-data/note.txt')
)
$ErrorActionPreference='Stop'
$bytes=[IO.File]::ReadAllBytes($Image)
if ($bytes.Length -ne 1048576 -or [Text.Encoding]::ASCII.GetString($bytes,0,8) -cne 'X12NOTE1') {
    throw 'Expected an X12 note image'
}
$best=0
$utf8=New-Object System.Text.UTF8Encoding($false,$true)
foreach ($i in 0,1) {
    $at=4096+$i*65536
    $generation=[BitConverter]::ToUInt64($bytes,$at)
    $length=[BitConverter]::ToUInt32($bytes,$at+8)
    if ($generation -le $best -or $generation%2 -ne $i -or $length -gt 60000) {continue}
    try { $value=$utf8.GetString($bytes,$at+12,$length) } catch {continue}
    $text=$value
    $best=$generation
}
if (!$best) {throw 'No saved note found'}
$file=[IO.File]::Open($Output,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write)
try {
    $data=$utf8.GetBytes($text)
    $file.Write($data,0,$data.Length)
} finally { $file.Dispose() }
Write-Output "Saved $Output"
