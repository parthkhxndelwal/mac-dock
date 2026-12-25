<#
.SYNOPSIS
    Builds mac-dock, starts it, and has it start with Windows. Needs no admin rights.
.EXAMPLE
    ./scripts/install.ps1            # install or update
    ./scripts/install.ps1 -Remove    # quit, bring the taskbar back, no longer start with Windows
#>
param([switch]$Remove)

$root = Split-Path $PSScriptRoot -Parent
$exe = Join-Path $root 'target\release\mac-dock.exe'
$link = Join-Path ([Environment]::GetFolderPath('Startup')) 'Dock.lnk'

function Wait-Gone($seconds) {
    for ($i = 0; $i -lt $seconds * 5 -and (Get-Process mac-dock -ErrorAction SilentlyContinue); $i++) { Start-Sleep -Milliseconds 200 }
    -not (Get-Process mac-dock -ErrorAction SilentlyContinue)
}

if ($Remove) {
    if (Test-Path $exe) { & $exe --quit; $null = Wait-Gone 5; & $exe --restore }
    if (Test-Path $link) { Remove-Item $link }
    'Removed. The Windows taskbar is back.'
    exit
}

$cargo = (Get-Command cargo -ErrorAction SilentlyContinue).Source
if (-not $cargo) { $cargo = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe' }
if (-not (Test-Path $cargo)) { 'Rust is not installed. Get it from https://rustup.rs and try again.'; exit 1 }

# Build while the dock runs: Windows lets a running program be renamed, not overwritten.
$tag = Get-Date -Format yyyyMMddHHmmss
$built = $exe, (Join-Path $root 'target\release\deps\mac_dock.exe')
foreach ($f in $built) { if (Test-Path $f) { Move-Item $f "$f.$tag.old" } }
& $cargo build --release --locked --manifest-path (Join-Path $root 'Cargo.toml')
if ($LASTEXITCODE -ne 0 -or -not (Test-Path $exe)) {
    if (Test-Path "$exe.$tag.old") { Move-Item "$exe.$tag.old" $exe -Force }
    'The build failed. Nothing was changed.'
    exit 1
}

& $exe --quit
if (-not (Wait-Gone 5)) { 'The running dock did not close. Try again.'; exit 1 }
foreach ($f in $built) { Remove-Item "$f.*.old" -ErrorAction SilentlyContinue }

$s = (New-Object -ComObject WScript.Shell).CreateShortcut($link)
$s.TargetPath = $exe
$s.WorkingDirectory = $root
$s.Save()
Start-Process explorer.exe "`"$link`""
Start-Sleep 4
if (Get-Process mac-dock -ErrorAction SilentlyContinue) { 'mac-dock is running and starts with Windows.' } else { 'mac-dock did not start.'; exit 1 }
