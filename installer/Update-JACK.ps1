# Runs in the installing user's session, never as SYSTEM.
[CmdletBinding()]
param([Parameter(Mandatory)][ValidateSet('Register','Remove','Run')][string]$Action)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$install = $PSScriptRoot
$desktop = Join-Path $install 'JACK.exe'
$registry = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\JACK'
$user = [Security.Principal.WindowsIdentity]::GetCurrent()
if ($user.IsSystem) { throw 'JACK requires a user installation.' }
$sid = $user.User.Value
$name = "JACK Update $sid"
if ((Get-Item -LiteralPath $registry).GetValue('InstallLocation') -ne $install) {
    throw 'JACK installation directory changed.'
}

if ($Action -ne 'Run') {
    $scheduler = New-Object -ComObject Schedule.Service
    $scheduler.Connect()
    $folder = $scheduler.GetFolder('\')
    if ($Action -eq 'Remove') {
        try { $task = $folder.GetTask($name) }
        catch [IO.FileNotFoundException] { exit 0 }
        $task.Enabled = $false
        try {
            if ($task.GetInstances(0).Count) { throw 'An update is still in progress.' }
            $folder.DeleteTask($name, 0)
        } catch {
            $task.Enabled = $true
            throw
        }
        exit 0
    }

    $definition = $scheduler.NewTask(0)
    $definition.Principal.UserId = $sid
    $definition.Principal.LogonType = 3 # Interactive token
    $definition.Principal.RunLevel = 0
    $definition.Settings.DisallowStartIfOnBatteries = $false
    $definition.Settings.StopIfGoingOnBatteries = $false
    $definition.Settings.StartWhenAvailable = $true
    $definition.Settings.MultipleInstances = 2 # Ignore parallel requests
    $definition.Settings.ExecutionTimeLimit = 'PT10M'
    $logon = $definition.Triggers.Create(9)
    $logon.UserId = $sid
    $logon.Delay = 'PT1M'
    $periodic = $definition.Triggers.Create(1)
    $periodic.StartBoundary = (Get-Date).AddMinutes(1).ToString('s')
    $periodic.Repetition.Interval = 'PT6H'
    $exec = $definition.Actions.Create(0)
    $exec.Path = Join-Path $install 'JACKUpdate.exe'
    $exec.WorkingDirectory = $install
    $null = $folder.RegisterTaskDefinition($name, $definition, 6, $sid, $null, 3, $null)
    Set-ItemProperty -LiteralPath $registry -Name UpdateTask -Value $name
    exit 0
}

$run = [Guid]::NewGuid().ToString('N')
$staged = Join-Path $install "update-$run.exe"
function Set-UpdateStatus([string]$Phase) {
    Set-ItemProperty -LiteralPath $registry -Name UpdateStatus -Value ($run + ':' + $Phase)
}

$lock = $null
$restart = $false
try {
    Set-UpdateStatus 'checking'
    $check = Start-Process -FilePath $desktop -ArgumentList "--stage-update $run" -WindowStyle Hidden -Wait -PassThru
    if ($check.ExitCode -eq 2) {
        Set-UpdateStatus 'latest'
        exit 0
    }
    if ($check.ExitCode -ne 0) { throw 'Could not download and verify the JACK release.' }
    # Keep the verified file read-only from the digest check through setup.
    $lock = [IO.File]::Open($staged, 'Open', 'Read', 'Read')
    $sha = [Security.Cryptography.SHA256]::Create()
    try { $digest = [Convert]::ToBase64String($sha.ComputeHash($lock)) }
    finally { $sha.Dispose() }
    $key = Get-Item -LiteralPath $registry
    if ($digest -cne $key.GetValue('UpdateHash') -or $key.GetValue('InstallLocation') -ne $install) {
        throw 'Staged installer or installation path changed.'
    }
    $version = $key.GetValue('UpdateVersion')
    $processes = @(Get-CimInstance Win32_Process -Filter "Name='JACK.exe'" | Where-Object {
        $_.ExecutablePath -eq $desktop
    })
    $session = [Diagnostics.Process]::GetCurrentProcess().SessionId
    if ($processes | Where-Object { $_.SessionId -ne $session -or $_.CommandLine -match '--(observe|demo)\b' }) {
        throw 'Another JACK session is active.'
    }
    $restart = $processes.Count -gt 0
    Set-UpdateStatus 'installing'
    # The installed tray observes this run ID and exits after saving settings.
    foreach ($process in $processes) {
        $active = Get-Process -Id $process.ProcessId -ErrorAction SilentlyContinue
        if ($active -and !$active.WaitForExit(10000)) { throw 'JACK did not exit.' }
    }
    $setup = Start-Process -FilePath $staged -ArgumentList ('/S /JACK-AUTOUPDATE /D=' + $install) -WindowStyle Hidden -Wait -PassThru
    if ($setup.ExitCode -ne 0 -or (Get-Item -LiteralPath $registry).GetValue('DisplayVersion') -ne $version) {
        throw 'JACK installation failed.'
    }
    Set-ItemProperty -LiteralPath $registry -Name CompletedVersion -Value $version
    Set-UpdateStatus 'installed'
} catch {
    Set-UpdateStatus 'failed'
    throw
} finally {
    if ($lock) { $lock.Dispose() }
    Remove-Item -LiteralPath $staged -Force -ErrorAction SilentlyContinue
    if ($restart -and !(Get-Process JACK -ErrorAction SilentlyContinue | Where-Object Path -eq $desktop)) {
        Start-Process -FilePath $desktop -ArgumentList '--tray' -WindowStyle Hidden
    }
}
