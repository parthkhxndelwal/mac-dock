<#
.SYNOPSIS
    Removes mac-dock and brings the Windows taskbar back. No admin rights needed.
.DESCRIPTION
    Runs the installed uninstaller silently, or removes the files, shortcuts and
    Apps entry directly if the uninstaller is missing. Your settings and pins in
    %APPDATA%\mac-dock are kept.
.EXAMPLE
    irm https://github.com/parthkhxndelwal/mac-dock/releases/latest/download/uninstall.ps1 | iex
    ./scripts/uninstall.ps1
#>
& {
    $ErrorActionPreference = 'Stop'
    $installDir = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Programs\mac-dock'
    $exe = Join-Path $installDir 'mac-dock.exe'
    $uninst = Join-Path $installDir 'unins000.exe'

    function Remove-OwnedShortcut([string]$Path) {
        if (-not (Test-Path -LiteralPath $Path)) { return }
        try {
            $shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut($Path)
            if ($shortcut.TargetPath -like '*mac-dock.exe') { Remove-Item -LiteralPath $Path -Force }
        } catch {}
    }

    function Stop-Dock {
        $proc = Get-Process -Name 'mac-dock' -ErrorAction SilentlyContinue | Select-Object -First 1
        if (-not $proc) { return }
        $quitExe = $null
        if (Test-Path -LiteralPath $exe) { $quitExe = $exe }
        elseif ($proc.Path -and (Test-Path -LiteralPath $proc.Path)) { $quitExe = $proc.Path }
        if (-not $quitExe) { return }

        & $quitExe --quit | Out-Null
        for ($i = 0; $i -lt 50 -and (Get-Process -Name 'mac-dock' -ErrorAction SilentlyContinue); $i++) {
            Start-Sleep -Milliseconds 100
        }
        if (-not (Get-Process -Name 'mac-dock' -ErrorAction SilentlyContinue)) {
            & $quitExe --restore | Out-Null
        }
    }

    $found = (Test-Path -LiteralPath $uninst) -or (Test-Path -LiteralPath $exe) -or
        (Test-Path -LiteralPath (Join-Path ([Environment]::GetFolderPath('Startup')) 'mac-dock.lnk')) -or
        (Test-Path -LiteralPath (Join-Path ([Environment]::GetFolderPath('Startup')) 'Dock.lnk'))

    if (Test-Path -LiteralPath $uninst) {
        $p = Start-Process -FilePath $uninst -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART' -Wait -PassThru
        if ($p.ExitCode -ne 0) { throw "The uninstaller exited with code $($p.ExitCode)." }
    } else {
        # No uninstaller on disk (portable copy or an interrupted install): clean up by hand.
        Stop-Dock
        if (Test-Path -LiteralPath $exe) { & $exe --restore | Out-Null }
        if (Test-Path -LiteralPath $installDir) { Remove-Item -LiteralPath $installDir -Recurse -Force }
    }

    # Clean up shortcuts and an Apps entry left behind by older checkout installs.
    $startup = [Environment]::GetFolderPath('Startup')
    $programs = [Environment]::GetFolderPath('Programs')
    Remove-OwnedShortcut (Join-Path $startup 'Dock.lnk')
    Remove-OwnedShortcut (Join-Path $startup 'mac-dock.lnk')
    Remove-OwnedShortcut (Join-Path $programs 'mac-dock.lnk')
    $group = Join-Path $programs 'mac-dock'
    if (Test-Path -LiteralPath $group) {
        $all = @(Get-ChildItem -LiteralPath $group -Force -ErrorAction SilentlyContinue)
        $ours = @($all | Where-Object { $_.Name -in @('mac-dock.lnk', 'Uninstall mac-dock.lnk') })
        if ($all.Count -gt 0 -and $all.Count -eq $ours.Count) {
            Remove-Item -LiteralPath $group -Recurse -Force
        }
    }

    $uninstallRoot = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall'
    if (Test-Path -LiteralPath $uninstallRoot) {
        Get-ChildItem -LiteralPath $uninstallRoot -ErrorAction SilentlyContinue | ForEach-Object {
            $name = (Get-ItemProperty -LiteralPath $_.PSPath -ErrorAction SilentlyContinue).DisplayName
            if ($name -eq 'mac-dock') { Remove-Item -LiteralPath $_.PSPath -Recurse -Force }
        }
    }

    if ($found) {
        Write-Host 'mac-dock has been removed. The Windows taskbar is back.' -ForegroundColor Green
    } else {
        Write-Host 'mac-dock is not installed.'
    }
}
