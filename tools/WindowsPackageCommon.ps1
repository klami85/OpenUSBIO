# Shared archive verification helpers for the independent Windows builds.
function Get-PeMachine([string]$Path) {
    $reader=[IO.BinaryReader]::new([IO.File]::OpenRead((Resolve-Path -LiteralPath $Path).Path))
    try {
        if ($reader.ReadUInt16() -ne 0x5a4d) { throw "Invalid PE: $Path" }
        $reader.BaseStream.Position=0x3c
        $reader.BaseStream.Position=$reader.ReadUInt32()
        if ($reader.ReadUInt32() -ne 0x4550) { throw "Invalid PE header: $Path" }
        $reader.ReadUInt16()
    } finally { $reader.Dispose() }
}
function Assert-Binary([string]$Path,[int]$Machine,[string]$Product,[string]$Version) {
    if ((Get-PeMachine $Path) -ne $Machine) { throw "Wrong architecture: $Path" }
    $info=[Diagnostics.FileVersionInfo]::GetVersionInfo((Resolve-Path -LiteralPath $Path).Path)
    if ($info.ProductName -ne $Product -or ($Version -and $info.ProductVersion -ne $Version)) {
        throw "Unexpected product/version: $Path ($($info.ProductName), $($info.ProductVersion))"
    }
}
function Get-ProxyVariants {
    @(
        @{ Folder='XRGA-x86'; Arch='x86'; Dll='i1Pro.dll'; Target='xrga_proxy'; Machine=0x14c },
        @{ Folder='XRGA-x64'; Arch='x64'; Dll='i1Pro64.dll'; Target='xrga_proxy'; Machine=0x8664 },
        @{ Folder='Legacy-x86'; Arch='x86'; Dll='EyeOne.dll'; Target='legacy_proxy'; Machine=0x14c },
        @{ Folder='Legacy-x64'; Arch='x64'; Dll='EyeOne64.dll'; Target='legacy_proxy'; Machine=0x8664 }
    )
}
function New-VerifiedZip([string]$Stage,[string]$Zip) {
    Compress-Archive -LiteralPath @(Get-ChildItem -LiteralPath $Stage | Select-Object -ExpandProperty FullName) -DestinationPath $Zip
    $expected=@(Get-ChildItem -LiteralPath $Stage -File -Recurse | ForEach-Object { $_.FullName.Substring($Stage.Length+1).Replace('\','/') })
    $archive=[IO.Compression.ZipFile]::OpenRead($Zip)
    try {
        $entries=@($archive.Entries | Where-Object Name -ne '')
        $names=@($entries | ForEach-Object { $_.FullName.Replace('\','/') })
        if ($names.Count -ne $expected.Count -or (Compare-Object $names $expected -CaseSensitive)) { throw "Archive contents differ from staging: $Zip" }
        foreach ($entry in $entries) {
            $name=$entry.FullName.Replace('\','/')
            $stream=$entry.Open()
            try { $hash=(Get-FileHash -InputStream $stream -Algorithm SHA256).Hash }
            finally { $stream.Dispose() }
            if ($hash -ne (Get-FileHash -LiteralPath (Join-Path $Stage $name) -Algorithm SHA256).Hash) { throw "Archive content mismatch: $name" }
        }
    } finally { $archive.Dispose() }
    $hash=(Get-FileHash -LiteralPath $Zip -Algorithm SHA256).Hash.ToLowerInvariant()
    "$hash  $([IO.Path]::GetFileName($Zip))" | Set-Content -LiteralPath (Join-Path (Split-Path $Zip) 'SHA256SUMS.txt') -Encoding ascii
}
function Copy-PackageNotices([string]$Root,[string]$Stage) {
    $licenses=New-Item -ItemType Directory -Path (Join-Path $Stage 'licenses')
    Copy-Item -LiteralPath (Join-Path $Root 'LICENSE') -Destination (Join-Path $licenses.FullName 'LICENSE.txt')
    Copy-Item -LiteralPath (Join-Path $Root 'packaging/NOTICE.txt') -Destination $licenses.FullName
    Copy-Item -LiteralPath (Join-Path $Root 'packaging/licenses/AUTHORS-libusbK.txt') -Destination $licenses.FullName
}
