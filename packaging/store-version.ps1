param(
    [string]$AppVersion,
    [ValidateRange(0,9)][int]$Rebuild = 0
)
$ErrorActionPreference = 'Stop'
# The Store needs a nonzero major and a final zero, and each submission must be higher than the
# last one, so app version X.Y.Z (any preview suffix dropped) becomes (X+1).Y.(Z*10+Rebuild).0.
if (!$AppVersion) {
    Set-Location (Split-Path $PSScriptRoot)
    $meta = cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json
    if ($LASTEXITCODE) { throw 'Could not read the app version from Cargo.toml.' }
    $AppVersion = ($meta.packages | Where-Object name -eq 'tidedesk-keyboard-share').version
    if (!$AppVersion) { throw 'Package tidedesk-keyboard-share not found in cargo metadata.' }
}
if ($AppVersion -notmatch '^(\d+)\.(\d+)\.(\d+)(?:[-+][0-9A-Za-z.+-]*)?$') {
    throw "Not a semantic version: '$AppVersion'."
}
$parts = ([long]$Matches[1] + 1), [long]$Matches[2], ([long]$Matches[3] * 10 + $Rebuild)
if ($parts | Where-Object { $_ -gt 65535 }) {
    throw "App version $AppVersion does not fit a Store version (each part at most 65535)."
}
[version]::new([int]$parts[0], [int]$parts[1], [int]$parts[2], 0)
