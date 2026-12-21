# Downloads the pinned FFmpeg build, checks it and unpacks it to third_party/ffmpeg.
# .cargo/config.toml points FFMPEG_DIR at that folder, so cargo finds it afterwards.
#
# BtbN deletes its daily builds after about two weeks and keeps the last build of
# each month for two years. Pin month-end builds only, or the download disappears.

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$release = 'autobuild-2026-11-30-12-45'
$name = 'ffmpeg-n8.1.3-1018-g945159fc5b-win64-lgpl-shared-8.1'
$sha256 = 'ee25bbe9f737686b2184ff119cada3f3db3371e73d9a5839c63feaee84537d4e'

$thirdParty = Join-Path (Split-Path $PSScriptRoot -Parent) 'third_party'
$target = Join-Path $thirdParty 'ffmpeg'
$stamp = Join-Path $target 'PINNED_BUILD'

if ((Test-Path $stamp) -and ((Get-Content $stamp -Raw).Trim() -eq $sha256)) {
    Write-Output "FFmpeg is already in place: $name"
    return
}

New-Item -ItemType Directory -Force $thirdParty | Out-Null
$zip = Join-Path $thirdParty "$name.zip"
Invoke-WebRequest "https://github.com/BtbN/FFmpeg-Builds/releases/download/$release/$name.zip" -OutFile $zip -UseBasicParsing

$actual = (Get-FileHash $zip -Algorithm SHA256).Hash
if ($actual -ne $sha256) {
    Remove-Item $zip
    throw "SHA-256 mismatch for $name.zip: expected $sha256, got $actual. The download was deleted."
}

$unpacked = Join-Path $thirdParty $name
foreach ($old in $unpacked, $target) {
    if (Test-Path $old) { Remove-Item $old -Recurse -Force }
}
Expand-Archive $zip -DestinationPath $thirdParty
Rename-Item $unpacked $target
Remove-Item $zip
Set-Content $stamp $sha256

Write-Output "Unpacked $name to $target"
