param(
    [Parameter(Mandatory)][ValidatePattern('^[A-Za-z0-9.-]{3,50}$')][string]$IdentityName,
    [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string]$Publisher,
    [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string]$PublisherDisplayName,
    [version]$PackageVersion,
    [ValidateRange(0,9)][int]$Rebuild = 0,
    [string]$MakeAppx,
    [string]$Dumpbin,
    # The Store build works after sign-in only: no sign-in service, driver or elevation.
    [switch]$Store
)
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot)
if (!$PackageVersion) { $PackageVersion = & "$PSScriptRoot/store-version.ps1" -Rebuild $Rebuild }
elseif ($Rebuild) { throw 'Pass either -PackageVersion or -Rebuild, not both.' }
if ($PackageVersion.Major -lt 1 -or $PackageVersion.Build -lt 0 -or $PackageVersion.Revision -ne 0 -or
    ($PackageVersion.ToString().Split('.') | Where-Object { [int]$_ -gt 65535 })) {
    throw 'Use a four-part Store version with nonzero major, final zero, and components <= 65535.'
}
if (!$MakeAppx) {
    $sdk = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits/10/bin'
    $tool = Get-ChildItem "$sdk/*/x64/makeappx.exe" |
        Sort-Object { [version]$_.Directory.Parent.Name } -Descending | Select-Object -First 1
    if (!$tool) { throw 'Install MakeAppx from the Windows SDK or pass -MakeAppx.' }
    $MakeAppx = $tool.FullName
}
if (!$Dumpbin) {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio/Installer/vswhere.exe'
    if (Test-Path $vswhere) {
        $Dumpbin = & $vswhere -latest -products * -find 'VC/Tools/MSVC/**/bin/Hostx64/x64/dumpbin.exe' | Select-Object -First 1
    }
    if (!$Dumpbin) { throw 'Install the Visual Studio C++ tools with dumpbin or pass -Dumpbin.' }
}
$stage = Join-Path ([IO.Path]::GetTempPath()) ("tks-msix-" + [Guid]::NewGuid())
New-Item -ItemType Directory -Path $stage | Out-Null
try {
    $version = & "$PSScriptRoot/windows-payload.ps1" -Destination $stage
    $example, $helper = if ($Store) { 'host_at_sign_in', 'HostAtSignIn.exe' } else { 'usbip_receiver', 'LoginReceiver.exe' }
    cargo build --release --locked -p tidedesk-input-share --example $example
    if ($LASTEXITCODE) { throw 'Startup helper build failed.' }
    $meta = cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json
    Copy-Item -LiteralPath (Join-Path $meta.target_directory "release/examples/$example.exe") -Destination (Join-Path $stage $helper)
    if (!$Store) {
        # A package cannot install a driver; Settings runs this installer when the user asks.
        Copy-Item -LiteralPath (& "$PSScriptRoot/usbip-driver.ps1") -Destination (Join-Path $stage 'USBip-0.9.8.1-x64.exe')
        Add-Content (Join-Path $stage 'LICENSES.txt') ("`nUSBip-win2 0.9.8.1 (BSD-2-Clause)`n" + (Get-Content "$PSScriptRoot/usbip-win2-LICENSE.txt" -Raw))
    }
    # Certification needs every runtime declared; the programs carry it instead.
    foreach ($exe in Get-ChildItem $stage -Filter *.exe | Where-Object Name -NotMatch '^USBip-') {
        $needs = & $Dumpbin /nologo /dependents $exe.FullName | Select-String -Pattern 'vcruntime|msvcp|api-ms-win-crt|ucrtbase'
        if ($needs) { throw "$($exe.Name) needs a runtime the package does not declare: $($needs.Line.Trim() -join ', ')" }
    }
    if ($Store) {
        $left = @(Get-ChildItem $stage -Name | Where-Object { $_ -match 'LoginReceiver|USBip' }) +
                @(Select-String -LiteralPath (Join-Path $stage 'LICENSES.txt') -Pattern '^USBip-win2 ' | ForEach-Object Line)
        if ($left -or !(Test-Path (Join-Path $stage $helper))) { throw "The Store package has sign-in files or lacks $helper`: $left" }
    }
    [xml]$manifest = Get-Content "$PSScriptRoot/AppxManifest.xml" -Raw
    if ($Store) { $manifest = & "$PSScriptRoot/store-manifest.ps1" -Manifest $manifest -Helper $helper }
    $manifest.Package.Identity.SetAttribute('Name', $IdentityName)
    $manifest.Package.Identity.SetAttribute('Publisher', $Publisher)
    $manifest.Package.Identity.SetAttribute('Version', $PackageVersion.ToString())
    $manifest.Package.Properties.PublisherDisplayName = $PublisherDisplayName
    $manifest.Save((Join-Path $stage 'AppxManifest.xml'))
    $assets = New-Item -ItemType Directory -Path (Join-Path $stage 'Assets')
    Add-Type -AssemblyName System.Drawing
    $icon = [Drawing.Image]::FromFile((Resolve-Path 'assets/tidedesk-256.png'))
    try {
        foreach ($size in 44,50,150) {
            $name = if ($size -eq 50) {'StoreLogo'} else {"Square${size}x${size}Logo"}
            $bitmap = [Drawing.Bitmap]::new($icon,$size,$size)
            try { $bitmap.Save((Join-Path $assets.FullName "$name.png"),[Drawing.Imaging.ImageFormat]::Png) }
            finally { $bitmap.Dispose() }
        }
    } finally { $icon.Dispose() }
    New-Item -ItemType Directory -Force dist | Out-Null
    $package = Join-Path (Resolve-Path dist) "$IdentityName-$PackageVersion-x64.msix"
    & $MakeAppx pack /d $stage /p $package /h SHA256 /o
    if ($LASTEXITCODE) { throw 'Windows SDK packaging or manifest validation failed.' }
    Write-Output "Built Keyboard Share $version as $package"
} finally {
    $tempRoot = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\')
    $resolved = (Resolve-Path -LiteralPath $stage).Path
    if ([IO.Path]::GetDirectoryName($resolved) -eq $tempRoot -and [IO.Path]::GetFileName($resolved) -match '^tks-msix-[0-9a-f-]{36}$') {
        Remove-Item -LiteralPath $resolved -Recurse -Force
    }
}
