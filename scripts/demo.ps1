param(
    [switch]$Editor,
    [ValidateSet('800x600','1024x768','1280x1024')]
    [string]$Mode='1024x768',
    [string]$Qemu='qemu-system-x86_64.exe'
)
$ErrorActionPreference='Stop'
$dir=Join-Path $PSScriptRoot '../target/qemu'
if (!(Test-Path "$dir/kernel") -or !(Test-Path "$dir/initrd.gz")) {
    throw 'Build the Linux demo first. See tools/qemu/README.md.'
}
if ($Qemu -eq 'qemu-system-x86_64.exe' -and !(Get-Command $Qemu -ErrorAction SilentlyContinue)) {
    throw 'Install QEMU or supply -Qemu with its path.'
}
$vga=@{'800x600'='0x315';'1024x768'='0x318';'1280x1024'='0x31b'}[$Mode]
$argsList="-name X12 -accel tcg -cpu max -m 384 -smp 2 -vga std -nic none -no-reboot -kernel kernel -initrd initrd.gz -append `"console=ttyS0 quiet vt.global_cursor_default=0 vga=$vga panic=1`" -display sdl -serial file:interactive.log -monitor none"
if ($Editor) {
    . "$PSScriptRoot/note.ps1"
    $store = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../local-data'))
    [void][IO.Directory]::CreateDirectory($store)
    $disk = Join-Path $store 'note.img'
    Initialize-X12Note $disk
    $argsList=$argsList.Replace('panic=1','panic=1 x12editor=1').Replace('interactive.log','editor.log').Replace('-name X12 ','-name X12-Edit ')
    $argsList+=" -drive file=`"$disk`",format=raw,if=virtio,cache=writethrough"
}
Start-Process -FilePath $Qemu -WorkingDirectory $dir -ArgumentList $argsList -WindowStyle Normal


