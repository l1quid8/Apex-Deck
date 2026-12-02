$ErrorActionPreference = 'Stop'
$endpoint = & $apex_bin endpoint
if ($LASTEXITCODE -ne 0 -or $endpoint -notmatch '^\\\\\.\\pipe\\(.+)$') { throw 'Deck did not report a Windows daemon endpoint.' }
$pipeName = $Matches[1]
function Test-DeckEndpoint {
    $pipe = [IO.Pipes.NamedPipeClientStream]::new('.', $pipeName)
    try { $pipe.Connect(100); return $true }
    catch [TimeoutException] { return $false }
    finally { $pipe.Dispose() }
}
if (Test-DeckEndpoint) { exit 0 }
$folder = & $apex_bin data-dir
if ($LASTEXITCODE -ne 0) { throw 'Deck could not resolve the saved host data folder.' }
if ($apex_expected_id) {
    $id = Get-Content -Raw -LiteralPath (Join-Path $folder 'host-id') -ErrorAction SilentlyContinue
    if (!$id -or $id.Trim() -cne $apex_expected_id) { throw 'The remote data folder does not match the saved Deck host identity.' }
}
$user = [Security.Principal.WindowsIdentity]::GetCurrent()
$name = "$apex_task-SSH-$($user.User.Value)"
$arguments = 'serve --data-dir "' + $folder + '"'
function Test-TaskOwner($task) {
    $owner = $task.Principal.UserId
    if ($owner -eq $user.User.Value) { return $true }
    if (!$owner) { return $false }
    try { return [Security.Principal.NTAccount]::new($owner).Translate([Security.Principal.SecurityIdentifier]).Value -eq $user.User.Value }
    catch { return $false }
}
try {
    $task = Get-ScheduledTask -TaskPath '\' -TaskName $apex_task -ErrorAction SilentlyContinue
    if (!$apex_product) { $apex_product = if ($apex_task -match 'Nightly') { 'Apex Deck Nightly' } else { 'Apex Deck' } }
    $installed = Join-Path $env:ProgramFiles "$apex_product\resources\bin\apex-daemon.exe"
    if ($task -and ($apex_bin -ine $installed -or !(Test-TaskOwner $task))) { $task = $null }
    if (!$task) {
        $task = Get-ScheduledTask -TaskPath '\' -TaskName $name -ErrorAction SilentlyContinue
        if (!$task) {
            $action = New-ScheduledTaskAction -Execute $apex_bin -Argument $arguments
            # Run outside OpenSSH's process lifetime, as the same account. A
            # saved connection can start it again after reboot.
            $principal = New-ScheduledTaskPrincipal -UserId $user.User.Value -LogonType S4U -RunLevel Limited
            $settings = New-ScheduledTaskSettingsSet -ExecutionTimeLimit ([TimeSpan]::Zero) -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries
            try {
                $task = Register-ScheduledTask -TaskPath '\' -TaskName $name -Action $action -Principal $principal -Settings $settings
            } catch {
                $task = Get-ScheduledTask -TaskPath '\' -TaskName $name -ErrorAction SilentlyContinue
                if (!$task) { throw }
            }
        }
        if (!(Test-TaskOwner $task) -or $task.Actions.Count -ne 1 -or $task.Actions[0].Execute -ine $apex_bin -or $task.Actions[0].Arguments -cne $arguments) {
            throw 'The existing Deck SSH task uses a different daemon command or store.'
        }
    }
    Start-ScheduledTask -InputObject $task
} catch {
    throw "Windows could not start Deck as this SSH account. Start Deck there under the same account and retry. $($_.Exception.Message)"
}
for ($i = 0; $i -lt 50; $i++) {
    if (Test-DeckEndpoint) { exit 0 }
    Start-Sleep -Milliseconds 200
}
throw 'The Deck daemon did not answer on its named pipe. Check Task Scheduler on the host.'
