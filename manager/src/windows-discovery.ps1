$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)

function Write-Hint($kind, $path, $version = '') {
    if ($path) {
        "$kind`t$path`t$version"
    }
}

function Get-CommandPath($value) {
    if ($value -match '^\s*"([^"]+)"') { return $Matches[1] }
    if ($value -match '^\s*(.+?\.(exe|ico))(?=\s|,|$)') { return $Matches[1] }
}

$hints = ConvertFrom-Json $env:OPENUSBIO_DISCOVERY_HINTS
$product = ($hints.products | ForEach-Object { [regex]::Escape($_) }) -join '|'
function Test-ExecutableName($name) {
    foreach ($pattern in $hints.executables) {
        if ($name -like $pattern) { return $true }
    }
    return $false
}

function Write-ExecutableHint($path) {
    if ($path -and (Test-ExecutableName ([IO.Path]::GetFileName($path)))) {
        $file = Get-Item -LiteralPath $path -ErrorAction SilentlyContinue
        if ($file -and -not $file.PSIsContainer) {
            Write-Hint 'shortcut' $file.FullName $file.VersionInfo.ProductVersion
        }
    }
}
foreach ($hive in 'LocalMachine', 'CurrentUser') {
    foreach ($view in 'Registry32', 'Registry64') {
        try {
            $key = [Microsoft.Win32.RegistryKey]::OpenBaseKey($hive, $view)
            $uninstall = $key.OpenSubKey('SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall')
        } catch [System.Security.SecurityException] {
            $uninstall = $null
        }
        if ($uninstall) {
            foreach ($name in $uninstall.GetSubKeyNames()) {
                try { $entry = $uninstall.OpenSubKey($name) }
                catch [System.Security.SecurityException] { continue }
                if ($entry -and $product -and $entry.GetValue('DisplayName') -match $product) {
                    $version = $entry.GetValue('DisplayVersion')
                    Write-Hint 'app' $entry.GetValue('InstallLocation') $version
                    Write-Hint 'app' (Get-CommandPath $entry.GetValue('DisplayIcon')) $version
                }
            }
        }
        try {
            $appPaths = $key.OpenSubKey('SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths')
        } catch [System.Security.SecurityException] {
            $appPaths = $null
        }
        if ($appPaths) {
            foreach ($name in $appPaths.GetSubKeyNames()) {
                if (Test-ExecutableName $name) {
                    try { $entry = $appPaths.OpenSubKey($name) }
                    catch [System.Security.SecurityException] { continue }
                    if ($entry) { Write-ExecutableHint (Get-CommandPath $entry.GetValue('')) }
                }
            }
        }
    }
}

$shell = New-Object -ComObject WScript.Shell
foreach ($folder in 'Programs', 'CommonPrograms', 'DesktopDirectory', 'CommonDesktopDirectory') {
    $directory = [Environment]::GetFolderPath($folder)
    if ($directory) {
        Get-ChildItem -LiteralPath $directory -Filter '*.lnk' -File -Recurse -ErrorAction SilentlyContinue |
            ForEach-Object {
                $target = $shell.CreateShortcut($_.FullName).TargetPath
                if ($target -match '\\(?:SAi Production Suite[^\\]*|Flexi[^\\]*)\\.*\\App2?\.exe$') {
                    "launch-link`t$target`t$($_.FullName)"
                }
                Write-ExecutableHint $target
            }
    }
}

foreach ($process in Get-Process -ErrorAction SilentlyContinue) {
    if (Test-ExecutableName ($process.ProcessName + '.exe')) { Write-ExecutableHint $process.Path }
}

foreach ($service in 'xrdd.exe', 'EFI Measurement Service', 'EFI ES-1000 Service') {
    $key = Get-ItemProperty -LiteralPath "HKLM:\SYSTEM\CurrentControlSet\Services\$service" -ErrorAction SilentlyContinue
    Write-Hint $service (Get-CommandPath $key.ImagePath)
}

foreach ($directory in $env:ProgramW6432, ${env:ProgramFiles(x86)}, $env:ProgramFiles) {
    if ($directory) { Write-Hint 'program-files' $directory }
}
foreach ($drive in [IO.DriveInfo]::GetDrives()) {
    if ($drive.DriveType -eq [IO.DriveType]::Fixed -and $drive.IsReady) {
        Write-Hint 'fixed-drive' $drive.RootDirectory.FullName
    }
}
foreach ($directory in @([Environment]::GetFolderPath('LocalApplicationData'), [Environment]::GetFolderPath('ApplicationData'))) {
    if ($directory) { Write-Hint 'app-data' $directory }
}
