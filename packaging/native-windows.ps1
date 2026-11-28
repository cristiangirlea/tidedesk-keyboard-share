param([string]$WixBin)
$ErrorActionPreference='Stop'
Set-Location (Split-Path $PSScriptRoot)
if ($WixBin) { $env:Path = "$WixBin;$env:Path" }
function Run([string]$tool,[string[]]$arguments) {
    & $tool @arguments
    if ($LASTEXITCODE) { throw "$tool exited with $LASTEXITCODE" }
}
Run cargo @('build','--release','--locked')
$meta = cargo metadata --locked --format-version 1 | ConvertFrom-Json
if ($LASTEXITCODE) { throw 'Could not resolve license metadata' }
$out = Join-Path (Get-Location) 'build/native'
New-Item -ItemType Directory -Force $out,dist | Out-Null
$notices = Join-Path $out 'LICENSES.txt'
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
$msi = "dist/TideDesk-Keyboard-Share-Windows-x64-$($app.version)-preview.1.msi"
$obj = Join-Path $out 'installer.wixobj'
Run candle @('-nologo','-arch','x64',"-dExe=$exe","-dAppVersion=$($app.version)","-dNotices=$notices",'-out',$obj,'packaging/native-windows.wxs')
Run light @('-nologo','-out',$msi,$obj)
