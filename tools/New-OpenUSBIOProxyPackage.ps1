[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$X86Build,
    [Parameter(Mandatory)][string]$X64Build,
    [Parameter(Mandatory)][string]$LibUsbKX86,
    [Parameter(Mandatory)][string]$LibUsbKX64,
    [Parameter(Mandatory)][string]$OutputDirectory,
    [Parameter(Mandatory)][string]$Version
)
$ErrorActionPreference='Stop'
. "$PSScriptRoot/WindowsPackageCommon.ps1"
$root=Split-Path $PSScriptRoot -Parent
$out=$ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory)
if (Test-Path -LiteralPath $out) { throw "Use a fresh output directory: $out" }
$stage=(New-Item -ItemType Directory -Path (Join-Path $out 'manual')).FullName
foreach ($variant in Get-ProxyVariants) {
    $build=if ($variant.Arch -eq 'x86') {$X86Build} else {$X64Build}
    $usb=if ($variant.Arch -eq 'x86') {$LibUsbKX86} else {$LibUsbKX64}
    $dll=Join-Path $build "src/$($variant.Target)/Release/$($variant.Dll)"
    Assert-Binary $dll $variant.Machine 'OpenUSBIO' $Version
    Assert-Binary $usb $variant.Machine 'libusbK.dll' ''
    $dest=(New-Item -ItemType Directory -Path (Join-Path $stage $variant.Folder)).FullName
    Copy-Item -LiteralPath $dll -Destination $dest
    Copy-Item -LiteralPath $usb -Destination (Join-Path $dest "libusbK-$($variant.Arch).dll")
}
Copy-Item -LiteralPath (Join-Path $root 'packaging/manual/README.txt'),(Join-Path $PSScriptRoot 'set_legacy_interface.ps1') -Destination $stage
Copy-PackageNotices $root $stage
New-VerifiedZip $stage (Join-Path $out 'OpenUSBIO-Manual-Windows.zip')
