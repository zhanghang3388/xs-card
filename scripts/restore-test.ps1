param([Parameter(Mandatory)][string]$Folder,[string]$Bin = 'C:\Program Files\PostgreSQL\17\bin')
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..\.local')).Path
$Folder = (Resolve-Path -LiteralPath $Folder).Path
if ((Split-Path -Parent $Folder) -ne (Join-Path $root 'backups')) {throw 'Use a local project backup'}
$dump = Join-Path $Folder 'store.dump'
$objects = Join-Path $Folder 'objects.tar'
$checks = Get-Content -LiteralPath (Join-Path $Folder 'checks.json') -Raw | ConvertFrom-Json
if ($checks.database -ne (Get-FileHash -LiteralPath $dump).Hash -or $checks.objects -ne (Get-FileHash -LiteralPath $objects).Hash) {throw 'Checksum mismatch'}
$target = 'xs_restore_' + [guid]::NewGuid().ToString('N')
$out = Join-Path $root $target
New-Item -ItemType Directory -Path $out | Out-Null
$previous = $env:PGPASSWORD
try {
    $env:PGPASSWORD = (Get-Content -LiteralPath (Join-Path $root 'pg-password') -Raw).Trim()
    $connection = @('-h','127.0.0.1','-p','55439','-U','xsdev')
    & (Join-Path $Bin 'createdb.exe') @connection $target
    if ($LASTEXITCODE) {throw 'Could not create separate restore database'}
    # New databases already have a public schema. Keep every object inside it.
    $toc = Join-Path $Folder 'restore.list'
    & (Join-Path $Bin 'pg_restore.exe') --list $dump | Where-Object { $_ -notmatch ' SCHEMA - public ' } | Set-Content -LiteralPath $toc -Encoding ASCII
    if ($LASTEXITCODE) {throw 'Could not inspect archive'}
    & (Join-Path $Bin 'pg_restore.exe') @connection -d $target --single-transaction --no-owner --no-acl --no-comments --use-list=$toc $dump
    if ($LASTEXITCODE) {throw 'Isolated restore failed'}
    & (Join-Path $Bin 'psql.exe') @connection -X -v ON_ERROR_STOP=1 -d $target -c 'SELECT (SELECT count(*) FROM products) AS products, (SELECT count(*) FROM orders WHERE NOT public_sample) AS purchases, (SELECT count(*) FROM cards) AS cards;'
    if ($LASTEXITCODE) {throw 'Validation failed'}
    & tar.exe -xf $objects -C $out
    if ($LASTEXITCODE) {throw 'Object restore failed'}
    Write-Output "Verified separate database $target and directory $out. Live service unchanged."
} finally { $env:PGPASSWORD = $previous }
