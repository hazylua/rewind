$ErrorActionPreference = 'Stop'
if (-not $env:CI) { throw 'This would replace the rewind on this PC, so it only runs on GitHub' }
Set-Location (Split-Path (Split-Path $PSScriptRoot -Parent) -Parent)

$setup = (Get-Item 'target\package\rewind-*-installer.exe').FullName
$packed = (Get-Item 'target\package\rewind-*-portable').FullName
$zip = (Get-Item 'target\package\rewind-*-portable.zip').FullName
$app = "$env:LOCALAPPDATA\Programs\rewind"
$data = "$env:LOCALAPPDATA\rewind"
$settings = "$env:APPDATA\rewind\config.toml"
$startMenu = "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\rewind.lnk"
$desktop = "$([Environment]::GetFolderPath('Desktop'))\rewind.lnk"
$startCommand = "`"$app\rewindw.exe`" --background"

function Assert-That($name, $condition) {
    if (-not $condition) { throw "Wrong: $name" }
    Write-Output "ok: $name"
}

function Invoke-Setup([string[]]$options = @()) {
    $silent = '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', "`"/LOG=$PWD\target\package\setup.log`""
    $process = [Diagnostics.Process]::Start($setup, ($silent + $options) -join ' ')
    if (-not $process.WaitForExit(120000)) { throw 'The installer is still running after two minutes' }
    $process.ExitCode
}

function Invoke-Uninstall([string[]]$options = @()) {
    (Start-Process "$app\unins000.exe" (@('/VERYSILENT', '/SUPPRESSMSGBOXES') + $options) -Wait -PassThru).ExitCode
}

function Get-StartCommand {
    (Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run').rewind
}

function Get-Running { @(Get-Process rewindw -ErrorAction SilentlyContinue).Count }

function Get-Uninstaller {
    Test-Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{7B0E4D53-2B0B-4C8D-9E5F-6B7C1D2A9F41}_is1'
}

function Wait-Until([scriptblock]$condition) {
    foreach ($try in 1..60) {
        if (& $condition) { return $true }
        Start-Sleep -Milliseconds 500
    }
    $false
}

function Test-Logged($folder, $text) {
    [bool](Get-ChildItem "$folder\logs\rewind.*.log" | Select-String -SimpleMatch $text)
}

$unpacked = "$env:TEMP\rewind-portable-test"
Expand-Archive $zip $unpacked
$portable = (Get-Item "$unpacked\rewind-*-portable").FullName
Assert-That 'no data before the first start' (-not (Test-Path $data) -and -not (Test-Path (Split-Path $settings)))
New-Item -ItemType Directory "$portable\data" | Out-Null
Set-Content "$portable\data\config.toml" 'buffer_seconds = "wrong"'
$ErrorActionPreference = 'Continue'
$refusal = & "$portable\rewind.exe" run --window 'no such window' 2>&1 | ForEach-Object { "$_" }
$ErrorActionPreference = 'Stop'
Assert-That 'the portable version reads its own settings' ($LASTEXITCODE -ne 0 -and "$refusal".Contains('data\config.toml'))
Assert-That 'it logs in its own folder' (Test-Path "$portable\data\logs\rewind.*.log")
Assert-That 'it leaves nothing in AppData' (-not (Test-Path $data) -and -not (Test-Path (Split-Path $settings)))

Set-Content "$portable\data\config.toml" 'check_for_updates = false'
[IO.File]::WriteAllText("$portable\data\last-program.txt", "no-such-game.exe`nNo such game")
Set-Content "$portable\rewind_game_hook.dll" 'an older version'
Start-Process "$portable\rewindw.exe" '--background'
Start-Sleep 5
Assert-That 'the portable version waits' ((Get-Running) -eq 1)
$inside = "`"/DIR=$portable`"", '/PORTABLE=yes', '"/START=--updated-from 0.0.1"'
$before = (Get-Process rewindw).Id
Assert-That 'updates the portable version' ((Invoke-Setup $inside) -eq 0)
foreach ($file in Get-ChildItem $packed -Recurse -File) {
    $updated = $file.FullName.Replace($packed, $portable)
    if ((Get-FileHash $file.FullName).Hash -ne (Get-FileHash $updated).Hash) { throw "$updated differs" }
}
Assert-That 'has every file of the new version' $true
Assert-That 'stays portable' (-not (Test-Path "$portable\unins000.exe") -and -not (Get-Uninstaller) -and -not (Test-Path $startMenu))
Assert-That 'keeps its settings' ((Get-Content "$portable\data\config.toml") -eq 'check_for_updates = false')
Assert-That 'opens rewind again' (Wait-Until { Test-Logged "$portable\data" 'updated from 0.0.1' })
Assert-That 'as a new program' ((Get-Running) -eq 1 -and (Get-Process rewindw).Id -ne $before)
Assert-That 'leaves nothing in AppData after the update' (-not (Test-Path $data) -and -not (Test-Path (Split-Path $settings)))
Stop-Process -Name rewindw
Assert-That 'the portable version ended' (Wait-Until { (Get-Running) -eq 0 })
Remove-Item $unpacked -Recurse -Force

# Install
Assert-That 'installs' ((Invoke-Setup '/TASKS=autostart,desktop') -eq 0)
foreach ($file in Get-ChildItem $packed -Recurse -File -Exclude portable.txt) {
    $installed = $file.FullName.Replace($packed, $app)
    if ((Get-FileHash $file.FullName).Hash -ne (Get-FileHash $installed).Hash) { throw "$installed differs" }
}
Assert-That 'has every file of the zip' $true
Assert-That 'isn''t portable' (-not (Test-Path "$app\portable.txt"))
Assert-That 'is in the Start menu and on the desktop' ((Test-Path $startMenu) -and (Test-Path $desktop))
Assert-That 'starts with Windows' ((Get-StartCommand) -eq $startCommand)
& "$app\rewind.exe" list | Out-Null
Assert-That 'the installed program runs' ($LASTEXITCODE -eq 0)

# Update while rewind waits beside the clock
$loaded = "$data\hook\rewind-game-hook-0.0.1.dll"
New-Item -ItemType Directory (Split-Path $loaded) -Force | Out-Null
Copy-Item "$app\rewind_game_hook.dll" $loaded
$game = Start-Process powershell -PassThru -WindowStyle Hidden "-NoProfile -Command `"Add-Type -Name K -Namespace N -MemberDefinition '[DllImport(\`"kernel32\`", CharSet=CharSet.Unicode)] public static extern IntPtr LoadLibraryW(string path);'; [N.K]::LoadLibraryW('$loaded'); Start-Sleep 600`""
Start-Sleep 5
Assert-That 'the old file is loaded' (@($game.Modules | Where-Object FileName -eq $loaded).Count -eq 1)
New-Item -ItemType Directory "$data\buffer", (Split-Path $settings) -Force | Out-Null
[IO.File]::WriteAllText("$data\last-program.txt", "no-such-game.exe`nNo such game")
Start-Process "$app\rewindw.exe" '--background'
Start-Sleep 5
Assert-That 'rewind waits' ((Get-Running) -eq 1)
Assert-That 'updates' ((Invoke-Setup) -eq 0)
Assert-That 'ended the running rewind' ((Get-Running) -eq 0)
Assert-That 'left the file that the game has loaded' (Test-Path $loaded)
Stop-Process $game
$game.WaitForExit()
Assert-That 'kept the start with Windows and the shortcut' (((Get-StartCommand) -eq $startCommand) -and (Test-Path $desktop))

$terminal = [IO.File]::Open("$app\rewind.exe", 'Open', 'Read', 'Read')
try {
    Assert-That 'refuses to update a program in use' ((Invoke-Setup "`"/DIR=$app`"", '"/START=--updated-from 99.0.0"') -ne 0)
    Assert-That 'opens the old version again' (Wait-Until { Test-Logged $data 'not updated from 99.0.0' })
    Stop-Process -Name rewindw
    Assert-That 'the old version ended' (Wait-Until { (Get-Running) -eq 0 })
    Invoke-Uninstall | Out-Null
    Assert-That 'refuses to uninstall it' (Test-Path "$app\rewindw.exe")
} finally { $terminal.Close() }

New-Item -ItemType Directory "$data\update" | Out-Null
Set-Content "$data\update\rewind-0.0.1-installer.exe" 'x'
$ours = "$data\buffer\segment-00000001.ts", "$data\buffer\segment-00000001.index", "$data\buffer\buffer.txt", "$data\auto-record.txt", "$data\last-upload.txt", "$data\youtube-token", $settings
$clip = "$data\buffer\a clip.mp4"
foreach ($file in $ours + $clip) { Set-Content -LiteralPath $file 'x' }
Assert-That 'uninstalls' ((Invoke-Uninstall) -eq 0)
Assert-That 'removed the program' (-not (Test-Path $app))
Assert-That 'removed the file for games' (-not (Test-Path "$data\hook"))
Assert-That 'removed what an update downloaded' (-not (Test-Path "$data\update"))
Assert-That 'removed the shortcuts' (-not (Test-Path $startMenu) -and -not (Test-Path $desktop))
Assert-That 'no longer starts with Windows' (-not (Get-StartCommand))
Assert-That 'kept the buffer and the settings' (@($ours + $clip | Where-Object { -not (Test-Path $_) }).Count -eq 0)

Assert-That 'installs again' ((Invoke-Setup) -eq 0)
Assert-That 'starts with Windows only if asked' (-not (Get-StartCommand) -and -not (Test-Path $desktop))
Assert-That 'uninstalls with the data' ((Invoke-Uninstall '/DELETEDATA=yes') -eq 0)
Assert-That 'deleted the settings' (-not (Test-Path (Split-Path $settings)))
$left = @(Get-ChildItem $data -Recurse -File | ForEach-Object FullName)
Write-Output "left: $($left -join ', ')"
Assert-That 'deleted everything but the clip' ($left.Count -eq 1 -and $left[0] -eq $clip)
