# Runs only when no installation, registration, startup entry or running app exists.
$ErrorActionPreference='Stop'
. "$PSScriptRoot\window.ps1"
$dir=Join-Path $env:LOCALAPPDATA 'Programs\JACK'
$shortcut=Join-Path ([Environment]::GetFolderPath('Programs')) 'JACK.lnk'
$key='HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\JACK'
$taskName='JACK Update '+[Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$startup=(Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -ErrorAction SilentlyContinue).JACK
if((Test-Path $dir) -or (Test-Path $key) -or (Test-Path $shortcut) -or $startup -or (Get-ScheduledTask -TaskName $taskName -ErrorAction SilentlyContinue) -or (Get-Process JACK -ErrorAction SilentlyContinue)){
 throw 'Existing product or process detected. This test only runs on a fresh installation.'
}
$installer=Resolve-Path artifacts\JACK-1.0.0-x64-Setup.exe
$expected=(Get-FileHash target\release\JACK.exe).Hash
$p=Start-Process $installer -WindowStyle Hidden -ArgumentList '/S' -PassThru -Wait
if($p.ExitCode){throw "Installer exited $($p.ExitCode)"}
$exe=Join-Path $dir 'JACK.exe'
$uninstall=Join-Path $dir 'Uninstall.exe'
if((Get-ItemPropertyValue $key InstallLocation) -ne $dir -or (Get-ItemPropertyValue $key DisplayName) -cne 'JACK' -or (Get-FileHash $exe).Hash -ne $expected){
 throw 'Unexpected installation identity'
}
$app=$null
try {
 if(!(Test-Path $shortcut)){throw 'Shortcut missing'}
 $task=Get-ScheduledTask -TaskName $taskName
 if((Get-ItemPropertyValue $key UpdateTask) -ne $taskName -or
    !(Test-Path (Join-Path $dir 'Update-JACK.ps1')) -or
    $task.Principal.RunLevel -ne 'Limited' -or $task.Principal.LogonType -ne 'Interactive' -or
    $task.Actions.Execute -ne (Join-Path $dir 'JACKUpdate.exe') -or $task.Actions.Arguments -or
    !(Test-Path $task.Actions.Execute) -or
    !($task.Triggers | Where-Object { $_.Repetition.Interval -eq 'PT6H' }) -or
    !($task.Triggers | Where-Object { $_.Delay -eq 'PT1M' })){
  throw 'Per-user automatic update task missing or misconfigured'
 }
 $bytes=(Get-ChildItem -LiteralPath $dir -File|Measure-Object Length -Sum).Sum
 "Installed bytes $bytes. SHA256 $expected."
 $app=Start-Process $exe -WindowStyle Hidden -ArgumentList '--observe --tray' -PassThru
 Start-Sleep -Seconds 1
 if($app.HasExited -or !(Get-JackWindows -ProcessId $app.Id | Where-Object Class -eq JACK.Observe)){throw 'Tray startup failed'}
 $second=Start-Process $exe -WindowStyle Hidden -ArgumentList '--observe' -PassThru
 if(!$second.WaitForExit(3000)){throw 'Duplicate instance'}
 Start-Sleep -Milliseconds 1200
 $w=Get-JackWindows|Where-Object Class -eq 'Zed::Window'
 if(!$w.Visible -or $app.HasExited -or @(Get-Process JACK).Count -ne 1){throw 'Activation failed'}
 "Single instance and activation passed at $($w.DPI) DPI"
 if($w.Title -cne 'JACK' -or $app.ProcessName -cne 'JACK'){throw 'Incorrect app name'}
 # Reinstall over an active, read-only instance. Setup must wait for its exit.
 $again=Start-Process $installer -WindowStyle Hidden -ArgumentList '/S' -PassThru -Wait
 if($again.ExitCode -ne 0 -or !$app.HasExited -or $app.ExitCode -ne 0 -or (Get-FileHash $exe).Hash -ne $expected){
  throw 'Setup did not close JACK and finish the in-place installation'
 }
 'Reinstallation closed the running JACK instance normally'
}finally{
 if($app -and !$app.HasExited){
  Start-Process $exe -WindowStyle Hidden -ArgumentList '--observe --quit' -Wait
  if(!$app.WaitForExit(5000)){throw 'Quit failed'}
 }
 if((Get-ItemPropertyValue $key InstallLocation) -eq $dir -and (Get-FileHash $exe).Hash -eq $expected){
  Start-Process $uninstall -WindowStyle Hidden -ArgumentList '/S' -Wait
  for($i=0;$i -lt 50 -and (Test-Path $dir);$i++){Start-Sleep -Milliseconds 150}
  if((Test-Path $dir) -or (Test-Path $shortcut) -or (Test-Path $key)){throw 'Uninstall incomplete'}
  if(Get-ScheduledTask -TaskName $taskName -ErrorAction SilentlyContinue){throw 'Update task left behind'}
  'Uninstall and shortcut/registration cleanup passed'
 }
}
