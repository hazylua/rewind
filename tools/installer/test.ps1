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
    $silent = '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', "/LOG=$PWD\target\package\setup.log"
    (Start-Process $setup ($silent + $options) -Wait -PassThru).ExitCode
}

function Invoke-Uninstall([string[]]$options = @()) {
    (Start-Process "$app\unins000.exe" (@('/VERYSILENT', '/SUPPRESSMSGBOXES') + $options) -Wait -PassThru).ExitCode
}

function Get-StartCommand {
    (Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run').rewind
}

function Get-Running { @(Get-Process rewindw -ErrorAction SilentlyContinue).Count }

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
    Assert-That 'refuses to update a program in use' ((Invoke-Setup) -ne 0)
    Invoke-Uninstall | Out-Null
    Assert-That 'refuses to uninstall it' (Test-Path "$app\rewindw.exe")
} finally { $terminal.Close() }

$ours = "$data\buffer\segment-00000001.ts", "$data\buffer\segment-00000001.index", "$data\buffer\buffer.txt", $settings
$clip = "$data\buffer\a clip.mp4"
foreach ($file in $ours + $clip) { Set-Content -LiteralPath $file 'x' }
Assert-That 'uninstalls' ((Invoke-Uninstall) -eq 0)
Assert-That 'removed the program' (-not (Test-Path $app))
Assert-That 'removed the file for games' (-not (Test-Path "$data\hook"))
Assert-That 'removed the shortcuts' (-not (Test-Path $startMenu) -and -not (Test-Path $desktop))
Assert-That 'no longer starts with Windows' (-not (Get-StartCommand))
Assert-That 'kept the buffer and the settings' (@($ours + $clip | Where-Object { -not (Test-Path $_) }).Count -eq 0)

Assert-That 'installs again' ((Invoke-Setup) -eq 0)
Assert-That 'starts with Windows only if asked' (-not (Get-StartCommand) -and -not (Test-Path $desktop))
Assert-That 'uninstalls with the data' ((Invoke-Uninstall '/DELETEDATA=yes') -eq 0)
Assert-That 'deleted the settings' (-not (Test-Path (Split-Path $settings)))
$left = @(Get-ChildItem $data -Recurse -File | ForEach-Object FullName)
Assert-That 'deleted everything but the clip' ($left.Count -eq 1 -and $left[0] -eq $clip)
