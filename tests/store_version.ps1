# Checks the Store package version mapping: ./tests/store_version.ps1
$ErrorActionPreference = 'Stop'
$mapper = Join-Path $PSScriptRoot '../packaging/store-version.ps1'
$failures = 0
function Test-Maps($app, $rebuild, $expected) {
    $got = & $mapper -AppVersion $app -Rebuild $rebuild
    if ($got -ne [version]$expected) { Write-Output "FAIL $app -Rebuild $rebuild gave $got, expected $expected"; $script:failures++ }
}
function Test-Refused($app, $rebuild = 0) {
    try { $got = & $mapper -AppVersion $app -Rebuild $rebuild; Write-Output "FAIL $app -Rebuild $rebuild gave $got, expected an error"; $script:failures++ } catch { }
}
Test-Maps '0.3.12' 0 '1.3.120.0'
Test-Maps '0.3.12' 9 '1.3.129.0'
Test-Maps '0.3.12-preview.1' 0 '1.3.120.0'
Test-Maps '0.4.0' 0 '1.4.0.0'
Test-Maps '1.0.0' 0 '2.0.0.0'
Test-Maps '0.3.6553' 5 '1.3.65535.0'
if ((& $mapper -AppVersion '0.3.13') -le (& $mapper -AppVersion '0.3.12' -Rebuild 9)) {
    Write-Output 'FAIL 0.3.13 is not above 0.3.12 -Rebuild 9'; $failures++
}
if ((& $mapper -AppVersion '0.3.4') -le [version]'1.3.36.0') {
    Write-Output 'FAIL 0.3.4 is not above the last hand-picked Store version'; $failures++
}
Test-Refused '0.3.6553' 6
foreach ($bad in '0.3.6554', '0.3', 'x.1.2') { Test-Refused $bad }
if ($failures) { throw "$failures store version check(s) failed" }
Write-Output 'store version checks passed'
