param([string]$Bin = 'C:\Program Files\PostgreSQL\17\bin')
$ErrorActionPreference = 'Stop'
$root = Join-Path $PSScriptRoot '..\.local'
New-Item -ItemType Directory -Force -Path $root | Out-Null
$root = (Resolve-Path -LiteralPath $root).Path
$data = Join-Path $root 'pgdata'
$secret = Join-Path $root 'pg-password'
if (!(Test-Path -LiteralPath (Join-Path $data 'PG_VERSION'))) {
    if (!(Test-Path -LiteralPath $secret)) {
        $bytes = New-Object byte[] 32
        $rng = [System.Security.Cryptography.RandomNumberGenerator]::Create()
        $rng.GetBytes($bytes)
        $rng.Dispose()
        [IO.File]::WriteAllText($secret, [BitConverter]::ToString($bytes).Replace('-', ''))
    }
    & (Join-Path $Bin 'initdb.exe') -D $data -U xsdev -A scram-sha-256 --pwfile=$secret --encoding=UTF8 --locale=C
    if ($LASTEXITCODE) {throw 'PostgreSQL initdb failed'}
}
& (Join-Path $Bin 'pg_ctl.exe') status -D $data | Out-Null
if ($LASTEXITCODE) {
    & (Join-Path $Bin 'pg_ctl.exe') start -D $data -l (Join-Path $root 'postgres.log') -o '-h 127.0.0.1 -p 55439' -w
    if ($LASTEXITCODE) {throw 'Could not start project PostgreSQL'}
}
