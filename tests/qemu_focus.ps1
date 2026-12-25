param([string]$Qemu='qemu-system-x86_64.exe')
$ErrorActionPreference='Stop'
$dir=(Resolve-Path "$PSScriptRoot/../target/qemu").Path
$serial="focus-$([guid]::NewGuid()).log"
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
function Wait-X12Color([byte[]]$Rgb){
    # Look for a horizontal run in QEMU's actual RGB24 scanout.
    $encoding = [Text.Encoding]::GetEncoding(28591)
    $run = $encoding.GetString($Rgb) * 12
    for ($i=0; $i -lt 12; $i++){
        $name = "$serial-$i.ppm"
        $file = Join-Path $dir $name
        Send-X12Input "screendump $name"
        if (Test-Path $file){
            $pixels = $encoding.GetString([IO.File]::ReadAllBytes($file))
            Remove-Item -LiteralPath $file
            if ($pixels.Contains($run)){return}
        }
    }
    throw "Missing panel color $Rgb in scanout"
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
    Wait-X12Log 'Panel 2 synced over Unix socket'
    Wait-X12Log 'Panel 3 synced over Unix socket'
    Send-X12Input 'sendkey spc'
    foreach($panel in 3,2){
        if($panel -eq 3){Send-X12Input 'mouse_move 100 70'}
        else {Send-X12Input 'mouse_move -100 -70'}
        Send-X12Input 'mouse_button 1'
        Send-X12Input 'mouse_button 0'
        Wait-X12Log "Panel $panel theme 1"
        if ($panel -eq 3){Wait-X12Color @(0xa3,0x3b,0x54)}
        Send-X12Input 'sendkey spc'
        Wait-X12Log "Panel $panel theme 0"
        if ($panel -eq 3){Wait-X12Color @(0x14,0x78,0x6e)}
    }
    for($i=0;$i -lt 3;$i++){Send-X12Input 'mouse_move -110 -80'}
    Send-X12Input 'mouse_button 1'
    Send-X12Input 'mouse_button 0'
    Send-X12Input 'sendkey spc'
    Start-Sleep -Milliseconds 400
    $events=(Get-Content $log | Where-Object {$_ -like '*received*'}) -join ','
    if ($events -ne 'Panel 3 received click,Panel 3 received space,Panel 2 received click,Panel 2 received space'){throw "Unexpected events $events"}
    Write-Output 'PASS: two clients, focus transfer, Space routing, background blur'
    Send-X12Input 'sendkey f2'
    Wait-X12Log 'WM dock'
    Send-X12Input 'mouse_move 100 45'
    Send-X12Input 'mouse_button 1'
    Send-X12Input 'mouse_button 0'
    Send-X12Input 'sendkey f2'
    Wait-X12Log 'WM builtin'
    # The landscape now covers a point that used to be background.
    Send-X12Input 'mouse_move -90 40'
    Send-X12Input 'mouse_button 1'
    Send-X12Input 'mouse_button 0'
    Start-Sleep -Milliseconds 400
    $clicks=@(Get-Content $log | Where-Object {$_ -eq 'Panel 2 received click'})
    if ($clicks.Count -ne 2) {Get-Content $log; throw 'Docked panel did not receive click'}
    Send-X12Input 'sendkey f3'
    Wait-X12Log 'Panel 2 resized 400x268'
    Send-X12Input 'sendkey f4'
    Wait-X12Log 'Panel 2 resized 432x288'
    Write-Output 'PASS: shrink and grow through client redraw'
    Write-Output 'PASS: external WM docking and live return to built-in policy'
    # Cursor starts at (10,85), docked frame ends at (432,324).
    for($i=0;$i -lt 4;$i++){Send-X12Input 'mouse_move 100 55'}
    Send-X12Input 'mouse_move 16 13'
    Send-X12Input 'mouse_button 1'
    Send-X12Input 'mouse_move -30 -12'
    Send-X12Input 'sendkey esc'
    Send-X12Input 'mouse_button 0'
    Send-X12Input 'mouse_move 30 12'
    Send-X12Input 'mouse_button 1'
    Send-X12Input 'mouse_move -40 -20'
    if (@(Get-Content $log | Where-Object {$_ -match 'resized'}).Count -ne 2){throw 'Resize sent before release'}
    Send-X12Input 'mouse_button 0'
    Wait-X12Log 'Panel 2 resized 392x268'
    Write-Output 'PASS: mouse resize, Escape cancellation and commit on release'
    # From (386,298) reach the left swatch at the default placement.
    Send-X12Input 'sendkey f5'
    Wait-X12Log 'Panel 2 picker open'
    Send-X12Input 'mouse_move -96 -114'
    Send-X12Input 'mouse_move -10 -114'
    Send-X12Input 'mouse_button 1'
    Send-X12Input 'mouse_button 0'
    Wait-X12Log 'Panel 2 swatch 0'
    Send-X12Input 'sendkey f5'
    Wait-X12Log 'Panel 2 picker closed'
    # Focus the landscape again and reopen with DockWM active.
    Send-X12Input 'mouse_button 1'
    Send-X12Input 'mouse_button 0'
    Send-X12Input 'sendkey f2'
    Send-X12Input 'sendkey f5'
    for($i=0;$i -lt 3;$i++){Send-X12Input 'mouse_move 100 0'}
    Send-X12Input 'mouse_button 1'
    Send-X12Input 'mouse_button 0'
    Wait-X12Log 'Panel 2 swatch 1'
    Write-Output 'PASS: F5 creation, default and XWM2 placement, both swatches'
} finally {
    if(!$vm.HasExited){$vm.Kill();$vm.WaitForExit()}
    $vm.Dispose()
}




