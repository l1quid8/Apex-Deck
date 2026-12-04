$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
function Test-DeckBinary($file) {
    $item = Get-Item -LiteralPath $file
    if ($item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -or $item.Length -ne [long]$apex_size) {
        throw 'Download size or file type did not match.'
    }
    if ((Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash -ine $apex_hash) { throw 'Download checksum did not match.' }
    $signature = Get-AuthenticodeSignature -LiteralPath $file
    if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch '(?:^|,\s*)CN=Tyler Caldwell(?:,|$)') {
        throw 'Download does not have a valid Apex Deck Authenticode signature.'
    }
}
if (Test-Path -LiteralPath $apex_bin) {
    Test-DeckBinary $apex_bin
    exit 0
}
$dir = Split-Path -Parent $apex_bin
New-Item -ItemType Directory -Force -Path $dir | Out-Null
$fresh = Join-Path $dir ('.setup-' + [Guid]::NewGuid().ToString('N') + '.exe')
try {
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    Invoke-WebRequest -UseBasicParsing -Uri $apex_url -OutFile $fresh -TimeoutSec 600
    Test-DeckBinary $fresh
    & $fresh --version | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'The downloaded daemon could not start.' }
    try { [IO.File]::Move($fresh, $apex_bin) }
    catch {
        if (!(Test-Path -LiteralPath $apex_bin)) { throw }
        Test-DeckBinary $apex_bin
    }
} finally {
    Remove-Item -LiteralPath $fresh -Force -ErrorAction SilentlyContinue
}
