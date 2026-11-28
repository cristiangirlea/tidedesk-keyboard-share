param([Parameter(Mandatory)][string]$Destination)
$ErrorActionPreference='Stop'
Set-Location (Split-Path $PSScriptRoot)
cargo build --release --locked
if ($LASTEXITCODE) { throw 'Windows release build failed' }
$meta = cargo metadata --locked --format-version 1 | ConvertFrom-Json
if ($LASTEXITCODE) { throw 'Could not resolve license metadata' }
$notices = Join-Path $Destination 'LICENSES.txt'
Get-Content LICENSE -Raw | Set-Content $notices -Encoding utf8
foreach ($pkg in ($meta.packages | Sort-Object name,version)) {
    if (!$pkg.source) { continue }
    $dir = Split-Path $pkg.manifest_path
    Add-Content $notices ("{0} {1} ({2})" -f $pkg.name,$pkg.version,$pkg.license)
    $files = Get-ChildItem -LiteralPath $dir -File | Where-Object Name -Match '^(LICEN[SC]E|COPYING|NOTICE|UNLICENSE)'
    foreach ($file in $files) { Add-Content $notices (Get-Content $file.FullName -Raw) }
}
$app = $meta.packages | Where-Object { $_.name -eq 'tidedesk-keyboard-share' -and $_.id -in $meta.workspace_members }
$exe = (Resolve-Path (Join-Path $meta.target_directory 'release/tidedesk-keyboard-share.exe')).Path
$stream = [IO.File]::OpenRead($exe)
$reader = [IO.BinaryReader]::new($stream)
try {
    $stream.Position = 0x3c
    $stream.Position = $reader.ReadUInt32()
    if ($reader.ReadUInt32() -ne 0x4550 -or $reader.ReadUInt16() -ne 0x8664) {
        throw 'Expected a Windows x64 executable.'
    }
} finally { $reader.Dispose() }
Copy-Item -LiteralPath $exe -Destination (Join-Path $Destination 'TideDeskKeyboardShare.exe') -Force
return $app.version
