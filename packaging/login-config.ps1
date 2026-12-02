param(
    [ValidateSet('initialize','enable','disable','uninstall')][string]$Operation,
    [string]$Endpoint, [ValidateSet('1','2','3')][string]$Mode, [string]$PeerHex
)
$ErrorActionPreference = 'Stop'
$receiver = Join-Path $PSScriptRoot 'LoginReceiver.exe'
$private = Join-Path $PSScriptRoot 'private'
$pin = Join-Path $private 'peer.der'
$state = Join-Path $PSScriptRoot 'enabled.txt'
$task = 'TideDesk Keyboard Share - sign-in receiver'
$agent = 'TideDesk Keyboard Share - desktop input'
if ($Operation -eq 'initialize') {
    New-Item -ItemType Directory -Force -Path $private | Out-Null
    & "$([Environment]::SystemDirectory)\icacls.exe" $private /inheritance:r /grant:r '*S-1-5-18:(OI)(CI)F' '*S-1-5-32-544:(OI)(CI)F' | Out-Null
    if ($LASTEXITCODE) { throw 'Cannot protect the machine identity' }
    & $receiver init-key
    if ($LASTEXITCODE) { throw 'Cannot initialize receiver identity' }
    exit 0
}
function Stop-Receiver {
    foreach ($name in @($task,$agent)) {
        if (Get-ScheduledTask -TaskName $name -ErrorAction SilentlyContinue) {
            Disable-ScheduledTask -TaskName $name | Out-Null
            Stop-ScheduledTask -TaskName $name
            Unregister-ScheduledTask -TaskName $name -Confirm:$false
        }
    }
    foreach ($path in @($state,$pin,(Join-Path $private 'host-address'))) {
        if (Test-Path -LiteralPath $path) { Remove-Item -LiteralPath $path }
    }
}
if ($Operation -in 'disable','uninstall') {
    Stop-Receiver
    if ($Operation -eq 'uninstall') {
        foreach ($path in @((Join-Path $private 'identity.bin'),(Join-Path $PSScriptRoot 'broker.der'))) {
            if (Test-Path -LiteralPath $path) { Remove-Item -LiteralPath $path }
        }
    }
    exit 0
}
if ($PeerHex -notmatch '\A(?:[0-9a-fA-F]{2}){1,4096}\z') { throw 'Invalid host authorization' }
# A newer pairing replaces the saved authorization.
if (Test-Path -LiteralPath $state) { Stop-Receiver }
$bytes = [byte[]]::new($PeerHex.Length/2)
for ($i=0; $i -lt $bytes.Length; $i++) { $bytes[$i]=[Convert]::ToByte($PeerHex.Substring(2*$i,2),16) }
$cert = [Security.Cryptography.X509Certificates.X509Certificate2]::new($bytes)
$sha = [Security.Cryptography.SHA256]::Create()
$fingerprint = [BitConverter]::ToString($sha.ComputeHash($cert.RawData)).Replace('-','')
try {
    [IO.File]::WriteAllBytes($pin,$bytes)
    $settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -StartWhenAvailable -RestartCount 999 -RestartInterval (New-TimeSpan -Minutes 1) -ExecutionTimeLimit ([TimeSpan]::Zero)
    $users = New-ScheduledTaskPrincipal -GroupId 'S-1-5-32-545' -RunLevel Limited
    Register-ScheduledTask -TaskName $agent -Action (New-ScheduledTaskAction -Execute $receiver -Argument desktop) -Trigger (New-ScheduledTaskTrigger -AtLogOn) -Principal $users -Settings $settings -Force | Out-Null
    Register-ScheduledTask -TaskName $task -Action (New-ScheduledTaskAction -Execute $receiver -Argument authorized) -Trigger (New-ScheduledTaskTrigger -AtStartup) -User SYSTEM -Settings $settings -Force | Out-Null
    [IO.File]::WriteAllText($state,"$Endpoint $Mode $fingerprint")
    Start-ScheduledTask -TaskName $agent
    Start-ScheduledTask -TaskName $task
} catch { Stop-Receiver; throw }
