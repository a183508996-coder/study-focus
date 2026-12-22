#requires -Version 7.0
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$manifest = Join-Path $root 'Cargo.toml'
$versionLine = Select-String -LiteralPath $manifest -Pattern '^version = "([0-9.]+)"$' | Select-Object -First 1
$version = $versionLine.Matches[0].Groups[1].Value
$cargo = (Get-Command cargo -ErrorAction SilentlyContinue).Source
if (-not $cargo) { $cargo = Join-Path $env:USERPROFILE '.cargo/bin/cargo.exe' }

# Remove machine-specific paths from compiled diagnostics before publishing.
$previousFlags = $env:CARGO_ENCODED_RUSTFLAGS
$remap = @("--remap-path-prefix=$root=study-focus", "--remap-path-prefix=$env:USERPROFILE=build-user")
if ($previousFlags) { $remap = @($previousFlags) + $remap }
$env:CARGO_ENCODED_RUSTFLAGS = $remap -join [char]31
try {
    & $cargo build --manifest-path $manifest --target-dir (Join-Path $root 'target') --locked --release
    if ($LASTEXITCODE -ne 0) { throw 'Rust release build failed.' }
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $previousFlags
}

$dist = Join-Path $root 'dist'
New-Item -ItemType Directory -Force -Path $dist | Out-Null
$archiveName = "Study-Focus-$version-Windows-x64.zip"
$zipPath = Join-Path $dist $archiveName
$files = @{
    'Study Focus.exe'  = (Join-Path $root 'target/release/study-focus.exe')
    'README.md'        = (Join-Path $root 'README.md')
}
foreach ($name in @('manifest.json', 'options.html', 'options.js', 'background.js', 'policy.js',
                    'popup.html', 'popup.js', 'blocked.html', 'blocked.js', 'style.css')) {
    $files["extension/$name"] = Join-Path $root "extension/$name"
}
foreach ($size in @(16, 32, 48, 128)) {
    $name = "extension/icons/icon-$size.png"
    $files[$name] = Join-Path $root $name
}
$zip = [IO.Compression.ZipFile]::Open($zipPath, 'Update')
try {
    foreach ($old in @($zip.Entries)) { $old.Delete() }
    foreach ($name in ($files.Keys | Sort-Object)) {
        [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $files[$name], "Study-Focus-$version/$name") | Out-Null
    }
} finally { $zip.Dispose() }
$hash = (Get-FileHash -LiteralPath $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()
"$hash  $archiveName" | Set-Content -LiteralPath (Join-Path $dist "$archiveName.sha256") -Encoding ascii
Get-Item -LiteralPath $zipPath
