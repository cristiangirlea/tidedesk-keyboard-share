# Returns the path of the pinned USBip-win2 installer, downloaded once and hash-checked.
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot)
$work = New-Item -ItemType Directory -Force -Path 'build/driver-bundle'
$driver = Join-Path $work.FullName 'USBip-0.9.8.1-x64.exe'
$expected = '38cad6d4432b52d5bb9409d9ad03b72fdffc4ada4cd3a48fbeca1a2752a8518a'
if (!(Test-Path -LiteralPath $driver)) {
    Invoke-WebRequest 'https://github.com/vadimgrn/usbip-win2/releases/download/v.0.9.8.1/USBip-0.9.8.1-x64.exe' -OutFile $driver
}
if ((Get-FileHash -LiteralPath $driver).Hash -ne $expected) { throw 'USBip installer hash mismatch' }
return $driver
