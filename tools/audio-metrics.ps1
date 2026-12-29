# Report only. Does not open JACK or access system audio.
param(
    [Parameter(Mandatory)][string]$Path,
    [string]$Baseline
)
$ErrorActionPreference='Stop'
function Get-JackLatency([string]$File,[string]$Run) {
    $requests=@{}
    foreach($line in Get-Content -LiteralPath $File) {
        if($line -notmatch '^audio,(\d+),([a-z-]+),([a-z]+),(\d+)$'){continue}
        $id=$Matches[1]
        $stage=$Matches[3]
        $us=[long]$Matches[4]
        if(!$requests.ContainsKey($id)){$requests[$id]=@{Kind=$Matches[2]}}
        $item=$requests[$id]
        # The main view and panel can both draw the same snapshot.
        if(!$item.ContainsKey($stage) -or $us -lt $item[$stage]){$item[$stage]=$us}
    }
    if(!$requests.Count){throw "No per-request audio timings in $File"}
    foreach($group in $requests.Values | Group-Object { $_.Kind } | Sort-Object Name) {
        $processed=@($group.Group | Where-Object { $_.ContainsKey('start') })
        $merged=@($group.Group | Where-Object { $_.ContainsKey('merged') }).Count
        $errors=@($processed | Where-Object { $_.ContainsKey('failed') }).Count
        $success=@($processed | Where-Object { $_.ContainsKey('done') }).Count
        $complete=$errors+$success
        foreach($stage in 'queue','calls','verify','worker','firstFrame'){
            $values=@(foreach($r in $processed) {
                switch ($stage) {
                    'queue' { $r.start }
                    'calls' { if($r.ContainsKey('write')){$r.write-$r.start} }
                    'verify' { if($r.ContainsKey('readback') -and $r.ContainsKey('write')){$r.readback-$r.write} }
                    'worker' { if($r.ContainsKey('done')){$r.done} }
                    'firstFrame' { if($r.ContainsKey('ui') -and $r.ContainsKey('done')){$r.ui} }
                }
            })
            [array]::Sort($values)
            $n=$values.Count
            [pscustomobject]@{
                Run=$Run
                Kind=$group.Name
                Stage=$stage
                N=$n
                P50us=if($n){$values[[int][Math]::Ceiling($n*0.5)-1]}
                P95us=if($n){$values[[int][Math]::Ceiling($n*0.95)-1]}
                FailurePct=if($complete){[Math]::Round(100*$errors/$complete,2)}
                Merged=$merged
                Incomplete=$processed.Count-$complete
            }
        }
    }
}
if($Baseline){Get-JackLatency $Baseline 'before'}
Get-JackLatency $Path 'current'
