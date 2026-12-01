param(
    [Parameter(Mandatory)][string]$WixBin,
    [Parameter(Mandatory)][version]$BundleVersion,
    [string]$OutputDirectory = 'dist'
)
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot)
$work = New-Item -ItemType Directory -Force -Path 'build/driver-bundle'
$out = New-Item -ItemType Directory -Force -Path $OutputDirectory
$driver = & "$PSScriptRoot/usbip-driver.ps1"
& "$PSScriptRoot/native-windows.ps1" -WixBin $WixBin -OutputDirectory $work.FullName
$meta = cargo metadata --no-deps --locked --format-version 1 | ConvertFrom-Json
$version = ($meta.packages | Where-Object name -eq 'tidedesk-keyboard-share').version
$msi = (Get-Item (Join-Path $work "TideDesk-Keyboard-Share-Windows-x64-$version-preview.1.msi")).FullName
cargo build --release --locked -p tidedesk-input-share --example usbip_receiver
if ($LASTEXITCODE) {throw 'Login receiver build failed'}
$login = Join-Path $work 'login-support.msi'
$loginObj = Join-Path $work 'login-support.wixobj'
$receiver = (Resolve-Path 'target/release/examples/usbip_receiver.exe').Path
& "$WixBin/candle.exe" -nologo -arch x64 "-dVersion=$($BundleVersion.ToString(3))" "-dReceiver=$receiver" "-dScript=$PSScriptRoot/login-config.ps1" -out $loginObj "$PSScriptRoot/login-receiver.wxs"
if ($LASTEXITCODE) {throw 'Login MSI compilation failed'}
& "$WixBin/light.exe" -nologo -out $login $loginObj
if ($LASTEXITCODE) {throw 'Login MSI linking failed'}
$obj = Join-Path $work 'bundle.wixobj'
& "$WixBin/candle.exe" -nologo -ext WixBalExtension -ext WixUtilExtension "-dVersion=$BundleVersion" "-dDriver=$driver" "-dLoginMsi=$login" "-dMsi=$msi" -out $obj "$PSScriptRoot/windows-bundle.wxs"
if ($LASTEXITCODE) { throw 'Driver bundle compilation failed' }
$setup = Join-Path $out "TideDesk-Keyboard-Share-Windows-x64-$BundleVersion-Setup.exe"
& "$WixBin/light.exe" -nologo -ext WixBalExtension -ext WixUtilExtension -out $setup $obj
if ($LASTEXITCODE) { throw 'Driver bundle linking failed' }
