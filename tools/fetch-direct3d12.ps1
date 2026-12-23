$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$version = '1.619.6'
$sha256 = '08f0489281401aa430fc37322d6c3fc98a8025175aacd714c10d562f4963f1e9'

$thirdParty = Join-Path (Split-Path $PSScriptRoot -Parent) 'third_party'
$target = Join-Path $thirdParty 'direct3d12'
$stamp = Join-Path $target 'PINNED_BUILD'

if ((Test-Path $stamp) -and ((Get-Content $stamp -Raw).Trim() -eq $sha256)) {
    Write-Output "Direct3D 12 is already in place: $version"
    return
}

New-Item -ItemType Directory -Force $thirdParty | Out-Null
$zip = Join-Path $thirdParty "direct3d12-$version.zip"
Invoke-WebRequest "https://api.nuget.org/v3-flatcontainer/microsoft.direct3d.d3d12/$version/microsoft.direct3d.d3d12.$version.nupkg" -OutFile $zip -UseBasicParsing

$actual = (Get-FileHash $zip -Algorithm SHA256).Hash
if ($actual -ne $sha256) {
    Remove-Item $zip
    throw "SHA-256 mismatch for Direct3D 12 $version`: expected $sha256, got $actual. The download was deleted."
}

$unpacked = Join-Path $thirdParty 'direct3d12-unpacked'
foreach ($old in $unpacked, $target) {
    if (Test-Path $old) { Remove-Item $old -Recurse -Force }
}
Expand-Archive $zip -DestinationPath $unpacked
New-Item -ItemType Directory $target | Out-Null
Copy-Item (Join-Path $unpacked 'build\native\bin\x64\D3D12Core.dll'), (Join-Path $unpacked 'LICENSE.txt') $target
Remove-Item $unpacked -Recurse -Force
Remove-Item $zip
Set-Content $stamp $sha256

Write-Output "Unpacked Direct3D 12 $version to $target"
