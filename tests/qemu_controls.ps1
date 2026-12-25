param([string]$Qemu='qemu-system-x86_64.exe')
$ErrorActionPreference='Stop'
$dir=(Resolve-Path "$PSScriptRoot/../target/qemu").Path
$serial="controls-$([guid]::NewGuid()).log"
$log=Join-Path $dir $serial
$start=New-Object System.Diagnostics.ProcessStartInfo
$start.FileName=$Qemu
$start.WorkingDirectory=$dir
$start.UseShellExecute=$false
$start.CreateNoWindow=$true
$start.RedirectStandardInput=$true
$start.RedirectStandardOutput=$true
$start.Arguments="-display none -monitor stdio -serial file:$serial -accel tcg -cpu max -m 384 -smp 2 -nic none -vga std -no-reboot -kernel kernel -initrd initrd.gz -append `"console=ttyS0 quiet vt.global_cursor_default=0 vga=0x318 panic=1`""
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
$vm=[Diagnostics.Process]::Start($start)
$vm.BeginOutputReadLine()
try {
    Wait-X12Log 'X12 ready'
    # Start at (320,200). Exercise the three controls on the X12 panel.
    Send-X12Input 'mouse_move 72 8'
    Send-X12Input 'mouse_button 1'
    Send-X12Input 'mouse_button 0'
    Wait-X12Log 'Panel 3 resized 640x400'
    for($i=0;$i -lt 4;$i++){Send-X12Input 'mouse_move -87 -49'}
    Send-X12Input 'mouse_button 1'
    Send-X12Input 'mouse_button 0'
    Wait-X12Log 'Panel 3 resized 244x164'
    for($i=0;$i -lt 4;$i++){Send-X12Input 'mouse_move 83 49'}
    Send-X12Input 'mouse_button 1'
    Send-X12Input 'mouse_button 0'
    Send-X12Input 'sendkey spc'
    Send-X12Input 'sendkey f9'
    Send-X12Input 'sendkey spc'
    Wait-X12Log 'Panel 3 theme 1'
    Send-X12Input 'mouse_move -16 0'
    Send-X12Input 'mouse_button 1'
    Send-X12Input 'mouse_button 0'
    Wait-X12Log 'Panel 3 closed'
    Send-X12Input 'mouse_button 1'
    Send-X12Input 'mouse_button 0'
    Wait-X12Log 'Panel 2 received click'
    $events=@(Get-Content $log | Where-Object {$_ -like '*received*'})
    if (($events -join ',') -ne 'Panel 3 received space,Panel 2 received click'){throw "Unexpected events $events"}
    Write-Output 'PASS: maximize, restore, minimize, F9, close and click through vacated space'
} finally {
    if(!$vm.HasExited){$vm.Kill();$vm.WaitForExit()}
    $vm.Dispose()
}





