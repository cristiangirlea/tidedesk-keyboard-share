# Checks the Store package manifest: ./tests/store_manifest.ps1
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
[xml]$full = Get-Content "$root/packaging/AppxManifest.xml" -Raw
$store = & "$root/packaging/store-manifest.ps1" -Manifest $full.Clone() -Helper 'HostAtSignIn.exe'
$ns = [Xml.XmlNamespaceManager]::new($store.NameTable)
$ns.AddNamespace('m', 'http://schemas.microsoft.com/appx/manifest/foundation/windows10')
$ns.AddNamespace('desktop', 'http://schemas.microsoft.com/appx/manifest/desktop/windows10')
$xml = $store.OuterXml
foreach ($gone in 'windows.service', 'packagedServices', 'localSystemServices', 'allowElevation', 'LoginReceiver') {
    if ($xml.Contains($gone)) { throw "Store manifest still has $gone" }
}
$caps = @($store.SelectNodes('//m:Capabilities/*', $ns) | ForEach-Object { $_.GetAttribute('Name') })
if (($caps -join ',') -ne 'runFullTrust') { throw "Store capabilities are $($caps -join ',')" }
$task = $store.SelectSingleNode('//desktop:StartupTask', $ns)
if (!$task -or $task.GetAttribute('DisplayName') -ne 'TideDesk Keyboard Share' -or
    $task.ParentNode.GetAttribute('Executable') -ne 'HostAtSignIn.exe') { throw 'Store startup task not set' }
if (!$xml.Contains('windows.firewallRules') -or !$xml.Contains('Windows.FullTrustApplication')) { throw 'Store manifest lost the app or firewall rule' }
# A manifest without a startup task is refused.
$bare = $full.Clone()
$startup = $bare.SelectSingleNode('//desktop:Extension[@Category="windows.startupTask"]', $ns)
[void]$startup.ParentNode.RemoveChild($startup)
$refused = $false
try { & "$root/packaging/store-manifest.ps1" -Manifest $bare -Helper 'HostAtSignIn.exe' | Out-Null } catch { $refused = $true }
if (!$refused) { throw 'A manifest without a startup task was accepted' }
# The full package keeps the sign-in service.
if (!$full.OuterXml.Contains('localSystemServices') -or !$full.OuterXml.Contains('LoginReceiver.exe')) {
    throw 'The full manifest changed'
}
'Store manifest checks passed.'
