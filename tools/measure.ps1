param([switch]$PanelOnly, [switch]$IncludePanel)
$ErrorActionPreference='Stop'
. tools/window.ps1
if(Get-JackWindows | Where-Object Class -eq 'JACK.Observe'){throw 'Observer already running'}
$metrics="$pwd\artifacts\panel-$([DateTime]::Now.Ticks).csv"
$exe="$pwd\target\release\JACK.exe"
$previousMetrics=$env:JACK_METRICS
try {
 $env:JACK_METRICS=$metrics
 $p=Start-Process $exe -WindowStyle Hidden -ArgumentList '--observe --tray' -PassThru -RedirectStandardError artifacts/measure.log
} finally {
 $env:JACK_METRICS=$previousMetrics
}
function Read-Usage($stage){
 $p.Refresh()
 if($p.HasExited){throw 'Observer stopped. Discarding incomplete samples.'}
 if($p.WorkingSet64 -le 0 -or $p.PrivateMemorySize64 -le 0){throw 'Invalid memory counters. Discarding incomplete samples.'}
 [pscustomobject]@{stage=$stage;cpu=$p.CPU;wsMB=$p.WorkingSet64/1MB;privateMB=$p.PrivateMemorySize64/1MB;handles=$p.HandleCount;gdi=[JWin]::GetGuiResources($p.Handle,0);user=[JWin]::GetGuiResources($p.Handle,1)}
}
try{
 Start-Sleep -Seconds 2
 $w=Get-JackWindows -ProcessId $p.Id|Where-Object Class -eq JACK.Observe
 if(!$w){throw 'Tray missing'}
 if(!$PanelOnly){
 $start=Read-Usage start
 $timer=[Diagnostics.Stopwatch]::StartNew()
 $samples=1..60|ForEach-Object {Start-Sleep -Milliseconds ([math]::Max(1,1000*$_-$timer.ElapsedMilliseconds));Read-Usage $_}
 $timer.Stop()
 $samples|Export-Csv artifacts/idle.csv
 $stats=[pscustomobject]@{elapsed=$timer.Elapsed.TotalSeconds;cpuPercent=($samples[-1].cpu-$start.cpu)*100/$timer.Elapsed.TotalSeconds/[Environment]::ProcessorCount;avgWS=($samples|Measure-Object wsMB -Average).Average;avgPrivate=($samples|Measure-Object privateMB -Average).Average}
 $stats|ConvertTo-Json |Set-Content artifacts/idle.json
 }
 if(!$PanelOnly -and !$IncludePanel){$stats;return}
 $trace=foreach($n in 0..9){
 if($p.HasExited){throw 'Observer stopped'}
 [void][JWin]::PostMessage($w.H,0x8017,1,0)
 # Sample after the first frame, before unrelated foreground activity dismisses the popup.
 $deadline=[DateTime]::UtcNow.AddSeconds(3)
 do {
  Start-Sleep -Milliseconds 25
  $rendered=if(Test-Path $metrics){@(Get-Content $metrics).Count}else{0}
 }while($rendered -le $n -and [DateTime]::UtcNow -lt $deadline)
 if($rendered -le $n){throw "first frame missing $n"}

 $open=Get-JackWindows -ProcessId $p.Id|Where-Object {$_.Class -eq 'Zed::Window' -and $_.Visible}
 if($open){
 Read-Usage "open-$n"
 [void][JWin]::PostMessage($w.H,0x8017,1,0)
 }else{ Read-Usage "dismissed-$n" }
 Start-Sleep -Milliseconds 340
 if(Get-JackWindows -ProcessId $p.Id|Where-Object {$_.Class -eq 'Zed::Window' -and $_.Visible}){throw "did not close $n"}
 Read-Usage "close-$n"
 if($n -eq 9){Start-Sleep -Seconds 4; Read-Usage 'released'}
 }
 $trace|Export-Csv artifacts/usage.csv
 $stats
 Get-Content $metrics
}finally{
 if(!$p.HasExited -and $w){[void][JWin]::PostMessage($w.H,0x10,0,0); $p.WaitForExit(4000)}
}
