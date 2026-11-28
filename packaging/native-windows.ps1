param([string]$WixBin, [string]$OutputDirectory = "dist")
$ErrorActionPreference='Stop'
Set-Location (Split-Path $PSScriptRoot)
if ($WixBin) { $env:Path = "$WixBin;$env:Path" }
function Run([string]$tool,[string[]]$arguments) {
    & $tool @arguments
    if ($LASTEXITCODE) { throw "$tool exited with $LASTEXITCODE" }
}
$out = Join-Path (Get-Location) 'build/native'
New-Item -ItemType Directory -Force $out,$OutputDirectory | Out-Null
$version = & "$PSScriptRoot/windows-payload.ps1" -Destination $out
$exe = Join-Path $out 'TideDeskKeyboardShare.exe'
$notices = Join-Path $out 'LICENSES.txt'
$msi = Join-Path $OutputDirectory "TideDesk-Keyboard-Share-Windows-x64-$version-preview.1.msi"
$obj = Join-Path $out 'installer.wixobj'
Run candle @('-nologo','-arch','x64',"-dExe=$exe","-dAppVersion=$version","-dNotices=$notices",'-out',$obj,'packaging/native-windows.wxs')
Run light @('-nologo','-out',$msi,$obj)
