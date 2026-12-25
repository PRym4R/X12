param([string]$Qemu='qemu-system-x86_64.exe')
$ErrorActionPreference='Stop'
$dir=(Resolve-Path "$PSScriptRoot/../target/qemu").Path
$serial="edit-$([guid]::NewGuid()).log"
$log=Join-Path $dir $serial
$start=New-Object System.Diagnostics.ProcessStartInfo
$start.FileName=$Qemu
$start.WorkingDirectory=$dir
$start.UseShellExecute=$false
$start.CreateNoWindow=$true
$start.RedirectStandardInput=$true
$start.RedirectStandardOutput=$true
$start.Arguments="-display none -monitor stdio -serial file:$serial -accel tcg -cpu max -m 384 -smp 2 -nic none -vga std -no-reboot -kernel kernel -initrd initrd.gz -append `"console=ttyS0 quiet vt.global_cursor_default=0 vga=0x318 panic=1 x12editor=1`""
function Wait-X12Log([string]$Message){
    $deadline=[DateTime]::UtcNow.AddSeconds(15)
    while ([DateTime]::UtcNow -lt $deadline -and !$vm.HasExited){
        if ((Test-Path $log) -and (Select-String -Path $log -SimpleMatch $Message -Quiet)){return}
        Start-Sleep -Milliseconds 100
    }
    Get-Content $log
    throw "Timed out waiting for $Message"
}
function Send-X12Input([string]$Command){
    $vm.StandardInput.WriteLine($Command)
    $vm.StandardInput.Flush()
    Start-Sleep -Milliseconds 250
}
. "$PSScriptRoot/../scripts/note.ps1"
$name="editor-test-$([guid]::NewGuid()).img"
$disk=Join-Path $dir $name
Initialize-X12Note $disk
$start.Arguments+=" -drive file=$name,format=raw,if=virtio,cache=writethrough"
function Invoke-EditorBoot([bool]$first){
    $vm=[Diagnostics.Process]::Start($start)
    $vm.BeginOutputReadLine()
    try {
        if($first){
            Wait-X12Log 'Editor ready, bytes=0'
            foreach($key in 'shift-x','1','3','left','2','delete','end','ret','f6','shift-g','h','b','d','t','n','shift-1','ctrl-s'){
                Send-X12Input "sendkey $key"
            }
            Wait-X12Log 'Note saved, bytes=17'
            Send-X12Input 'screendump editor-preview.ppm'
            # Select X12 on the first line, then paste below the Russian line.
            Send-X12Input 'mouse_move -100 -50'
            Send-X12Input 'mouse_move -100 -50'
            Send-X12Input 'mouse_move -72 -20'
            Send-X12Input 'mouse_button 1'
            Send-X12Input 'mouse_move 24 0'
            Send-X12Input 'mouse_button 0'
            Send-X12Input 'screendump editor-selected.ppm'
            foreach($key in 'ctrl-c','ctrl-end','ret','ctrl-v','ctrl-z','ctrl-y','ctrl-s'){
                Send-X12Input "sendkey $key"
            }
            Wait-X12Log 'Note saved, bytes=21'
        } else {
            Wait-X12Log 'Editor ready, bytes=21'
            foreach($key in 'ctrl-a','ctrl-x','ctrl-v','shift-home','delete','backspace','backspace','ctrl-s'){
                Send-X12Input "sendkey $key"
            }
            Wait-X12Log 'Note saved, bytes=16'
        }
        Send-X12Input 'quit'
        if(!$vm.WaitForExit(5000)){throw 'QEMU exit timeout'}
    } finally {
        if(!$vm.HasExited){$vm.Kill();$vm.WaitForExit()}
        $vm.Dispose()
    }
}
try {
    Invoke-EditorBoot $true
    $expected="X12`n"+(-join ([char[]](1055,1088,1080,1074,1077,1090)))
    $bytes=[IO.File]::ReadAllBytes($disk)
    if([Text.Encoding]::UTF8.GetString($bytes,69644,17) -cne ($expected+'!')){throw 'First save mismatch'}
    if([Text.Encoding]::UTF8.GetString($bytes,4108,21) -cne ($expected+"!`nX12")){throw 'Clipboard or redo mismatch'}
    Invoke-EditorBoot $false
    $bytes=[IO.File]::ReadAllBytes($disk)
    if([Text.Encoding]::UTF8.GetString($bytes,69644,16) -cne $expected){throw 'Second save mismatch'}
    $file="$disk.txt"
    & "$PSScriptRoot/../scripts/export-note.ps1" -Image $disk -Output $file
    if ([IO.File]::ReadAllText($file) -cne $expected) {throw "Export mismatch"}
    Remove-Item -LiteralPath $file
    Write-Output 'PASS: mouse and keyboard selection, clipboard, undo, redo, UTF-8 save, reload and export'
} finally {
    Remove-Item -LiteralPath $disk
}




