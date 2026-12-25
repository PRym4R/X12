function Initialize-X12Note([string]$Path) {
    if (Test-Path -LiteralPath $Path) {
        $stream = [IO.File]::OpenRead($Path)
        try {
            $magic = New-Object byte[] 8
            if ($stream.Length -ne 1048576 -or $stream.Read($magic,0,8) -ne 8 -or [Text.Encoding]::ASCII.GetString($magic) -cne 'X12NOTE1') {
                throw "Unrecognized note image at $Path"
            }
        } finally { $stream.Dispose() }
        return
    }
    $stream = [IO.File]::Open($Path,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write)
    try {
        $stream.SetLength(1048576)
        $stream.Write([Text.Encoding]::ASCII.GetBytes('X12NOTE1'),0,8)
    } finally { $stream.Dispose() }
}
