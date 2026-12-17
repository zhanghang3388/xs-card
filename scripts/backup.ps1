param([string]$Bin = 'C:\Program Files\PostgreSQL\17\bin')
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..\.local')).Path
$folder = Join-Path $root ('backups\' + [DateTime]::UtcNow.ToString('yyyyMMddTHHmmssfffZ'))
New-Item -ItemType Directory -Path $folder | Out-Null
$previous = $env:PGPASSWORD
try {
    $env:PGPASSWORD = (Get-Content -LiteralPath (Join-Path $root 'pg-password') -Raw).Trim()
    $dump = Join-Path $folder 'store.dump'
    & (Join-Path $Bin 'pg_dump.exe') -h 127.0.0.1 -p 55439 -U xsdev -d postgres --schema=public -Fc --file=$dump
    if ($LASTEXITCODE) {throw 'Dump failed'}
    & (Join-Path $Bin 'pg_restore.exe') --list $dump | Out-Null
    if ($LASTEXITCODE) {throw 'Unreadable database backup'}
    $objects = Join-Path $folder 'objects.tar'
    & tar.exe -cf $objects -C (Join-Path $root 'objects') .
    if ($LASTEXITCODE) {throw 'Object backup failed'}
    $checks = @{database=(Get-FileHash -LiteralPath $dump).Hash;objects=(Get-FileHash -LiteralPath $objects).Hash}
    $checks | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $folder 'checks.json') -Encoding ASCII
    Write-Output $folder
} finally { $env:PGPASSWORD = $previous }
