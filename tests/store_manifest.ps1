# Checks the Store package manifest: ./tests/store_manifest.ps1
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
[xml]$full = Get-Content "$root/packaging/AppxManifest.xml" -Raw
$store = & "$root/packaging/store-manifest.ps1" -Manifest $full.Clone() -Helper 'HostAtSignIn.exe'
$xml = $store.OuterXml
foreach ($gone in 'windows.service', 'packagedServices', 'localSystemServices', 'allowElevation', 'LoginReceiver') {
    if ($xml.Contains($gone)) { throw "Store manifest still has $gone" }
}
foreach ($kept in 'runFullTrust', 'windows.firewallRules', 'windows.startupTask', 'Executable="HostAtSignIn.exe"', 'DisplayName="TideDesk Keyboard Share"', 'Windows.FullTrustApplication') {
    if (!$xml.Contains($kept)) { throw "Store manifest lost $kept" }
}
# The full package keeps the sign-in service.
if (!$full.OuterXml.Contains('localSystemServices') -or !$full.OuterXml.Contains('LoginReceiver.exe')) {
    throw 'The full manifest changed'
}
'Store manifest checks passed.'
