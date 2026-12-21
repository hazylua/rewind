# Builds rewind and packs everything it needs to run into target/package, as a zip with
# its SHA-256 beside it. Run tools/fetch-ffmpeg.ps1 first. With -Installer it also builds
# the install wizard, which needs Inno Setup 6.6 or later.
param([switch]$Installer)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
Set-Location (Split-Path $PSScriptRoot -Parent)

function Invoke-Cargo {
    # Cargo writes its progress to stderr, which isn't a failure.
    $ErrorActionPreference = 'Continue'
    $output = & cargo @args
    if ($LASTEXITCODE -ne 0) { throw "cargo $($args[0]) failed" }
    $output
}

# The license texts of every crate that is built into rewind.
function Get-CrateLicenses($metadata) {
    'Rust standard library'
    'License: MIT OR Apache-2.0, used under Apache-2.0, see Apache-2.0.txt'
    'Source: https://github.com/rust-lang/rust'
    ''
    $folders = @{}
    foreach ($package in $metadata.packages) {
        $folders["$($package.name) v$($package.version)"] = $package
    }
    $names = Invoke-Cargo tree --locked -p rewind --edges normal --target x86_64-pc-windows-msvc --prefix none --format '{p}' |
        ForEach-Object { ($_ -split ' ')[0..1] -join ' ' } | Sort-Object -Unique
    foreach ($name in $names) {
        $package = $folders[$name]
        if (-not $package) { throw "cargo metadata doesn't know $name" }
        # The workspace's own crates have the license beside the program.
        if (-not $package.source) { continue }
        "=" * 80
        "$name"
        "License: $($package.license)"
        if ($package.repository) { "Source: $($package.repository)" }
        $texts = Get-ChildItem (Split-Path $package.manifest_path -Parent) -Recurse -Depth 2 -File |
            Where-Object { $_.Name -match '^(LICEN[SC]E|COPYING|NOTICE|OFL|UFL|UNLICENSE)' -and $_.Extension -notin '.rs', '.html' }
        if (-not $texts) {
            # WTFPL doesn't ask for its text. Every other one has to come along.
            if ($package.license -match 'Apache-2\.0') { 'Used under Apache-2.0, see Apache-2.0.txt' }
            elseif ($package.license -ne 'WTFPL') { throw "$name comes without its license text" }
        }
        foreach ($text in $texts) {
            ''
            [IO.File]::ReadAllText($text.FullName).Trim()
        }
        ''
    }
}

function Find-InnoSetup {
    $found = ${env:ProgramFiles(x86)}, $env:ProgramFiles, "$env:LOCALAPPDATA\Programs" |
        ForEach-Object { "$_\Inno Setup 6\ISCC.exe" } | Where-Object { Test-Path $_ } | Select-Object -First 1
    if (-not $found) { throw 'The install wizard needs Inno Setup 6, from https://jrsoftware.org/isinfo.php' }
    $found
}

function Write-Hash($file) {
    $hash = (Get-FileHash $file -Algorithm SHA256).Hash.ToLower()
    Set-Content "$file.sha256" "$hash  $(Split-Path $file -Leaf)"
    Write-Output "Packed $file"
}

# Before the long build, in case it's missing.
if ($Installer) { $compiler = Find-InnoSetup }

$metadata = Invoke-Cargo metadata --locked --format-version 1 --filter-platform x86_64-pc-windows-msvc | ConvertFrom-Json
$version = ($metadata.packages | Where-Object { $_.name -eq 'rewind' -and -not $_.source }).version
Invoke-Cargo build --locked --release -p rewind

$output = 'target\package'
$name = "rewind-$version-windows-x64"
$folder = "$output\$name"
if (Test-Path $output) { Remove-Item $output -Recurse -Force }
New-Item -ItemType Directory "$folder\licenses" | Out-Null

$libraries = 'avcodec-62', 'avformat-62', 'avutil-60', 'swresample-6', 'swscale-9'
Copy-Item 'target\release\rewind.exe', 'target\release\rewindw.exe' $folder
Copy-Item ($libraries | ForEach-Object { "third_party\ffmpeg\bin\$_.dll" }) $folder
Copy-Item 'LICENSE' "$folder\LICENSE.txt"
Copy-Item 'tools\download-readme.txt' "$folder\README.txt"
Copy-Item 'tools\licenses\GPL-3.0.txt' "$folder\licenses\GPL-3.0.txt"
Copy-Item 'tools\licenses\Apache-2.0.txt' "$folder\licenses\Apache-2.0.txt"
Copy-Item 'third_party\ffmpeg\LICENSE.txt' "$folder\licenses\FFmpeg-LGPL-3.0.txt"
Copy-Item 'self-egui\fonts\ibm-plex-sans\OFL.txt' "$folder\licenses\IBM-Plex-Sans-OFL.txt"
Copy-Item 'self-egui\fonts\lilex\OFL.txt' "$folder\licenses\Lilex-OFL.txt"
$licenses = Get-CrateLicenses $metadata
[IO.File]::WriteAllLines("$PWD\$folder\licenses\Rust-crates.txt", [string[]]$licenses)

Compress-Archive $folder "$output\$name.zip"
Write-Hash "$output\$name.zip"

if ($Installer) {
    & $compiler /Qp "/DVersion=$version" "/DSource=$PWD\$folder" 'tools\installer\rewind.iss'
    if ($LASTEXITCODE -ne 0) { throw 'Inno Setup failed' }
    Write-Hash "$output\rewind-$version-setup.exe"
}
