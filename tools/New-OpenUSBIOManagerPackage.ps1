[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$ManagerExecutable,
    [Parameter(Mandatory)][string]$ProxyPackage,
    [Parameter(Mandatory)][string]$ProxyVersion,
    [Parameter(Mandatory)][string]$ManagerVersion,
    [Parameter(Mandatory)][string]$OutputDirectory
)
$ErrorActionPreference='Stop'
. "$PSScriptRoot/WindowsPackageCommon.ps1"
$root=Split-Path $PSScriptRoot -Parent
$out=$ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory)
if(Test-Path -LiteralPath $out) { throw "Use a fresh output directory: $out" }
$stage=(New-Item -ItemType Directory -Path (Join-Path $out 'manager')).FullName
Assert-Binary $ManagerExecutable 0x8664 'OpenUSBIO Manager' $ManagerVersion
$archive=[IO.Compression.ZipFile]::OpenRead((Resolve-Path -LiteralPath $ProxyPackage).Path)
try {
    foreach ($variant in Get-ProxyVariants) {
        $dest=Join-Path $stage "proxy/$($variant.Folder)"
        New-Item -ItemType Directory -Force -Path $dest | Out-Null
        foreach ($name in $variant.Dll,"libusbK-$($variant.Arch).dll") {
            $relative="$($variant.Folder)/$name"
            $entry=@($archive.Entries | Where-Object { $_.FullName.Replace('\','/') -ceq $relative })
            if ($entry.Count -ne 1) { throw "Missing or duplicate proxy package entry: $relative" }
            $stream=$entry[0].Open()
            $file=Join-Path $dest $name
            try {
                $memory=[IO.MemoryStream]::new()
                try { $stream.CopyTo($memory); $bytes=$memory.ToArray() } finally { $memory.Dispose() }
                if (Test-Path -LiteralPath $file) {
                    if ((Get-FileHash -LiteralPath $file).Hash -ne (Get-FileHash -InputStream ([IO.MemoryStream]::new($bytes))).Hash) { throw "Conflicting runtime: $name" }
                } else { [IO.File]::WriteAllBytes($file,$bytes) }
            } finally { $stream.Dispose() }
            if ($name -like 'libusbK-*') { Assert-Binary $file $variant.Machine 'libusbK.dll' '' }
            else { Assert-Binary $file $variant.Machine 'OpenUSBIO' $ProxyVersion }
        }
    }
} finally { $archive.Dispose() }
$proxyRoot=Join-Path $stage 'proxy'
Get-ChildItem -LiteralPath $proxyRoot -File -Recurse | Sort-Object FullName | ForEach-Object {
    $relative=$_.FullName.Substring($proxyRoot.Length+1).Replace('\','/')
    "$( (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash )  $relative"
} | Set-Content -LiteralPath (Join-Path $proxyRoot 'SHA256SUMS.txt') -Encoding ascii
Copy-Item -LiteralPath $ManagerExecutable -Destination (Join-Path $stage 'OpenUSBIO-Manager.exe')
Copy-Item -LiteralPath (Join-Path $root 'manager/translations') -Destination $stage -Recurse
Copy-Item -LiteralPath (Join-Path $root 'manager/assets/applications.json') -Destination $stage
Copy-PackageNotices $root $stage
& "$PSScriptRoot/Write-ManagerNotices.ps1" -Destination (Join-Path $stage 'licenses')
New-VerifiedZip $stage (Join-Path $out 'OpenUSBIO-Manager-Offline-Windows.zip')
