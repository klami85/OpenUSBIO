param([Parameter(Mandatory)][string]$Destination)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$manifest = Join-Path $root 'manager/Cargo.toml'
$extra = Join-Path $root 'packaging/licenses/manager'
# Resolve the same host, features and lockfile as the Windows executable.
$tree = cargo tree --locked --offline --manifest-path $manifest --prefix none --edges normal --format '{p} {l}' --no-dedupe
if ($LASTEXITCODE) { throw 'Cannot enumerate Rust dependencies' }
$homeDir = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME '.cargo' }
function Html([string]$Text) { [Net.WebUtility]::HtmlEncode($Text) }

# Only identical notices may share a target. Preserve case and copyright lines.
$groups = [System.Collections.Specialized.OrderedDictionary]::new([StringComparer]::Ordinal)
$rows = [Collections.Generic.List[string]]::new()
foreach ($line in ($tree | Sort-Object -Unique)) {
    if ($line.StartsWith('openusbio-manager ')) { continue }
    if ($line -notmatch '^(\S+) v(\S+) (.+)$') { throw "Missing license: $line" }
    $name = $Matches[1]
    $version = $Matches[2]
    $license = $Matches[3]
    $id = "$name-$version"
    $dirs = @(Get-Item "$homeDir/registry/src/index.crates.io-*/$id")
    if ($dirs.Count -ne 1) { throw "Cannot locate unique source for $id" }
    $dir = $dirs[0].FullName
    $files = @(Get-ChildItem -LiteralPath $dir -File | Where-Object Name -Match '^(LICEN[SC]E|COPYING|NOTICE|COPYRIGHT|UNLICENSE)')
    if (!$files.Count) {
        # These crates omit their workspace license files from the packaged source.
        $fallback = switch -Regex ($name) {
            '^accesskit_winit$' { 'AccessKit-Apache'; break }
            '^accesskit($|_)' { 'AccessKit' }
            '^(ecolor|eframe|egui|egui_glow|egui-winit|emath|epaint)$' { 'egui' }
            '^(native-windows-gui|profiling|clipboard-win)$' { $name }
            default { throw "Missing license file for $id" }
        }
        $files = @(Get-Item -LiteralPath (Join-Path $extra "$fallback.txt"))
    }
    $links = foreach ($file in ($files | Sort-Object Name)) {
        $body = [IO.File]::ReadAllText($file.FullName).Trim()
        if (!$body) { throw "Empty license for $id" }
        if (!$groups.Contains($body)) {
            $groups.Add($body, @{ Id = "notice-$($groups.Count + 1)"; Users = [Collections.Generic.List[string]]::new() })
        }
        $group = $groups[$body]
        $group.Users.Add("$name $version")
        '<a href="#{0}">{1}</a>' -f $group.Id, (Html $file.Name)
    }
    $rows.Add(('<tr><th scope="row">{0}</th><td>{1}</td><td>{2}</td><td>{3}</td></tr>' -f
        (Html $name), (Html $version), (Html $license), ($links -join ' &middot; ')))
}
if (!$groups.Count) { throw 'Missing Manager notices' }
$sections = foreach ($body in $groups.Keys) {
    $group = $groups[$body]
    '<section id="{0}"><a href="#index">Back to index</a><h2>Notice {1}</h2><p>{2}</p><pre>{3}</pre></section>' -f
        $group.Id, $group.Id.Substring(7), (Html (($group.Users | Sort-Object -Unique) -join ', ')), (Html $body)
}
@"
<!doctype html>
<html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>OpenUSBIO Manager | Licenses</title>
<style>
body{font:16px/1.55 system-ui,sans-serif;color:#182831;background:#f6f8fa;max-width:70rem;margin:auto;padding:2rem}
a{color:#075c73;text-underline-offset:3px}h1,h2{line-height:1.2}
nav,ul{display:flex;flex-wrap:wrap;gap:1.5rem;padding:0;list-style:none}
table{width:100%;border-collapse:collapse;font-size:.9rem;background:white}
td,th{text-align:left;padding:.6rem;border-bottom:1px solid #d6e0e6;overflow-wrap:anywhere}
thead th{background:#183643;color:white;position:sticky;top:0}
tr:hover{background:#e5f5f4}section{margin:2rem 0;padding:1.5rem;background:white;border-top:3px solid #238480}
section>a{float:right}pre{white-space:pre-wrap;overflow-wrap:anywhere;font:1rem/1.55 system-ui,sans-serif;max-width:84ch}
@media print{body{padding:0}section>a{display:none}thead th{position:static;color:black}}
</style></head>
<body><h1>OpenUSBIO Manager licenses</h1>
<nav><a href="LICENSE.txt">OpenUSBIO &middot; GPL v3 or later</a><a href="NOTICE.txt">Project notice</a>
<a href="AUTHORS-libusbK.txt">libusbK</a></nav>
<h2 id="index">Rust dependencies</h2>
<p>Find a component with Ctrl+F. Select a file to read its terms. Components with identical notices share a text.</p>
<table><thead><tr><th>Component</th><th>Version</th><th>Declared license</th><th>Original notices</th></tr></thead>
<tbody>$($rows -join [Environment]::NewLine)</tbody></table>
$($sections -join [Environment]::NewLine)
</body></html>
"@ | Set-Content -LiteralPath (Join-Path $Destination 'THIRD-PARTY-NOTICES.html') -Encoding utf8
