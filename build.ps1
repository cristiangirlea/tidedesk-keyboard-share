param([switch]$Installer)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
function Run([string]$exe, [string[]]$arguments) {
    & $exe @arguments
    if ($LASTEXITCODE) { throw "$exe exited with $LASTEXITCODE" }
}
New-Item -ItemType Directory -Force build/classes,build/jars,build/tests,dist | Out-Null
Run javac (@('--release','21','-encoding','UTF-8','-d','build/classes') + @(Get-ChildItem src/*.java -Name | ForEach-Object { "src/$_" }))
Copy-Item assets/tidedesk-256.png build/classes/
Copy-Item src/portal.py build/classes/
Run jar @('--create','--file','build/jars/keyboard-share.jar','--main-class','KeyboardShare','-C','build/classes','.')
Run javac @('--release','21','-cp','build/classes','-d','build/tests','tests/LinkTest.java')
Run java @('-Djava.awt.headless=true','-cp','build/classes;build/tests','LinkTest')
$stage = Join-Path 'build' ([guid]::NewGuid().ToString())
Run jpackage @('--type','app-image','--dest',$stage,'--name','TideDesk Keyboard Share','--input','build/jars','--main-jar','keyboard-share.jar','--app-version','0.1.0','--vendor','TideDesk','--icon','assets/tidedesk.ico','--add-modules','java.desktop,jdk.crypto.ec','--jlink-options','--strip-debug --no-man-pages --no-header-files')
$image = Join-Path $stage 'TideDesk Keyboard Share'
Run "$image/runtime/bin/java.exe" @('-Djava.awt.headless=true','-cp','build/classes;build/tests','LinkTest')
$package = 'dist/TideDesk-Keyboard-Share-Windows-x64-preview.zip'
Run tar @('-a','-cf',$package,'-C',$stage,'TideDesk Keyboard Share')
Get-FileHash $package
if ($Installer) {
    Run jpackage @('--type','msi','--dest','dist','--name','TideDesk Keyboard Share','--app-image',$image,'--app-version','0.1.0','--vendor','TideDesk','--win-per-user-install','--win-menu','--win-shortcut','--win-upgrade-uuid','6dc47f63-395b-4b37-87f1-fe08e2e05e6b')
}
