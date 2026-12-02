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
$folder = & $apex_bin data-dir
if ($LASTEXITCODE -ne 0 -or $folder -isnot [string] -or $folder -notmatch '^[A-Za-z]:\\[^\p{Cc}"]*$') {
    throw 'Deck could not resolve the saved host data folder.'
}
if ($apex_expected_id) {
    $id = Get-Content -Raw -LiteralPath (Join-Path $folder 'host-id') -ErrorAction SilentlyContinue
    if (!$id -or $id.Trim() -cne $apex_expected_id) { throw 'The remote data folder does not match the saved Deck host identity.' }
}
if (Test-DeckEndpoint) { exit 0 }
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
function Test-DesktopTaskAction($task) {
    if ($task.Actions.Count -ne 1 -or $task.Principal.LogonType -ne 'Interactive') { return $false }
    $action = $task.Actions[0]
    $system = Join-Path $env:SystemRoot 'System32'
    if ([Environment]::ExpandEnvironmentVariables($action.Execute) -ine (Join-Path $system 'conhost.exe')) { return $false }
    $serve = '"' + $apex_bin + '" serve'
    if ($action.Arguments -ceq "--headless $serve" -or
        $action.Arguments -ceq ('--headless "' + $apex_bin + '" ' + $arguments)) { return $true }

    $launcherPrefix = '--headless "' + (Join-Path $system 'cmd.exe') + '" /d /c "'
    if (!$action.Arguments.StartsWith($launcherPrefix, [StringComparison]::OrdinalIgnoreCase) -or
        !$action.Arguments.EndsWith('"')) { return $false }
    $launcher = $action.Arguments.Substring($launcherPrefix.Length, $action.Arguments.Length - $launcherPrefix.Length - 1)
    if ($launcher -notmatch '^[A-Za-z]:\\[^%\p{Cc}&<>()@^|!"]+$' -or
        (Split-Path -Leaf $launcher) -ine $apex_windows_launcher) { return $false }
    $item = Get-Item -LiteralPath $launcher -ErrorAction SilentlyContinue
    if (!$item -or $item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -or $item.Length -gt 16384) { return $false }
    $launcherSource = (Get-Content -Raw -Encoding UTF8 -LiteralPath $launcher).Replace([string][char]13, '')
    $serve = '"' + $apex_bin.Replace('%', '%%') + '" serve'
    $explicitServe = $serve + ' --data-dir "' + $folder.Replace('%', '%%') + '"'
    $prefix = "@echo off" + [char]10
    if ($apex_bin -match '[^\x00-\x7f]') { $prefix += "chcp 65001 >nul" + [char]10 }
    $suffix = ' >>"%~dp0apex-daemon.log" 2>&1' + [char]10
    $explicitPrefix = "@echo off" + [char]10
    if (($apex_bin + $folder) -match '[^\x00-\x7f]') { $explicitPrefix += "chcp 65001 >nul" + [char]10 }
    return ($launcherSource -ceq ($prefix + $serve + $suffix) -or
        $launcherSource -ceq ($explicitPrefix + $explicitServe + $suffix))
}
try {
    $task = Get-ScheduledTask -TaskPath '\' -TaskName $apex_task -ErrorAction SilentlyContinue
    $programFiles = if ($env:ProgramW6432) { $env:ProgramW6432 } else { $env:ProgramFiles }
    $installed = Join-Path $programFiles "$apex_product\resources\bin\$apex_windows_name"
    if ($task -and ($apex_bin -ine $installed -or !(Test-TaskOwner $task) -or $task.Principal.RunLevel -ne 'Limited')) {
        throw 'The installed Deck task does not match this account, installation, or privilege level.'
    }
    if ($task -and !(Test-DesktopTaskAction $task)) {
        throw 'The installed Deck task uses a different daemon command or store.'
    }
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
        if (!(Test-TaskOwner $task) -or $task.Principal.RunLevel -ne 'Limited' -or
            $task.Principal.LogonType -ne 'S4U' -or $task.Actions.Count -ne 1 -or
            $task.Actions[0].Execute -ine $apex_bin -or $task.Actions[0].Arguments -cne $arguments) {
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
