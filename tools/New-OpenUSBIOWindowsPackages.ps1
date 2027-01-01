[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$X86Build,
    [Parameter(Mandatory)][string]$X64Build,
    [Parameter(Mandatory)][string]$ManagerExecutable,
    [Parameter(Mandatory)][string]$LibUsbKX86,
    [Parameter(Mandatory)][string]$LibUsbKX64,
    [Parameter(Mandatory)][string]$LibUsbKLicense,
    [Parameter(Mandatory)][string]$OutputDirectory
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$output = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory)
$manual = Join-Path $output 'manual'
$manager = Join-Path $output 'manager'
$manualZip = Join-Path $output 'OpenUSBIO-Manual-Windows.zip'
$managerZip = Join-Path $output 'OpenUSBIO-Manager-Offline-Windows.zip'
foreach ($path in $manual, $manager, $manualZip, $managerZip) {
    if (Test-Path -LiteralPath $path) { throw "Use a fresh output directory. Already exists: $path" }
}

$variants = @(
    @{ Folder = 'XRGA-x86'; Arch = 'x86'; Dll = 'i1Pro.dll'; Build = $X86Build; Target = 'xrga_proxy'; Usb = $LibUsbKX86 }
    @{ Folder = 'XRGA-x64'; Arch = 'x64'; Dll = 'i1Pro64.dll'; Build = $X64Build; Target = 'xrga_proxy'; Usb = $LibUsbKX64 }
    @{ Folder = 'Legacy-x86'; Arch = 'x86'; Dll = 'EyeOne.dll'; Build = $X86Build; Target = 'legacy_proxy'; Usb = $LibUsbKX86 }
    @{ Folder = 'Legacy-x64'; Arch = 'x64'; Dll = 'EyeOne64.dll'; Build = $X64Build; Target = 'legacy_proxy'; Usb = $LibUsbKX64 }
)

# Check all four required build artifacts before creating either package.
function Get-PeMachine([string]$path) {
    $reader = [IO.BinaryReader]::new([IO.File]::OpenRead($path))
    try {
        if ($reader.ReadUInt16() -ne 0x5a4d) { throw "Invalid PE file: $path" }
        $reader.BaseStream.Position = 0x3c
        $reader.BaseStream.Position = $reader.ReadUInt32()
        if ($reader.ReadUInt32() -ne 0x00004550) { throw "Invalid PE header: $path" }
        $reader.ReadUInt16()
    } finally { $reader.Dispose() }
}
foreach ($entry in $variants) {
    $dll = Join-Path $entry.Build "src/$($entry.Target)/Release/$($entry.Dll)"
    if (!(Test-Path -LiteralPath $dll -PathType Leaf)) {
        throw "Missing required proxy $($entry.Folder): $dll. Build all four variants before packaging."
    }
    $machine = if ($entry.Arch -eq 'x86') { 0x014c } else { 0x8664 }
    if ((Get-PeMachine $dll) -ne $machine -or (Get-PeMachine $entry.Usb) -ne $machine) {
        throw "Wrong proxy or libusbK architecture for $($entry.Folder)."
    }
    if ([Diagnostics.FileVersionInfo]::GetVersionInfo($dll).ProductName -ne 'OpenUSBIO') {
        throw "Not an OpenUSBIO proxy: $dll"
    }
}

foreach ($entry in $variants) {
    $dll = Join-Path $entry.Build "src/$($entry.Target)/Release/$($entry.Dll)"
    $usbName = "libusbK-$($entry.Arch).dll"
    $variant = Join-Path $manual $entry.Folder
    $runtime = Join-Path $manager "proxy/$($entry.Folder)"
    $null = New-Item -ItemType Directory -Force -Path $variant, $runtime
    Copy-Item -LiteralPath $dll -Destination $variant
    Copy-Item -LiteralPath $entry.Usb -Destination (Join-Path $variant $usbName)
    Copy-Item -LiteralPath $dll -Destination $runtime
    Copy-Item -LiteralPath $entry.Usb -Destination (Join-Path $runtime $usbName)
}

Copy-Item -LiteralPath (Join-Path $root 'packaging/manual/README.txt') -Destination $manual
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'set_legacy_interface.ps1') -Destination $manual
Copy-Item -LiteralPath $ManagerExecutable -Destination (Join-Path $manager 'OpenUSBIO-Manager.exe')
Copy-Item -LiteralPath (Join-Path $root 'manager/translations') -Destination $manager -Recurse
foreach ($stage in $manual, $manager) {
    $licenses = New-Item -ItemType Directory -Path (Join-Path $stage 'licenses')
    Copy-Item -LiteralPath (Join-Path $root 'LICENSE') -Destination (Join-Path $licenses.FullName 'LICENSE.txt')
    Copy-Item -LiteralPath (Join-Path $root 'packaging/NOTICE.txt') -Destination $licenses.FullName
    Copy-Item -LiteralPath $LibUsbKLicense -Destination (Join-Path $licenses.FullName 'AUTHORS-libusbK.txt')
}

& "$PSScriptRoot/Write-ManagerNotices.ps1" -Destination (Join-Path $manager 'licenses')
$proxyRoot = Join-Path $manager 'proxy'
$hashes = Get-ChildItem -LiteralPath $proxyRoot -File -Recurse | Sort-Object FullName | ForEach-Object {
    $relative = $_.FullName.Substring($proxyRoot.Length + 1).Replace('\', '/')
    '{0}  {1}' -f (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash, $relative
}
Set-Content -LiteralPath (Join-Path $proxyRoot 'SHA256SUMS.txt') -Value $hashes -Encoding Ascii
Compress-Archive -LiteralPath @(Get-ChildItem -LiteralPath $manual | Select-Object -ExpandProperty FullName) -DestinationPath $manualZip
Compress-Archive -LiteralPath @(Get-ChildItem -LiteralPath $manager | Select-Object -ExpandProperty FullName) -DestinationPath $managerZip
Get-FileHash -LiteralPath $manualZip, $managerZip -Algorithm SHA256
