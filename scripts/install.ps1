<#
.SYNOPSIS
    Installs or updates mac-dock from the latest GitHub release. No admin rights needed.
.DESCRIPTION
    Downloads mac-dock-setup.exe and its SHA-256 checksum, verifies the download,
    stops any running dock, installs silently, and starts mac-dock. Running it
    again updates an existing install and keeps your settings.
.PARAMETER NoStart
    Install without starting mac-dock (useful for automated installs).
.PARAMETER Remove
    Uninstall mac-dock and bring the Windows taskbar back.
.EXAMPLE
    irm https://github.com/parthkhxndelwal/mac-dock/releases/latest/download/install.ps1 | iex
    ./scripts/install.ps1
    ./scripts/install.ps1 -Remove
#>
param(
    [switch]$NoStart,
    [switch]$Remove
)

if ($Remove) {
    $local = if ($PSScriptRoot) { Join-Path $PSScriptRoot 'uninstall.ps1' } else { $null }
    if ($local -and (Test-Path -LiteralPath $local)) {
        & $local
    } else {
        $ProgressPreference = 'SilentlyContinue'
        $text = (Invoke-WebRequest -UseBasicParsing -Uri 'https://github.com/parthkhxndelwal/mac-dock/releases/latest/download/uninstall.ps1').Content
        & ([ScriptBlock]::Create($text))
    }
    return
}

& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'
    $release = 'https://github.com/parthkhxndelwal/mac-dock/releases/latest/download'
    $installDir = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Programs\mac-dock'
    $exe = Join-Path $installDir 'mac-dock.exe'

    # Work on a private copy so a failed download never touches a working install.
    $work = Join-Path ([IO.Path]::GetTempPath()) ('mac-dock-install-' + [Guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $work | Out-Null
    $oldRunning = $null

    try {
        try {
            [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
        } catch {}

        $setup = Join-Path $work 'mac-dock-setup.exe'
        $sums = Join-Path $work 'SHA256SUMS.txt'
        Invoke-WebRequest -UseBasicParsing -Uri "$release/mac-dock-setup.exe" -OutFile $setup
        Invoke-WebRequest -UseBasicParsing -Uri "$release/SHA256SUMS.txt" -OutFile $sums

        $line = Select-String -Path $sums -Pattern '^\s*([0-9a-fA-F]{64})\s+\*?mac-dock-setup\.exe\s*$' | Select-Object -First 1
        if (-not $line) { throw 'The release checksum file does not list mac-dock-setup.exe. Nothing was changed.' }
        $expected = $line.Matches[0].Groups[1].Value.ToLowerInvariant()
        $actual = (Get-FileHash -Path $setup -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($actual -ne $expected) { throw 'The installer download did not match its SHA-256 checksum. Nothing was changed.' }
        Unblock-File -Path $setup -ErrorAction SilentlyContinue

        # Stop whichever copy is running (installed or a checkout) before setup.
        $proc = Get-Process -Name 'mac-dock' -ErrorAction SilentlyContinue | Where-Object { $_.Path } | Select-Object -First 1
        if ($proc -and (Test-Path -LiteralPath $proc.Path)) {
            $oldRunning = $proc.Path
            & $oldRunning --quit | Out-Null
            for ($i = 0; $i -lt 50 -and (Get-Process -Name 'mac-dock' -ErrorAction SilentlyContinue); $i++) {
                Start-Sleep -Milliseconds 100
            }
            if (Get-Process -Name 'mac-dock' -ErrorAction SilentlyContinue) {
                & $oldRunning --restore | Out-Null
                throw 'mac-dock did not close. Quit it and run this again.'
            }
        }

        $p = Start-Process -FilePath $setup -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/SP-' -Wait -PassThru
        if ($p.ExitCode -ne 0) { throw "The installer exited with code $($p.ExitCode)." }
        if (-not (Test-Path -LiteralPath $exe)) { throw 'The installer finished, but mac-dock.exe is missing.' }
        $oldRunning = $null

        # The old checkout installer used Dock.lnk; the new installer owns mac-dock.
        $legacy = Join-Path ([Environment]::GetFolderPath('Startup')) 'Dock.lnk'
        if (Test-Path -LiteralPath $legacy) {
            try {
                $shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut($legacy)
                if ($shortcut.TargetPath -like '*mac-dock.exe') { Remove-Item -LiteralPath $legacy -Force }
            } catch {}
        }

        if (-not $NoStart) {
            # Start through Explorer so the dock runs as the normal desktop user, not elevated.
            Start-Process -FilePath 'explorer.exe' -ArgumentList ('"{0}"' -f $exe)
            $started = $false
            for ($i = 0; $i -lt 40; $i++) {
                Start-Sleep -Milliseconds 250
                if (Get-Process -Name 'mac-dock' -ErrorAction SilentlyContinue) { $started = $true; break }
            }
            if (-not $started) { throw "mac-dock was installed but did not start. Run `"$exe`" to start it." }
        }

        Write-Host "mac-dock is installed at $installDir" -ForegroundColor Green
        if ($NoStart) {
            Write-Host 'Start it from the Start Menu when you are ready.'
        } else {
            Write-Host 'Look for the dock at the bottom of the screen. Right-click its clock for settings.'
        }
    }
    catch {
        # If setup never completed and we stopped a working dock, put it back.
        if ($oldRunning -and (Test-Path -LiteralPath $oldRunning)) {
            try { Start-Process -FilePath 'explorer.exe' -ArgumentList ('"{0}"' -f $oldRunning) } catch {}
        }
        throw
    }
    finally {
        Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
    }
}
