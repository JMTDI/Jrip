# Installs or updates Jrip on Windows. No administrator rights are needed:
# Jrip is installed for your user account only.
#
#   Install or update:  irm https://raw.githubusercontent.com/JMTDI/Jrip/main/install.ps1 | iex
#   Uninstall:          $env:JRIP_UNINSTALL = 1; irm https://raw.githubusercontent.com/JMTDI/Jrip/main/install.ps1 | iex
#                       (or Settings > Apps > Jrip > Uninstall)
#
# JRIP_FORCE=1 reinstalls the same version. JRIP_BASE_URL downloads from a mirror.

& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    $repo = 'JMTDI/Jrip'
    $installDir = Join-Path $env:LOCALAPPDATA 'Jrip'
    $uninstall = [bool]$env:JRIP_UNINSTALL
    Remove-Item Env:\JRIP_UNINSTALL -ErrorAction SilentlyContinue

    if (Get-Process -Name jrip -ErrorAction SilentlyContinue) {
        throw 'Jrip is running. Close it, then run this again.'
    }

    if ($uninstall) {
        $uninstaller = Join-Path $installDir 'uninstall.exe'
        if (-not (Test-Path $uninstaller)) { Write-Host 'Jrip is not installed.'; return }
        Start-Process $uninstaller -ArgumentList '/S' -Wait
        # The uninstaller hands over to a copy of itself, so wait for the files to go.
        for ($i = 0; $i -lt 60 -and (Test-Path (Join-Path $installDir 'jrip.exe')); $i++) { Start-Sleep -Milliseconds 500 }
        Write-Host 'Removed Jrip. Your music, settings and library were kept.'
        Write-Host "To delete settings and library too, remove $env:APPDATA\com.jmtditech.jrip and $env:LOCALAPPDATA\com.jmtditech.jrip"
        return
    }

    $arch = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
    if ($arch -eq 'x86') { throw 'Jrip needs 64-bit Windows.' }
    if ($arch -eq 'ARM64') { Write-Host 'Windows on ARM: installing the x64 build, which runs under emulation.' }
    $asset = 'jrip-windows-x64-setup.exe'

    $temp = Join-Path ([IO.Path]::GetTempPath()) "jrip-install-$([Guid]::NewGuid())"
    New-Item -ItemType Directory -Path $temp | Out-Null
    try {
        function Get-Download($url, $name) {
            $file = Join-Path $temp $name
            Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $file
            $file
        }

        if ($env:JRIP_BASE_URL) {
            $base = $env:JRIP_BASE_URL
            $version = (Get-Content (Get-Download "$base/VERSION" 'VERSION') -Raw).Trim()
        } else {
            $latest = "https://github.com/$repo/releases/latest/download/VERSION"
            $version = (Get-Content (Get-Download $latest 'VERSION') -Raw).Trim()
            # Pin the release so a newer one cannot appear between downloads.
            $base = "https://github.com/$repo/releases/download/v$version"
        }

        $installed = Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Jrip' -ErrorAction SilentlyContinue
        if ($installed -and $installed.DisplayVersion -eq $version -and -not $env:JRIP_FORCE) {
            Write-Host "Jrip $version is already installed and up to date."
            return
        }

        Write-Host "Downloading Jrip $version..."
        $setupFile = Get-Download "$base/$asset" $asset
        $sums = Get-Download "$base/SHA256SUMS" 'SHA256SUMS'
        $line = Get-Content $sums | Where-Object { ($_ -split '\s+')[1] -in $asset, "*$asset" } | Select-Object -First 1
        if (-not $line) { throw "No checksum is listed for $asset." }
        $expected = ($line -split '\s+')[0]
        if ((Get-FileHash $setupFile -Algorithm SHA256).Hash -ne $expected) {
            throw "Checksum mismatch for $asset; nothing was installed."
        }
        Write-Host 'Checksum OK. Installing...'
        # Installs to %LOCALAPPDATA%\Jrip with Start menu and desktop shortcuts.
        $setup = Start-Process $setupFile -ArgumentList '/S' -Wait -PassThru
        if ($setup.ExitCode -ne 0) { throw "The installer failed with exit code $($setup.ExitCode)." }
        Write-Host "Jrip $version is installed. Open it from the Start menu or the desktop shortcut."
    } finally {
        Remove-Item -Recurse -Force $temp -ErrorAction SilentlyContinue
    }
}
