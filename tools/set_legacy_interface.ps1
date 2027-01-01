param(
    [ValidatePattern('^USB\\VID_0971&PID_2000\\[^\\]+$')][string]$InstanceId,
    [switch]$Remove
)

$ErrorActionPreference = 'Stop'
$legacy = '{989D6515-E122-4442-A357-751457F102A5}'
$name = 'DeviceInterfaceGUIDs'
$pnputil = Join-Path $env:SystemRoot 'System32\pnputil.exe'

function Get-LegacyInterfaceState {
    $interfaces = & $pnputil /enum-interfaces /enabled /class $legacy
    if ($LASTEXITCODE -ne 0) { throw "Interface enumeration failed (exit $LASTEXITCODE)." }
    return [bool]($interfaces -match ([regex]::Escape($InstanceId) + '\s*$'))
}

function Set-LegacyInterface {
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    $principal = [Security.Principal.WindowsPrincipal]::new($identity)
    if (!$principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        throw 'Run this script from an administrator PowerShell window.'
    }

    $devices = @(Get-PnpDevice -PresentOnly | Where-Object {
        $_.InstanceId -match '^USB\\VID_0971&PID_2000\\[^\\]+$' -and
            (!$InstanceId -or $_.InstanceId -eq $InstanceId)
    })
    if ($devices.Count -ne 1) {
        Write-Warning 'Connect exactly one i1 instrument or specify its instance ID.'
        return 2
    }
    $InstanceId = $devices[0].InstanceId
    $key = "HKLM:\SYSTEM\CurrentControlSet\Enum\$InstanceId"
    $service = Get-ItemPropertyValue -LiteralPath $key -Name Service
    $driver = Join-Path $env:SystemRoot 'System32\drivers\libusb0.sys'
    if ($service -ne 'WinUSB' -and ($service -ne 'libusb0' -or
        [Diagnostics.FileVersionInfo]::GetVersionInfo($driver).FileVersion -ne '1.4.0.0')) {
        Write-Warning 'Use libusb-win32 1.4.0.0 or WinUSB.'
        return 3
    }
    $problem = Get-PnpDeviceProperty -InstanceId $InstanceId -KeyName DEVPKEY_Device_ProblemCode
    if ($problem.Data -ne 0) {
        Write-Warning "Windows reports device problem $($problem.Data)."
        return 4
    }

    $parameters = Join-Path $key 'Device Parameters'
    $registry = Get-Item -LiteralPath $parameters
    try {
        $old = $registry.GetValue($name)
        if ($old -isnot [string[]] -or !$old.Count) {
            throw 'Expected an existing DeviceInterfaceGUIDs multi-string.'
        }
    } finally { $registry.Close() }

    if ($Remove -and $service -ne 'WinUSB') {
        throw 'For libusb-win32, reinstall the driver to restore its default interface order.'
    }
    $other = @($old | Where-Object { $_ -ne $legacy })
    [string[]]$updated = if ($Remove) { $other }
        elseif ($service -eq 'libusb0') { @($legacy) + $other }
        elseif ($old -contains $legacy) { $old }
        else { $old + $legacy }
    if (!$updated.Count) { throw 'Expected another interface GUID to retain.' }

    $expectedEnabled = !$Remove.IsPresent
    $separator = [char]0
    $changed = ($old -join $separator) -ne ($updated -join $separator)
    if (!$changed -and (Get-LegacyInterfaceState) -eq $expectedEnabled) { return 0 }

    if ($changed) { Set-ItemProperty -LiteralPath $parameters -Name $name -Value $updated }
    try {
        & $pnputil /restart-device $InstanceId | Out-Host
        if ($LASTEXITCODE -eq 3010) { return 5 }
        if ($LASTEXITCODE -ne 0) { throw "Device restart failed (exit $LASTEXITCODE)." }

        for ($i = 0; $i -lt 20; $i++) {
            if ((Get-LegacyInterfaceState) -eq $expectedEnabled) { return 0 }
            Start-Sleep -Milliseconds 250
        }
        throw 'Windows did not publish the requested interface state.'
    } catch {
        if ($changed) {
            $current = Get-ItemPropertyValue -LiteralPath $parameters -Name $name
            if (($current -join $separator) -eq ($updated -join $separator)) {
                Set-ItemProperty -LiteralPath $parameters -Name $name -Value $old
                & $pnputil /restart-device $InstanceId | Out-Host
                if ($LASTEXITCODE -ne 0) {
                    Write-Warning 'The original GUID list was restored. Reconnect the instrument to apply it.'
                }
            }
        }
        throw
    }
}

$mutex = [Threading.Mutex]::new($false, 'Global\OpenUSBIO-XRiteDeviceInterface')
$locked = $false
try {
    try { $locked = $mutex.WaitOne([TimeSpan]::FromSeconds(15)) }
    catch [Threading.AbandonedMutexException] { $locked = $true }
    if (!$locked) { throw 'Another OpenUSBIO operation is configuring the X-Rite interface.' }
    $result = Set-LegacyInterface
    switch ($result) {
        0 { Write-Output 'X-Rite interface configuration verified.' }
        5 { Write-Warning 'Reconnect the instrument to apply the interface change. Restart Windows if required.' }
    }
    exit $result
} catch {
    [Console]::Error.WriteLine($_.ToString())
    exit 1
} finally {
    if ($locked) { $mutex.ReleaseMutex() }
    $mutex.Dispose()
}
