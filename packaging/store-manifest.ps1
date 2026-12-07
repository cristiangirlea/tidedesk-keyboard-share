# The Store package works after sign-in only: no service, no elevation, and a
# startup task that only starts the host.
param([Parameter(Mandatory)][xml]$Manifest, [Parameter(Mandatory)][string]$Helper)
$ErrorActionPreference = 'Stop'
$ns = [Xml.XmlNamespaceManager]::new($Manifest.NameTable)
$ns.AddNamespace('m', 'http://schemas.microsoft.com/appx/manifest/foundation/windows10')
$ns.AddNamespace('desktop', 'http://schemas.microsoft.com/appx/manifest/desktop/windows10')
$ns.AddNamespace('rescap', 'http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities')
foreach ($node in @($Manifest.SelectNodes('//m:Application/m:Extensions/*[@Category="windows.service"]', $ns)) +
                  @($Manifest.SelectNodes('//m:Capabilities/rescap:Capability[@Name!="runFullTrust"]', $ns))) {
    [void]$node.ParentNode.RemoveChild($node)
}
$startup = $Manifest.SelectSingleNode('//desktop:Extension[@Category="windows.startupTask"]', $ns)
if (!$startup) { throw 'The manifest has no startup task.' }
$startup.SetAttribute('Executable', $Helper)
$startup.FirstChild.SetAttribute('DisplayName', 'TideDesk Keyboard Share')
if ($Manifest.OuterXml -match 'windows\.service|packagedServices|localSystemServices|allowElevation|LoginReceiver') {
    throw 'The Store manifest still declares the sign-in service.'
}
,$Manifest
