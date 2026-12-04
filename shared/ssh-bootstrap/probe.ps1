$ErrorActionPreference = 'Stop'
if ([Environment]::OSVersion.Platform -ne 'Win32NT') { exit 1 }
$arch = $env:PROCESSOR_ARCHITEW6432
if (!$arch) { $arch = $env:PROCESSOR_ARCHITECTURE }
$bin = ''
if ($apex_command -eq $apex_default) {
    $programFiles = if ($env:ProgramW6432) { $env:ProgramW6432 } else { $env:ProgramFiles }
    $app = Join-Path $programFiles $apex_product
    $installed = Join-Path $app "resources\bin\$apex_windows_name"
    $authority = Join-Path $env:ProgramData "$apex_product Provenance"
    if (Test-Path -LiteralPath $installed -PathType Leaf) { $bin = $installed }
    elseif ((Test-Path -LiteralPath $app) -or (Test-Path -LiteralPath $authority)) {
        throw 'Repair the installed Deck authority on this PC, then check the connection again.'
    } else {
        $standalone = "$HOME\.local\bin\$apex_windows_name"
        if (Test-Path -LiteralPath $standalone -PathType Leaf) { $bin = $standalone }
    }
}
if (!$bin) {
    $resolved = Get-Command -Name $apex_command -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($resolved) { $bin = $resolved.Source }
}
$report = [Text.Encoding]::UTF8.GetBytes("os=Windows`narch=$arch`nhome=$HOME`nbin=$bin`n")
$out = [Console]::OpenStandardOutput()
$out.Write($report, 0, $report.Length)
$out.Flush()
