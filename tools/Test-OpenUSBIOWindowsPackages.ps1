[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Directory,
    [Parameter(Mandatory)][ValidatePattern('^\d+\.\d+\.\d+$')][string]$Version
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath $Directory).Path
$manual = 'OpenUSBIO-Manual-Windows.zip'
$manager = 'OpenUSBIO-Manager-Offline-Windows.zip'
$common = @('licenses/LICENSE.txt', 'licenses/NOTICE.txt', 'licenses/AUTHORS-libusbK.txt')
$manualFiles = $common + @('README.txt', 'set_legacy_interface.ps1',
    'Legacy-x86/EyeOne.dll', 'Legacy-x86/libusbK-x86.dll',
    'Legacy-x64/EyeOne64.dll', 'Legacy-x64/libusbK-x64.dll',
    'XRGA-x86/i1Pro.dll', 'XRGA-x86/libusbK-x86.dll',
    'XRGA-x64/i1Pro64.dll', 'XRGA-x64/libusbK-x64.dll')
$managerFiles = $common + @('OpenUSBIO-Manager.exe', 'translations/en.json', 'translations/pl.json',
    'licenses/THIRD-PARTY-NOTICES.html',
    'proxy/SHA256SUMS.txt') + @($manualFiles | Where-Object { $_ -like '*.dll' } | ForEach-Object { "proxy/$_" })

function Test-Archive([string]$Zip, [string]$Stage, [string[]]$Expected) {
    $archive = [IO.Compression.ZipFile]::OpenRead((Join-Path $root $Zip))
    try {
        $entries = @($archive.Entries | Where-Object { $_.Name -ne '' })
        $names = @($entries | ForEach-Object { $_.FullName.Replace('\', '/') })
        if ($names.Count -ne $Expected.Count -or (Compare-Object $names $Expected -CaseSensitive)) {
            throw "Unexpected or missing package entries: $Zip"
        }
        $hashes = @{}
        foreach ($entry in $entries) {
            $name = $entry.FullName.Replace('\', '/')
            if ($hashes.ContainsKey($name)) { throw "Duplicate entry: $name" }
            $path = Join-Path (Join-Path $root $Stage) $name
            $stream = $entry.Open()
            try { $hash = (Get-FileHash -InputStream $stream -Algorithm SHA256).Hash }
            finally { $stream.Dispose() }
            if ($hash -ne (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash) { throw "Archive entry differs from build: $name" }
            $hashes[$name] = $hash
            if ($name -match '\.(exe|dll)$' -and $name -notmatch 'libusbK-') {
                $info = [Diagnostics.FileVersionInfo]::GetVersionInfo($path)
                $product = if ($name -like '*.exe') { 'OpenUSBIO Manager' } else { 'OpenUSBIO' }
                if ($info.ProductName -ne $product -or $info.ProductVersion -ne $Version) { throw "Incorrect version or product: $name" }
            }
        }
        return $hashes
    } finally { $archive.Dispose() }
}

$m = Test-Archive $manual 'manual' $manualFiles
$g = Test-Archive $manager 'manager' $managerFiles
foreach ($arch in 'x86', 'x64') {
    $legacy = if ($arch -eq 'x86') { 'EyeOne.dll' } else { 'EyeOne64.dll' }
    $xrga = if ($arch -eq 'x86') { 'i1Pro.dll' } else { 'i1Pro64.dll' }
    foreach ($pair in @(@("Legacy-$arch/$legacy", "proxy/Legacy-$arch/$legacy"), @("XRGA-$arch/$xrga", "proxy/XRGA-$arch/$xrga"), @("Legacy-$arch/libusbK-$arch.dll", "proxy/Legacy-$arch/libusbK-$arch.dll"), @("XRGA-$arch/libusbK-$arch.dll", "proxy/XRGA-$arch/libusbK-$arch.dll"))) {
        if ($m[$pair[0]] -ne $g[$pair[1]]) { throw "Packages disagree: $($pair[0])" }
    }
}
$seen = @{}
foreach ($line in Get-Content -LiteralPath (Join-Path $root 'manager/proxy/SHA256SUMS.txt')) {
    if ($line -notmatch '^([0-9A-Fa-f]{64})  (\S+)$') { throw 'Invalid proxy manifest' }
    $digest = $Matches[1]; $name = 'proxy/' + $Matches[2]
    if ($seen.ContainsKey($name) -or $g[$name] -ne $digest) { throw "Incorrect proxy manifest: $name" }
    $seen[$name] = $true
}
if ($seen.Count -ne 8) { throw 'Incomplete proxy checksum manifest' }
$sums = foreach ($zip in $manual, $manager) {
    '{0}  {1}' -f (Get-FileHash -LiteralPath (Join-Path $root $zip) -Algorithm SHA256).Hash.ToLowerInvariant(), $zip
}
[IO.File]::WriteAllText((Join-Path $root 'SHA256SUMS.txt'), ($sums -join "`n") + "`n", [Text.Encoding]::ASCII)
Write-Host "Verified both OpenUSBIO $Version Windows packages"
