<#
.SYNOPSIS
    Folio installer, updater, diagnostics and uninstaller for Windows (x86_64).

.DESCRIPTION
    Installs Folio per-user without administrator rights into %LOCALAPPDATA%\Programs\Folio.
    Works in Windows PowerShell 5.1 and PowerShell 7+.

.EXAMPLE
    irm https://raw.githubusercontent.com/GustavoCardilho/folio/main/install.ps1 | iex

.EXAMPLE
    & ([scriptblock]::Create((irm https://raw.githubusercontent.com/GustavoCardilho/folio/main/install.ps1))) update

.EXAMPLE
    .\install.ps1 install -Version 0.1.0 -Yes
    .\install.ps1 doctor
    .\install.ps1 uninstall -Purge
#>
param(
    [Parameter(Position = 0)]
    [string]$Command = 'install',

    [Alias('v')]
    [string]$Version,

    [switch]$Purge,

    [Alias('y')]
    [switch]$Yes,

    [Alias('f')]
    [switch]$Force,

    [Alias('h')]
    [switch]$Help,

    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]]$ExtraArgs
)

$isScriptFile = ($MyInvocation.MyCommand.CommandType -eq 'ExternalScript') -and
    (-not [string]::IsNullOrEmpty($MyInvocation.MyCommand.Path)) -and
    ($MyInvocation.Line -notmatch '(?i)\b(iex|Invoke-Expression)\b')

$runnerState = @{
    ExitCode = 0
}

& {
    param(
        [hashtable]$State,
        [string]$RawCommand,
        [string]$RawVersion,
        [bool]$RawPurge,
        [bool]$RawYes,
        [bool]$RawForce,
        [bool]$RawHelp,
        [string[]]$RawExtraArgs
    )

    $ErrorActionPreference = 'Stop'

    # Ensure TLS 1.2 on Windows PowerShell 5.1
    if ($PSVersionTable.PSVersion.Major -lt 6) {
        try {
            [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
        } catch {
            # Ignore if system policy manages TLS
        }
    }

    $Repo = 'GustavoCardilho/folio'
    $TargetTriple = 'x86_64-pc-windows-msvc'
    $ApiLatestUrl = "https://api.github.com/repos/$Repo/releases/latest"
    $WebLatestUrl = "https://github.com/$Repo/releases/latest"
    $DownloadBaseUrl = "https://github.com/$Repo/releases/download"
    $WebView2BootstrapperUrl = 'https://go.microsoft.com/fwlink/p/?LinkId=2124703'
    $WebView2ClientGuid = '{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}'
    $UserAgent = 'folio-installer'

    $OnWindows = ($env:OS -eq 'Windows_NT') -or ($PSVersionTable.PSVersion.Major -lt 6) -or ($PSVersionTable.Platform -eq 'Win32NT')
    $UseBasicParsingArgs = @{}
    if ($PSVersionTable.PSVersion.Major -lt 6) {
        $UseBasicParsingArgs['UseBasicParsing'] = $true
    }

    # --- Output helpers ---

    function Write-Header([string]$Text) {
        Write-Host ""
        Write-Host "==> $Text" -ForegroundColor Cyan
    }

    function Write-Info([string]$Text) {
        Write-Host "    $Text"
    }

    function Write-Ok([string]$Text) {
        Write-Host "  [ok] $Text" -ForegroundColor Green
    }

    function Write-Warn([string]$Text) {
        Write-Host "  [warn] $Text" -ForegroundColor Yellow
    }

    function Write-Fail([string]$Text) {
        Write-Host "  [missing] $Text" -ForegroundColor Red
    }

    function Write-Err([string]$Text) {
        Write-Host "Error: $Text" -ForegroundColor Red
    }

    function Test-TruthyEnv([string]$Value) {
        if ([string]::IsNullOrWhiteSpace($Value)) {
            return $false
        }
        return ($Value.Trim() -match '^(?i:1|true|yes)$')
    }

    function Show-Usage {
        Write-Host @"
Folio installer for Windows (x86_64)

Usage:
  irm https://raw.githubusercontent.com/$Repo/main/install.ps1 | iex
  & ([scriptblock]::Create((irm https://raw.githubusercontent.com/$Repo/main/install.ps1))) <command> [options]
  .\install.ps1 <command> [options]

Commands:
  install [-Version V]    Install latest release (default) or version V
  update                  Update to the latest release if newer than installed
  uninstall [-Purge]      Remove Folio, PATH entry, and shortcut (-Purge also removes config)
  doctor                  Check installed/latest version, uv, engine venv, WebView2, PATH, config

Options:
  -Version, --version V   Specific version to install (e.g. 0.1.0)
  -Purge, --purge         Also remove config.toml in %APPDATA%\folio (and folder if empty; never touches your vault)
  -Yes, --yes             Do not prompt; assume yes
  -Force, --force         Reinstall even if the same version is already installed
  -Help, --help           Show this help message

Environment variables:
  FOLIO_VERSION           Version to install when using 'irm ... | iex'
  FOLIO_YES=1             Non-interactive mode (same as -Yes)
  FOLIO_ARCHIVE           Local .zip archive path (testing hook)
  FOLIO_SHA256SUMS        Local SHA256SUMS file for FOLIO_ARCHIVE (testing hook)
  FOLIO_PREFIX            Override install root directory (testing hook)
  FOLIO_SKIP_DEPS=1       Skip installing uv/WebView2 and running uv sync (testing hook)
"@
    }

    # --- Argument normalization (supports both PowerShell -Switch and POSIX --flag) ---

    $cmd = $RawCommand
    $ver = $RawVersion
    $doPurge = $RawPurge
    $assumeYes = $RawYes -or (Test-TruthyEnv $env:FOLIO_YES)
    $doForce = $RawForce
    $showHelp = $RawHelp
    $skipDeps = Test-TruthyEnv $env:FOLIO_SKIP_DEPS

    $tokens = New-Object System.Collections.Generic.List[string]
    if (-not [string]::IsNullOrWhiteSpace($cmd) -and $cmd.StartsWith('-')) {
        $tokens.Add($cmd)
        $cmd = 'install'
    }
    if ($null -ne $RawExtraArgs) {
        foreach ($arg in $RawExtraArgs) {
            if ($null -ne $arg -and $arg -ne '') {
                $tokens.Add($arg)
            }
        }
    }

    $i = 0
    while ($i -lt $tokens.Count) {
        $tok = $tokens[$i]
        switch -Regex ($tok) {
            '^--version$' {
                if (($i + 1) -ge $tokens.Count) {
                    throw "Option '--version' requires a version value."
                }
                $i++
                $ver = $tokens[$i]
            }
            '^--version=(.+)$' {
                $ver = $Matches[1]
            }
            '^--purge$' {
                $doPurge = $true
            }
            '^--yes$' {
                $assumeYes = $true
            }
            '^--force$' {
                $doForce = $true
            }
            '^(--help|-h|-\?)$' {
                $showHelp = $true
            }
            '^(install|update|uninstall|doctor|help)$' {
                if ($cmd -eq 'install') {
                    $cmd = $tok
                } else {
                    throw "Unexpected argument '$tok'."
                }
            }
            default {
                throw "Unknown argument '$tok'. Run with -Help to see usage."
            }
        }
        $i++
    }

    if ([string]::IsNullOrWhiteSpace($cmd)) {
        $cmd = 'install'
    }
    $cmd = $cmd.ToLowerInvariant()

    if ($showHelp -or $cmd -eq 'help') {
        Show-Usage
        return
    }

    if ($cmd -notin @('install', 'update', 'uninstall', 'doctor')) {
        throw "Unknown command '$cmd'. Expected one of: install, update, uninstall, doctor."
    }

    if ([string]::IsNullOrWhiteSpace($ver) -and -not [string]::IsNullOrWhiteSpace($env:FOLIO_VERSION)) {
        $ver = $env:FOLIO_VERSION
    }
    if (-not [string]::IsNullOrWhiteSpace($ver)) {
        $ver = $ver.Trim() -replace '^v', ''
    }

    # --- Paths ---

    $HasPrefix = -not [string]::IsNullOrWhiteSpace($env:FOLIO_PREFIX)
    if ($HasPrefix) {
        $InstallRoot = $env:FOLIO_PREFIX
    } elseif ($OnWindows) {
        if ([string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) {
            throw "LOCALAPPDATA environment variable is not set. Set FOLIO_PREFIX to choose an install directory."
        }
        $InstallRoot = Join-Path (Join-Path $env:LOCALAPPDATA 'Programs') 'Folio'
    } else {
        $InstallRoot = Join-Path (Join-Path $HOME '.local/share') 'folio'
    }

    $VersionsDir = Join-Path $InstallRoot 'versions'
    $CurrentDir = Join-Path $InstallRoot 'current'
    $CurrentBinDir = Join-Path $CurrentDir 'bin'
    $CurrentVersionFile = Join-Path $CurrentDir 'VERSION'
    $CurrentEngineDir = Join-Path $CurrentDir 'engine'

    if ($HasPrefix) {
        $ShortcutDir = Join-Path $InstallRoot 'applications'
    } elseif ($OnWindows) {
        $ShortcutDir = [Environment]::GetFolderPath('Programs')
    } else {
        $ShortcutDir = Join-Path (Join-Path $HOME '.local/share') 'applications'
    }
    $ShortcutPath = Join-Path $ShortcutDir 'Folio.lnk'

    if (-not [string]::IsNullOrWhiteSpace($env:APPDATA)) {
        $ConfigDir = Join-Path $env:APPDATA 'folio'
    } elseif (-not [string]::IsNullOrWhiteSpace($env:XDG_CONFIG_HOME)) {
        $ConfigDir = Join-Path $env:XDG_CONFIG_HOME 'folio'
    } else {
        $ConfigDir = Join-Path (Join-Path $HOME '.config') 'folio'
    }
    $ConfigFile = Join-Path $ConfigDir 'config.toml'

    # --- Utility helpers ---

    function Read-Confirmation([string]$Prompt, [bool]$DefaultYes = $true) {
        if ($assumeYes) {
            return $true
        }
        $suffix = if ($DefaultYes) { '[Y/n]' } else { '[y/N]' }
        try {
            $answer = Read-Host "$Prompt $suffix"
        } catch {
            return $DefaultYes
        }
        if ([string]::IsNullOrWhiteSpace($answer)) {
            return $DefaultYes
        }
        return ($answer.Trim() -match '^(?i:y|yes)$')
    }

    function Write-Utf8NoBom([string]$Path, [string]$Content) {
        $parent = Split-Path -Parent $Path
        if (-not [string]::IsNullOrEmpty($parent) -and -not (Test-Path -LiteralPath $parent)) {
            New-Item -ItemType Directory -Path $parent -Force | Out-Null
        }
        $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
        [IO.File]::WriteAllText($Path, $Content, $utf8NoBom)
    }

    function Format-TomlString([string]$Value) {
        if ($Value.IndexOf("'") -lt 0 -and $Value -notmatch '[\r\n]') {
            return "'$Value'"
        }
        $escaped = $Value.Replace('\', '\\').Replace('"', '\"').Replace("`r", '\r').Replace("`n", '\n')
        return "`"$escaped`""
    }

    function ConvertTo-SemVer([string]$Raw) {
        $clean = $Raw.Trim() -replace '^v', ''
        $clean = ($clean -split '\+', 2)[0]
        $parts = $clean -split '-', 2
        $core = $parts[0]
        $pre = if ($parts.Count -gt 1) { $parts[1] } else { '' }

        $nums = $core -split '\.'
        if ($nums.Count -eq 2) {
            $core = "$($nums[0]).$($nums[1]).0"
        } elseif ($nums.Count -eq 1) {
            $core = "$($nums[0]).0.0"
        }

        try {
            $vObj = [version]$core
        } catch {
            throw "Invalid semantic version '$Raw'."
        }

        return [PSCustomObject]@{
            Raw        = $Raw.Trim() -replace '^v', ''
            Base       = $vObj
            Prerelease = $pre
        }
    }

    function Compare-SemVer([string]$A, [string]$B) {
        $va = ConvertTo-SemVer $A
        $vb = ConvertTo-SemVer $B

        $baseCmp = $va.Base.CompareTo($vb.Base)
        if ($baseCmp -ne 0) {
            return $baseCmp
        }
        if ([string]::IsNullOrEmpty($va.Prerelease) -and [string]::IsNullOrEmpty($vb.Prerelease)) {
            return 0
        }
        if ([string]::IsNullOrEmpty($va.Prerelease)) {
            return 1
        }
        if ([string]::IsNullOrEmpty($vb.Prerelease)) {
            return -1
        }
        return [string]::Compare($va.Prerelease, $vb.Prerelease, [StringComparison]::Ordinal)
    }

    function Get-InstalledVersion {
        if (-not (Test-Path -LiteralPath $CurrentVersionFile)) {
            return $null
        }
        $text = (Get-Content -LiteralPath $CurrentVersionFile -Raw -ErrorAction SilentlyContinue)
        if ([string]::IsNullOrWhiteSpace($text)) {
            return $null
        }
        return ($text.Trim() -replace '^v', '')
    }

    function Get-LatestVersion([int]$TimeoutSec = 20) {
        $headers = @{
            'User-Agent' = $UserAgent
            'Accept'     = 'application/vnd.github+json'
        }

        # 1. Try GitHub REST API
        try {
            $resp = Invoke-RestMethod -Uri $ApiLatestUrl -Headers $headers -TimeoutSec $TimeoutSec @UseBasicParsingArgs
            if ($null -ne $resp -and -not [string]::IsNullOrWhiteSpace($resp.tag_name)) {
                return ($resp.tag_name.Trim() -replace '^v', '')
            }
        } catch {
            # Fall back to redirect resolution (e.g. when rate-limited)
        }

        # 2. Fallback: resolve https://github.com/<repo>/releases/latest redirect
        try {
            $req = [System.Net.HttpWebRequest]::Create($WebLatestUrl)
            $req.UserAgent = $UserAgent
            $req.AllowAutoRedirect = $false
            $req.Timeout = $TimeoutSec * 1000
            $req.Method = 'HEAD'
            $webResp = $null
            try {
                $webResp = $req.GetResponse()
                $location = $webResp.Headers['Location']
            } catch [System.Net.WebException] {
                if ($null -ne $_.Exception.Response) {
                    $location = $_.Exception.Response.Headers['Location']
                } else {
                    throw
                }
            } finally {
                if ($null -ne $webResp) {
                    $webResp.Close()
                }
            }

            if (-not [string]::IsNullOrWhiteSpace($location) -and $location -match '/releases/tag/v?([^/?#]+)$') {
                return $Matches[1]
            }
        } catch {
            throw "Could not determine latest Folio release from GitHub ($ApiLatestUrl or $WebLatestUrl): $($_.Exception.Message)"
        }

        throw "Could not determine latest Folio release from GitHub. Specify a version with -Version or check your network connection."
    }

    function Invoke-DownloadFile([string]$Url, [string]$OutFile) {
        $prevProgress = $global:ProgressPreference
        $global:ProgressPreference = 'SilentlyContinue'
        try {
            $headers = @{ 'User-Agent' = $UserAgent }
            Invoke-WebRequest -Uri $Url -OutFile $OutFile -Headers $headers -TimeoutSec 120 @UseBasicParsingArgs
        } finally {
            $global:ProgressPreference = $prevProgress
        }
    }

    function Test-ArchiveChecksum([string]$ArchivePath, [string]$ChecksumsPath) {
        if (-not (Test-Path -LiteralPath $ChecksumsPath)) {
            throw "Checksums file not found: $ChecksumsPath"
        }

        $fileName = [IO.Path]::GetFileName($ArchivePath)
        $expectedHash = $null
        foreach ($line in (Get-Content -LiteralPath $ChecksumsPath)) {
            if ($line -match '^\s*([0-9a-fA-F]{64})\s+\*?(.+?)\s*$') {
                $hash = $Matches[1]
                $entryName = [IO.Path]::GetFileName($Matches[2].Trim())
                if ($entryName -ieq $fileName) {
                    $expectedHash = $hash
                    break
                }
            }
        }

        if ([string]::IsNullOrEmpty($expectedHash)) {
            throw "No SHA256 entry for '$fileName' found in '$ChecksumsPath'."
        }

        $actualHash = (Get-FileHash -LiteralPath $ArchivePath -Algorithm SHA256).Hash
        if ($actualHash -ine $expectedHash) {
            throw "SHA256 mismatch for '$fileName'. Expected $expectedHash, got $actualHash. Aborting without modifying installation."
        }

        Write-Ok "Verified SHA256 checksum ($fileName)"
    }

    function Remove-DirIfEmpty([string]$Dir, [string]$Label) {
        if (-not (Test-Path -LiteralPath $Dir)) {
            return $false
        }
        $item = Get-Item -LiteralPath $Dir -Force
        if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
            Write-Info "Kept $Label ($Dir is a symlink/junction)."
            return $false
        }
        $remaining = @(Get-ChildItem -LiteralPath $Dir -Force -ErrorAction SilentlyContinue)
        if ($remaining.Count -eq 0) {
            Remove-Item -LiteralPath $Dir -Force
            Write-Ok "Removed empty ${Label}: $Dir"
            return $true
        }
        Write-Info "Kept $Label ($Dir contains other files)."
        return $false
    }

    function Test-IsOurVersionEntry([System.IO.FileSystemInfo]$Entry) {
        if ($null -eq $Entry -or -not $Entry.PSIsContainer) {
            return $false
        }
        if (($Entry.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
            return $false
        }
        if ($Entry.Name -like '.staging-*' -or $Entry.Name -like '.old-*') {
            return $true
        }
        if ($Entry.Name -match '^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?$') {
            $verFile = Join-Path $Entry.FullName 'VERSION'
            $binFile = Join-Path (Join-Path $Entry.FullName 'bin') 'folio.exe'
            if ((Test-Path -LiteralPath $verFile) -and (Test-Path -LiteralPath $binFile)) {
                return $true
            }
        }
        return $false
    }

    # Folders are moved with [IO.Directory]::Move: Move-Item falls back to copying
    # and deleting file by file, which leaves half a version when one is in use.
    function Remove-OurVersionEntry([System.IO.FileSystemInfo]$Entry) {
        if ($Entry.Name -like '.staging-*' -or $Entry.Name -like '.old-*') {
            Remove-Item -LiteralPath $Entry.FullName -Recurse -Force
            return
        }
        $parent = Split-Path -Parent $Entry.FullName
        $tombstone = Join-Path $parent (".old-$($Entry.Name)-" + [Guid]::NewGuid().ToString('N').Substring(0, 8))
        [IO.Directory]::Move($Entry.FullName, $tombstone)
        Remove-Item -LiteralPath $tombstone -Recurse -Force
    }

    function Test-PathUnderDir([string]$Candidate, [string]$BaseDir) {
        if ([string]::IsNullOrWhiteSpace($Candidate) -or [string]::IsNullOrWhiteSpace($BaseDir)) {
            return $false
        }
        $candNorm = Format-PathEntry $Candidate
        $baseNorm = Format-PathEntry $BaseDir
        $sep = [string][IO.Path]::DirectorySeparatorChar
        $prefix = if ($baseNorm.EndsWith($sep)) { $baseNorm } else { "$baseNorm$sep" }
        if ($OnWindows) {
            if ($candNorm.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) {
                return $true
            }
        } else {
            if ($candNorm.StartsWith($prefix, [StringComparison]::Ordinal)) {
                return $true
            }
        }
        try {
            $candReal = (Resolve-Path -LiteralPath $Candidate -ErrorAction Stop).Path
            $baseReal = (Resolve-Path -LiteralPath $BaseDir -ErrorAction Stop).Path
            $candRealNorm = Format-PathEntry $candReal
            $baseRealNorm = Format-PathEntry $baseReal
            $realPrefix = if ($baseRealNorm.EndsWith($sep)) { $baseRealNorm } else { "$baseRealNorm$sep" }
            if ($OnWindows) {
                return $candRealNorm.StartsWith($realPrefix, [StringComparison]::OrdinalIgnoreCase)
            }
            return $candRealNorm.StartsWith($realPrefix, [StringComparison]::Ordinal)
        } catch {
            return $false
        }
    }

    function Sync-CliCommand([string]$BinDir, [bool]$ForceRecreate = $false) {
        $folioExe = Join-Path $BinDir 'folio.exe'
        $folioPdfExe = Join-Path $BinDir 'folio-pdf.exe'
        $legacyShim = Join-Path $BinDir 'folio-pdf.cmd'

        if (Test-Path -LiteralPath $legacyShim) {
            Remove-Item -LiteralPath $legacyShim -Force
            Write-Ok "Removed leftover shim: $legacyShim"
        }

        if (-not (Test-Path -LiteralPath $folioExe)) {
            return
        }

        if ($ForceRecreate -and (Test-Path -LiteralPath $folioPdfExe)) {
            Remove-Item -LiteralPath $folioPdfExe -Force
        }

        if (-not (Test-Path -LiteralPath $folioPdfExe)) {
            $linked = $false
            try {
                New-Item -ItemType HardLink -Path $folioPdfExe -Target $folioExe -Force | Out-Null
                $linked = $true
            } catch {
                $linked = $false
            }
            if ($linked) {
                Write-Ok "Linked CLI command: $folioPdfExe -> $folioExe"
            } else {
                Copy-Item -LiteralPath $folioExe -Destination $folioPdfExe -Force
                Write-Ok "Copied CLI command: $folioPdfExe"
            }
        }
    }

    function Remove-DirectoryOrLink([string]$Path) {
        if (-not (Test-Path -LiteralPath $Path)) {
            return
        }
        $item = Get-Item -LiteralPath $Path -Force
        if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
            # Safe removal of junction/symlink in PS 5.1 & PS 7 without touching target contents
            [IO.Directory]::Delete($Path, $false)
        } else {
            Remove-Item -LiteralPath $Path -Recurse -Force
        }
    }

    function Stop-RunningFolioApp {
        $procs = @(Get-Process -Name 'folio-app' -ErrorAction SilentlyContinue)
        if ($procs.Count -eq 0) {
            return
        }

        Write-Warn "Folio desktop app (folio-app.exe) is currently running ($($procs.Count) process(es))."
        if (-not (Read-Confirmation "Stop folio-app.exe to continue?" $true)) {
            throw "Folio desktop app is still running. Close Folio and re-run the installer."
        }

        foreach ($p in $procs) {
            try {
                if (-not $p.HasExited) {
                    $null = $p.CloseMainWindow()
                }
            } catch {
                # Ignore and fall through to force stop if still alive
            }
        }

        $deadline = (Get-Date).AddSeconds(5)
        while ((Get-Date) -lt $deadline) {
            $alive = @(Get-Process -Name 'folio-app' -ErrorAction SilentlyContinue)
            if ($alive.Count -eq 0) {
                break
            }
            Start-Sleep -Milliseconds 250
        }

        $stillAlive = @(Get-Process -Name 'folio-app' -ErrorAction SilentlyContinue)
        if ($stillAlive.Count -gt 0) {
            foreach ($p in $stillAlive) {
                try {
                    Stop-Process -Id $p.Id -Force -ErrorAction Stop
                } catch {
                    throw "Failed to stop running folio-app.exe (PID $($p.Id)). Close Folio manually and retry."
                }
            }
            Start-Sleep -Milliseconds 500
        }

        Write-Ok "Stopped running folio-app.exe"
    }

    function Set-CurrentLink([string]$TargetVersionDir) {
        $backupPath = "$CurrentDir.previous"
        $oldLinkTarget = $null
        $movedPlainDir = $false

        if (Test-Path -LiteralPath $backupPath) {
            Remove-DirectoryOrLink $backupPath
        }

        if (Test-Path -LiteralPath $CurrentDir) {
            $curItem = Get-Item -LiteralPath $CurrentDir -Force
            if (($curItem.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
                # Record previous target and remove junction/symlink directly (avoids PS 5.1 Move-Item junction issues)
                if ($null -ne $curItem.Target) {
                    $oldLinkTarget = if ($curItem.Target -is [array]) { [string]$curItem.Target[0] } else { [string]$curItem.Target }
                }
                try {
                    [IO.Directory]::Delete($CurrentDir, $false)
                } catch {
                    throw "Cannot replace '$CurrentDir' (files may be in use by folio.exe or folio-app.exe). Close all Folio windows/terminals and retry. Details: $($_.Exception.Message)"
                }
            } else {
                try {
                    [IO.Directory]::Move($CurrentDir, $backupPath)
                    $movedPlainDir = $true
                } catch {
                    throw "Cannot replace '$CurrentDir' (files may be in use by folio.exe or folio-app.exe). Close all Folio windows/terminals and retry. Details: $($_.Exception.Message)"
                }
            }
        }

        try {
            $linked = $false
            if ($OnWindows) {
                try {
                    New-Item -ItemType Junction -Path $CurrentDir -Target $TargetVersionDir -Force | Out-Null
                    $linked = $true
                } catch {
                    # Non-NTFS or restricted filesystem: fall back to a plain directory copy
                    $linked = $false
                }
            } else {
                New-Item -ItemType SymbolicLink -Path $CurrentDir -Target $TargetVersionDir -Force | Out-Null
                $linked = $true
            }

            if (-not $linked) {
                Copy-Item -LiteralPath $TargetVersionDir -Destination $CurrentDir -Recurse -Force
            }
        } catch {
            # Roll back previous current link/folder if swap failed
            if (Test-Path -LiteralPath $CurrentDir) {
                try { Remove-DirectoryOrLink $CurrentDir } catch { }
            }
            if ($movedPlainDir -and (Test-Path -LiteralPath $backupPath)) {
                try { [IO.Directory]::Move($backupPath, $CurrentDir) } catch { }
            } elseif (-not [string]::IsNullOrEmpty($oldLinkTarget) -and (Test-Path -LiteralPath $oldLinkTarget)) {
                try {
                    if ($OnWindows) {
                        New-Item -ItemType Junction -Path $CurrentDir -Target $oldLinkTarget -Force | Out-Null
                    } else {
                        New-Item -ItemType SymbolicLink -Path $CurrentDir -Target $oldLinkTarget -Force | Out-Null
                    }
                } catch { }
            }
            throw "Failed to activate '$TargetVersionDir' at '$CurrentDir': $($_.Exception.Message)"
        }

        if ($movedPlainDir -and (Test-Path -LiteralPath $backupPath)) {
            try {
                Remove-DirectoryOrLink $backupPath
            } catch {
                Write-Warn "Could not remove temporary backup '$backupPath': $($_.Exception.Message)"
            }
        }
    }

    # --- Windows PATH & Registry helpers ---

    function Format-PathEntry([string]$Entry) {
        if ([string]::IsNullOrWhiteSpace($Entry)) {
            return ''
        }
        $trimmed = $Entry.Trim().Trim('"')
        if ($trimmed.Length -gt 3 -or (-not $OnWindows -and $trimmed.Length -gt 1)) {
            $trimmed = $trimmed.TrimEnd('\', '/')
        }
        return $trimmed
    }

    function Test-PathContainsDir([string]$PathString, [string]$Dir) {
        if ([string]::IsNullOrWhiteSpace($PathString)) {
            return $false
        }
        $targetNorm = Format-PathEntry $Dir
        $sep = [IO.Path]::PathSeparator
        foreach ($part in ($PathString -split [regex]::Escape($sep))) {
            $rawNorm = Format-PathEntry $part
            if ([string]::IsNullOrEmpty($rawNorm)) {
                continue
            }
            if ($OnWindows) {
                if ($rawNorm -ieq $targetNorm) {
                    return $true
                }
                $expandedNorm = Format-PathEntry ([Environment]::ExpandEnvironmentVariables($rawNorm))
                if ($expandedNorm -ieq $targetNorm) {
                    return $true
                }
            } else {
                if ($rawNorm -ceq $targetNorm) {
                    return $true
                }
            }
        }
        return $false
    }

    function Send-EnvironmentChangeBroadcast {
        if (-not $OnWindows) {
            return
        }
        try {
            if (-not ('FolioWin32.NativeMethods' -as [type])) {
                $signature = @'
[DllImport("user32.dll", SetLastError = true, CharSet = CharSet.Auto)]
public static extern IntPtr SendMessageTimeout(
    IntPtr hWnd, uint Msg, UIntPtr wParam, string lParam,
    uint fuFlags, uint uTimeout, out UIntPtr lpdwResult);
'@
                Add-Type -MemberDefinition $signature -Name 'NativeMethods' -Namespace 'FolioWin32' -ErrorAction Stop
            }
            $HWND_BROADCAST = [IntPtr]0xffff
            $WM_SETTINGCHANGE = [uint32]0x001A
            $SMTO_ABORTIFHUNG = [uint32]0x0002
            $result = [UIntPtr]::Zero
            [void][FolioWin32.NativeMethods]::SendMessageTimeout(
                $HWND_BROADCAST, $WM_SETTINGCHANGE, [UIntPtr]::Zero, 'Environment',
                $SMTO_ABORTIFHUNG, 5000, [ref]$result
            )
        } catch {
            Write-Warn "Could not broadcast WM_SETTINGCHANGE: $($_.Exception.Message)"
        }
    }

    function Get-UserRegistryPathRaw {
        if (-not $OnWindows) {
            return ''
        }
        $regKey = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $false)
        if ($null -eq $regKey) {
            return ''
        }
        try {
            $val = $regKey.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
            if ($null -eq $val) { return '' }
            return [string]$val
        } finally {
            $regKey.Close()
        }
    }

    function Add-ToSessionPath([string]$Dir) {
        $sep = [IO.Path]::PathSeparator
        if (-not (Test-PathContainsDir $env:Path $Dir)) {
            if ([string]::IsNullOrEmpty($env:Path)) {
                $env:Path = $Dir
            } else {
                $env:Path = "$Dir$sep$env:Path"
            }
        }
    }

    function Remove-FromSessionPath([string]$Dir) {
        if ([string]::IsNullOrWhiteSpace($env:Path)) {
            return
        }
        $targetNorm = Format-PathEntry $Dir
        $sep = [IO.Path]::PathSeparator
        $kept = New-Object System.Collections.Generic.List[string]
        foreach ($part in ($env:Path -split [regex]::Escape($sep))) {
            if ([string]::IsNullOrWhiteSpace($part)) {
                continue
            }
            $norm = Format-PathEntry $part
            $match = if ($OnWindows) {
                ($norm -ieq $targetNorm) -or ((Format-PathEntry ([Environment]::ExpandEnvironmentVariables($norm))) -ieq $targetNorm)
            } else {
                ($norm -ceq $targetNorm)
            }
            if (-not $match) {
                $kept.Add($part)
            }
        }
        $env:Path = ($kept -join $sep)
    }

    function Add-ToUserPath([string]$Dir) {
        Add-ToSessionPath $Dir

        if (-not $OnWindows -or $HasPrefix) {
            if ($HasPrefix) {
                Write-Info "Skipped registry PATH update (FOLIO_PREFIX is set); updated current session PATH."
            }
            return
        }

        $regKey = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
        if ($null -eq $regKey) {
            $regKey = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment')
        }
        try {
            $rawPath = [string]$regKey.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
            $valueKind = [Microsoft.Win32.RegistryValueKind]::ExpandString
            if ($regKey.GetValueNames() -contains 'Path') {
                $existingKind = $regKey.GetValueKind('Path')
                if ($existingKind -eq [Microsoft.Win32.RegistryValueKind]::String -or
                    $existingKind -eq [Microsoft.Win32.RegistryValueKind]::ExpandString) {
                    $valueKind = $existingKind
                }
            }

            if (Test-PathContainsDir $rawPath $Dir) {
                Write-Ok "PATH already contains $Dir"
                return
            }

            $entries = @($rawPath -split ';' | Where-Object { -not [string]::IsNullOrWhiteSpace($_) })
            $entries += $Dir
            $newPath = $entries -join ';'

            $regKey.SetValue('Path', $newPath, $valueKind)
        } finally {
            $regKey.Close()
        }

        Send-EnvironmentChangeBroadcast
        Write-Ok "Added $Dir to user PATH (open a new terminal if another shell does not see 'folio-pdf')"
    }

    function Remove-FromUserPath([string]$Dir) {
        Remove-FromSessionPath $Dir

        if (-not $OnWindows -or $HasPrefix) {
            return
        }

        $regKey = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
        if ($null -eq $regKey) {
            return
        }
        $changed = $false
        try {
            if (-not ($regKey.GetValueNames() -contains 'Path')) {
                return
            }
            $rawPath = [string]$regKey.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
            $valueKind = $regKey.GetValueKind('Path')
            if ($valueKind -ne [Microsoft.Win32.RegistryValueKind]::String -and
                $valueKind -ne [Microsoft.Win32.RegistryValueKind]::ExpandString) {
                $valueKind = [Microsoft.Win32.RegistryValueKind]::ExpandString
            }

            $targetNorm = Format-PathEntry $Dir
            $kept = New-Object System.Collections.Generic.List[string]
            foreach ($part in ($rawPath -split ';')) {
                if ([string]::IsNullOrWhiteSpace($part)) {
                    continue
                }
                $norm = Format-PathEntry $part
                $expandedNorm = Format-PathEntry ([Environment]::ExpandEnvironmentVariables($norm))
                if (($norm -ieq $targetNorm) -or ($expandedNorm -ieq $targetNorm)) {
                    $changed = $true
                } else {
                    $kept.Add($part)
                }
            }

            if ($changed) {
                $regKey.SetValue('Path', ($kept -join ';'), $valueKind)
            }
        } finally {
            $regKey.Close()
        }

        if ($changed) {
            Send-EnvironmentChangeBroadcast
            Write-Ok "Removed $Dir from user PATH"
        }
    }

    function Update-SessionPathFromRegistry {
        if (-not $OnWindows) {
            return
        }
        $machinePath = [Environment]::GetEnvironmentVariable('Path', 'Machine')
        $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
        $extraCandidates = @(
            (Join-Path (Join-Path $env:USERPROFILE '.local') 'bin'),
            (Join-Path (Join-Path $env:USERPROFILE '.cargo') 'bin')
        ) | Where-Object { -not [string]::IsNullOrWhiteSpace($_) -and (Test-Path -LiteralPath $_) }

        $all = New-Object System.Collections.Generic.List[string]
        foreach ($source in @($userPath, $machinePath, $env:Path)) {
            if ([string]::IsNullOrWhiteSpace($source)) { continue }
            foreach ($entry in ($source -split ';')) {
                if ([string]::IsNullOrWhiteSpace($entry)) { continue }
                if (-not (Test-PathContainsDir ($all -join ';') $entry)) {
                    $all.Add($entry)
                }
            }
        }
        foreach ($cand in $extraCandidates) {
            if (-not (Test-PathContainsDir ($all -join ';') $cand)) {
                $all.Add($cand)
            }
        }
        $env:Path = ($all -join ';')
    }

    # --- Start Menu shortcut ---

    function Install-StartMenuShortcut {
        if (-not $OnWindows) {
            Write-Info "Skipped Start Menu shortcut (not running on Windows)."
            return
        }

        $appExe = Join-Path $CurrentBinDir 'folio-app.exe'
        if (-not (Test-Path -LiteralPath $appExe)) {
            Write-Warn "folio-app.exe not found at $appExe; skipping Start Menu shortcut."
            return
        }

        if (-not (Test-Path -LiteralPath $ShortcutDir)) {
            New-Item -ItemType Directory -Path $ShortcutDir -Force | Out-Null
        }

        $icoPath = Join-Path (Join-Path $CurrentDir 'share') 'folio.ico'
        $iconLocation = if (Test-Path -LiteralPath $icoPath) { "$icoPath,0" } else { "$appExe,0" }

        $wsh = New-Object -ComObject WScript.Shell
        try {
            $shortcut = $wsh.CreateShortcut($ShortcutPath)
            $shortcut.TargetPath = $appExe
            $shortcut.WorkingDirectory = $CurrentDir
            $shortcut.Description = 'Folio - Convert PDF articles to Obsidian Markdown'
            $shortcut.IconLocation = $iconLocation
            $shortcut.Save()
        } finally {
            try { [void][Runtime.InteropServices.Marshal]::ReleaseComObject($wsh) } catch { }
        }

        Write-Ok "Created Start Menu shortcut: $ShortcutPath"
    }

    function Uninstall-StartMenuShortcut {
        if (Test-Path -LiteralPath $ShortcutPath) {
            Remove-Item -LiteralPath $ShortcutPath -Force
            Write-Ok "Removed shortcut: $ShortcutPath"
        }
    }

    # --- Dependencies: uv & WebView2 ---

    function Get-UvInfo {
        $cmdInfo = Get-Command uv -ErrorAction SilentlyContinue
        if ($null -eq $cmdInfo) {
            return $null
        }
        $verText = ''
        try {
            $verText = (& $cmdInfo.Source --version 2>$null | Select-Object -First 1)
        } catch {
            $verText = ''
        }
        return [PSCustomObject]@{
            Path    = $cmdInfo.Source
            Version = if ($verText) { $verText.Trim() } else { 'unknown' }
        }
    }

    function Get-WebView2Version {
        if (-not $OnWindows) {
            return $null
        }
        $keys = @(
            "HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\$WebView2ClientGuid",
            "HKLM:\SOFTWARE\Microsoft\EdgeUpdate\Clients\$WebView2ClientGuid",
            "HKCU:\Software\Microsoft\EdgeUpdate\Clients\$WebView2ClientGuid",
            "HKCU:\Software\WOW6432Node\Microsoft\EdgeUpdate\Clients\$WebView2ClientGuid"
        )
        foreach ($key in $keys) {
            if (Test-Path -LiteralPath $key) {
                try {
                    $props = Get-ItemProperty -LiteralPath $key -Name 'pv' -ErrorAction SilentlyContinue
                    if ($null -ne $props -and -not [string]::IsNullOrWhiteSpace($props.pv) -and $props.pv -ne '0.0.0.0') {
                        return [string]$props.pv
                    }
                } catch {
                    # Continue checking remaining hives
                }
            }
        }
        return $null
    }

    function Initialize-Dependency([string]$TempDir) {
        Write-Header "Checking dependencies"

        # 1. uv + engine venv
        $uvInfo = Get-UvInfo
        if ($skipDeps) {
            if ($null -ne $uvInfo) {
                Write-Ok "uv: $($uvInfo.Version) ($($uvInfo.Path)) [FOLIO_SKIP_DEPS=1: skipping uv sync]"
            } else {
                Write-Warn "uv: not found (skipped installation because FOLIO_SKIP_DEPS=1)"
            }
        } else {
            if ($null -eq $uvInfo) {
                Write-Warn "uv is not installed (required for Folio's PDF image engine)."
                if ($OnWindows -and (Read-Confirmation "Install uv now via Astral's official installer?" $true)) {
                    Write-Info "Installing uv..."
                    & powershell -NoProfile -ExecutionPolicy ByPass -Command 'irm https://astral.sh/uv/install.ps1 | iex'
                    if ($LASTEXITCODE -ne 0) {
                        Write-Warn "uv installer exited with code $LASTEXITCODE. Install uv manually from https://docs.astral.sh/uv/getting-started/installation/"
                    } else {
                        Update-SessionPathFromRegistry
                        $uvInfo = Get-UvInfo
                        if ($null -ne $uvInfo) {
                            Write-Ok "Installed uv: $($uvInfo.Version)"
                        } else {
                            Write-Warn "uv was installed, but was not found on PATH yet. Open a new terminal and run: uv sync --project `"$CurrentEngineDir`" --frozen --no-dev"
                        }
                    }
                } else {
                    Write-Warn "Skipped uv installation. Install uv later and run: uv sync --project `"$CurrentEngineDir`" --frozen --no-dev"
                }
            } else {
                Write-Ok "uv: $($uvInfo.Version)"
            }

            if ($null -ne $uvInfo -and (Test-Path -LiteralPath (Join-Path $CurrentEngineDir 'pyproject.toml'))) {
                Write-Info "Syncing Python image engine (uv sync --project `"$CurrentEngineDir`" --frozen --no-dev)..."
                & $uvInfo.Path sync --project $CurrentEngineDir --frozen --no-dev
                if ($LASTEXITCODE -ne 0) {
                    Write-Warn "uv sync failed (exit code $LASTEXITCODE). Retry manually with: uv sync --project `"$CurrentEngineDir`" --frozen --no-dev"
                } else {
                    Write-Ok "Synced image engine environment"
                }
            }
        }

        # 2. WebView2 runtime (desktop app only; CLI works without it)
        if (-not $OnWindows) {
            Write-Info "WebView2 check skipped (not running on Windows)."
            return
        }

        $wv2 = Get-WebView2Version
        if ($null -ne $wv2) {
            Write-Ok "WebView2 runtime: $wv2"
            return
        }

        if ($skipDeps) {
            Write-Warn "WebView2 runtime: not found (skipped installation because FOLIO_SKIP_DEPS=1)"
            return
        }

        Write-Warn "Microsoft Edge WebView2 runtime was not found (required for the Folio desktop app; the CLI works without it)."
        if (Read-Confirmation "Download and install the WebView2 Evergreen runtime now?" $true) {
            $bootstrapper = Join-Path $TempDir 'MicrosoftEdgeWebview2Setup.exe'
            try {
                Write-Info "Downloading WebView2 bootstrapper..."
                Invoke-DownloadFile $WebView2BootstrapperUrl $bootstrapper
                Write-Info "Running WebView2 installer..."
                $proc = Start-Process -FilePath $bootstrapper -ArgumentList '/silent', '/install' -Wait -PassThru
                $wv2After = Get-WebView2Version
                if ($null -ne $wv2After) {
                    Write-Ok "Installed WebView2 runtime: $wv2After"
                } elseif ($proc.ExitCode -eq 0) {
                    Write-Ok "WebView2 installer completed."
                } else {
                    Write-Warn "WebView2 installer exited with code $($proc.ExitCode). You can install it manually from $WebView2BootstrapperUrl"
                }
            } catch {
                Write-Warn "WebView2 installation failed: $($_.Exception.Message). The Folio CLI is still installed; get WebView2 at $WebView2BootstrapperUrl"
            }
        } else {
            Write-Info "Skipped WebView2 installation. The Folio CLI is ready to use; install WebView2 later from $WebView2BootstrapperUrl for the desktop app."
        }
    }

    # --- Config setup ---

    function Initialize-Config {
        if (Test-Path -LiteralPath $ConfigFile) {
            Write-Ok "Config exists: $ConfigFile"
            return
        }

        if ($assumeYes) {
            Write-Info "No config file yet at $ConfigFile (create it with: vault = 'C:\path\to\Obsidian')"
            return
        }

        Write-Header "Configuration"
        try {
            $vaultInput = Read-Host "Obsidian vault path for $ConfigFile (leave empty to skip)"
        } catch {
            return
        }

        if ([string]::IsNullOrWhiteSpace($vaultInput)) {
            Write-Info "Skipped creating $ConfigFile (you can pass --vault on the CLI or create it later)."
            return
        }

        $vaultPath = $vaultInput.Trim().Trim('"').Trim("'")
        $tomlVault = Format-TomlString $vaultPath
        $content = "vault = $tomlVault`n"
        Write-Utf8NoBom $ConfigFile $content
        Write-Ok "Created config: $ConfigFile"
    }

    function Get-ConfiguredVault([string]$Path) {
        if (-not (Test-Path -LiteralPath $Path)) {
            return $null
        }
        foreach ($line in (Get-Content -LiteralPath $Path -ErrorAction SilentlyContinue)) {
            if ($line -match '^\s*vault\s*=\s*''([^'']*)''') {
                return $Matches[1]
            }
            if ($line -match '^\s*vault\s*=\s*"((?:[^"\\]|\\.)*)"') {
                $raw = $Matches[1]
                return $raw.Replace('\\', '\').Replace('\"', '"')
            }
        }
        return $null
    }

    # --- Archive preparation & installation core ---

    function Expand-ReleaseArchive([string]$ArchivePath, [string]$ExtractDir, [string]$ExpectedVersion) {
        $prevProgress = $global:ProgressPreference
        $global:ProgressPreference = 'SilentlyContinue'
        try {
            Expand-Archive -LiteralPath $ArchivePath -DestinationPath $ExtractDir -Force
        } finally {
            $global:ProgressPreference = $prevProgress
        }

        $topDirs = @(Get-ChildItem -LiteralPath $ExtractDir -Directory)
        if ($topDirs.Count -ne 1) {
            throw "Invalid archive layout: expected a single top-level 'folio-<V>' directory, found $($topDirs.Count)."
        }

        $rootFolder = $topDirs[0]
        $versionFile = Join-Path $rootFolder.FullName 'VERSION'
        if (-not (Test-Path -LiteralPath $versionFile)) {
            throw "Invalid archive layout: missing VERSION file inside '$($rootFolder.Name)'."
        }

        $archiveVersion = (Get-Content -LiteralPath $versionFile -Raw).Trim() -replace '^v', ''
        if ([string]::IsNullOrWhiteSpace($archiveVersion)) {
            throw "Invalid archive: VERSION file is empty."
        }

        if (-not [string]::IsNullOrWhiteSpace($ExpectedVersion) -and $archiveVersion -ne $ExpectedVersion) {
            throw "Archive VERSION '$archiveVersion' does not match requested version '$ExpectedVersion'."
        }

        $expectedDirName = "folio-$archiveVersion"
        if ($rootFolder.Name -ne $expectedDirName) {
            throw "Invalid archive layout: expected top-level folder '$expectedDirName', found '$($rootFolder.Name)'."
        }

        $cliBin = Join-Path (Join-Path $rootFolder.FullName 'bin') 'folio.exe'
        if (-not (Test-Path -LiteralPath $cliBin)) {
            throw "Invalid archive layout: missing 'bin\folio.exe' inside '$expectedDirName'."
        }

        return [PSCustomObject]@{
            Version      = $archiveVersion
            ExtractedDir = $rootFolder.FullName
        }
    }

    function Invoke-InstallOrUpdate([bool]$IsUpdate) {
        $installedVersion = Get-InstalledVersion
        $localArchive = $env:FOLIO_ARCHIVE
        $localChecksums = $env:FOLIO_SHA256SUMS

        if ($IsUpdate -and [string]::IsNullOrEmpty($installedVersion)) {
            throw "Folio is not installed in '$InstallRoot'. Run 'install' first."
        }

        $tempDir = Join-Path ([IO.Path]::GetTempPath()) ("folio-install-" + [Guid]::NewGuid().ToString('N'))
        New-Item -ItemType Directory -Path $tempDir -Force | Out-Null

        try {
            $archivePath = $null
            $targetVersion = $null

            if (-not [string]::IsNullOrWhiteSpace($localArchive)) {
                if (-not (Test-Path -LiteralPath $localArchive)) {
                    throw "FOLIO_ARCHIVE file not found: $localArchive"
                }
                $archivePath = (Resolve-Path -LiteralPath $localArchive).Path

                Write-Header "Using local archive"
                Write-Info $archivePath

                if (-not [string]::IsNullOrWhiteSpace($localChecksums)) {
                    Test-ArchiveChecksum $archivePath $localChecksums
                } else {
                    Write-Warn "FOLIO_SHA256SUMS is not set; skipping SHA256 verification for local archive."
                }

                $extractDir = Join-Path $tempDir 'extract'
                $extracted = Expand-ReleaseArchive $archivePath $extractDir $ver
                $targetVersion = $extracted.Version
                $sourceDir = $extracted.ExtractedDir
            } else {
                Write-Header $(if ($IsUpdate) { "Checking for updates" } else { "Resolving Folio release" })

                if ($IsUpdate -or [string]::IsNullOrWhiteSpace($ver)) {
                    $targetVersion = Get-LatestVersion
                    Write-Info "Latest release: $targetVersion"
                } else {
                    $targetVersion = $ver
                    Write-Info "Requested version: $targetVersion"
                }

                # Early short-circuit before downloading if already up to date / already installed
                if ($IsUpdate -and -not [string]::IsNullOrEmpty($installedVersion)) {
                    $cmp = Compare-SemVer $targetVersion $installedVersion
                    if ($cmp -le 0 -and -not $doForce) {
                        Sync-CliCommand $CurrentBinDir $false
                        Write-Ok "Folio $installedVersion is already up to date."
                        return
                    }
                    Write-Info "Updating Folio $installedVersion -> $targetVersion"
                } elseif (-not $IsUpdate -and -not [string]::IsNullOrEmpty($installedVersion) -and $installedVersion -eq $targetVersion -and -not $doForce) {
                    Sync-CliCommand $CurrentBinDir $false
                    Write-Ok "Folio $targetVersion is already installed. Use -Force to reinstall."
                    return
                }

                $assetName = "folio-$targetVersion-$TargetTriple.zip"
                $assetUrl = "$DownloadBaseUrl/v$targetVersion/$assetName"
                $sumsUrl = "$DownloadBaseUrl/v$targetVersion/SHA256SUMS"

                $archivePath = Join-Path $tempDir $assetName
                $sumsPath = Join-Path $tempDir 'SHA256SUMS'

                Write-Header "Downloading Folio $targetVersion"
                Write-Info $assetUrl
                Invoke-DownloadFile $assetUrl $archivePath
                Invoke-DownloadFile $sumsUrl $sumsPath

                Test-ArchiveChecksum $archivePath $sumsPath

                $extractDir = Join-Path $tempDir 'extract'
                $extracted = Expand-ReleaseArchive $archivePath $extractDir $targetVersion
                $sourceDir = $extracted.ExtractedDir
            }

            # Version comparison check for FOLIO_ARCHIVE flow (where version is only known after reading VERSION)
            if (-not [string]::IsNullOrWhiteSpace($localArchive)) {
                if ($IsUpdate -and -not [string]::IsNullOrEmpty($installedVersion)) {
                    $cmp = Compare-SemVer $targetVersion $installedVersion
                    if ($cmp -le 0 -and -not $doForce) {
                        Sync-CliCommand $CurrentBinDir $false
                        Write-Ok "Folio $installedVersion is already up to date (archive is $targetVersion)."
                        return
                    }
                    Write-Info "Updating Folio $installedVersion -> $targetVersion"
                } elseif (-not $IsUpdate -and -not [string]::IsNullOrEmpty($installedVersion) -and $installedVersion -eq $targetVersion -and -not $doForce) {
                    Sync-CliCommand $CurrentBinDir $false
                    Write-Ok "Folio $targetVersion is already installed. Use -Force to reinstall."
                    return
                }
            }

            Write-Header "Installing Folio $targetVersion"

            if (-not (Test-Path -LiteralPath $VersionsDir)) {
                New-Item -ItemType Directory -Path $VersionsDir -Force | Out-Null
            }

            Stop-RunningFolioApp

            $versionDir = Join-Path $VersionsDir $targetVersion
            $stagingDir = Join-Path $VersionsDir (".staging-$targetVersion-" + [Guid]::NewGuid().ToString('N').Substring(0, 8))

            # Copy extracted files into staging inside versions/ first
            Copy-Item -LiteralPath $sourceDir -Destination $stagingDir -Recurse -Force
            Sync-CliCommand (Join-Path $stagingDir 'bin') $true

            # If reinstalling the same version, release current junction first before replacing versionDir
            $oldVersionBackup = $null
            $removedCurrentLink = $false
            $previousCurrentTarget = $null
            if (Test-Path -LiteralPath $versionDir) {
                $oldVersionBackup = Join-Path $VersionsDir (".old-$targetVersion-" + [Guid]::NewGuid().ToString('N').Substring(0, 8))
                if (Test-Path -LiteralPath $CurrentDir) {
                    $curItem = Get-Item -LiteralPath $CurrentDir -Force
                    if (($curItem.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
                        if ($null -ne $curItem.Target) {
                            $previousCurrentTarget = if ($curItem.Target -is [array]) { [string]$curItem.Target[0] } else { [string]$curItem.Target }
                        }
                        [IO.Directory]::Delete($CurrentDir, $false)
                        $removedCurrentLink = $true
                    }
                }
                try {
                    [IO.Directory]::Move($versionDir, $oldVersionBackup)
                } catch {
                    $restoreTarget = if (-not [string]::IsNullOrEmpty($previousCurrentTarget) -and (Test-Path -LiteralPath $previousCurrentTarget)) {
                        $previousCurrentTarget
                    } else {
                        $versionDir
                    }
                    if ($removedCurrentLink -and (Test-Path -LiteralPath $restoreTarget)) {
                        try { Set-CurrentLink $restoreTarget } catch { }
                    }
                    try { Remove-DirectoryOrLink $stagingDir } catch { }
                    throw "Cannot replace existing version directory '$versionDir' (files may be in use). Close Folio and retry. Details: $($_.Exception.Message)"
                }
            }

            try {
                [IO.Directory]::Move($stagingDir, $versionDir)
                Set-CurrentLink $versionDir
            } catch {
                # Restore old version directory on failure
                if (-not (Test-Path -LiteralPath $versionDir) -and $null -ne $oldVersionBackup -and (Test-Path -LiteralPath $oldVersionBackup)) {
                    try { [IO.Directory]::Move($oldVersionBackup, $versionDir) } catch { }
                    try { Set-CurrentLink $versionDir } catch { }
                }
                if (Test-Path -LiteralPath $stagingDir) {
                    try { Remove-DirectoryOrLink $stagingDir } catch { }
                }
                throw
            }

            Write-Ok "Activated Folio $targetVersion at $CurrentDir"

            # Clean up old version backup and older version folders after swap succeeds
            if ($null -ne $oldVersionBackup -and (Test-Path -LiteralPath $oldVersionBackup)) {
                try { Remove-Item -LiteralPath $oldVersionBackup -Recurse -Force } catch { Write-Warn "Could not remove old backup '$oldVersionBackup'." }
            }

            foreach ($dir in @(Get-ChildItem -LiteralPath $VersionsDir -Directory -Force)) {
                if ($dir.Name -ne $targetVersion -and (Test-IsOurVersionEntry $dir)) {
                    try {
                        Remove-OurVersionEntry $dir
                        Write-Info "Removed old version: $($dir.Name)"
                    } catch {
                        Write-Warn "Could not delete old version '$($dir.Name)': $($_.Exception.Message)"
                    }
                }
            }

            # Dependencies (uv + engine venv + WebView2)
            Initialize-Dependency $tempDir

            # PATH + Start Menu shortcut + Config
            Write-Header "Configuring environment"
            Add-ToUserPath $CurrentBinDir
            Install-StartMenuShortcut
            if (-not $IsUpdate) {
                Initialize-Config
            }

            Write-Host ""
            Write-Ok "Folio $targetVersion is ready."
        } finally {
            if (Test-Path -LiteralPath $tempDir) {
                Remove-Item -LiteralPath $tempDir -Recurse -Force -ErrorAction SilentlyContinue
            }
        }
    }

    function Invoke-Doctor {
        Write-Header "Folio doctor"
        $missingRequired = $false

        # 1. Installed version & binaries
        $installed = Get-InstalledVersion
        $cliExe = Join-Path $CurrentBinDir 'folio.exe'
        $cliPdfExe = Join-Path $CurrentBinDir 'folio-pdf.exe'
        $legacyShim = Join-Path $CurrentBinDir 'folio-pdf.cmd'
        $appExe = Join-Path $CurrentBinDir 'folio-app.exe'

        if (-not [string]::IsNullOrEmpty($installed) -and (Test-Path -LiteralPath $cliExe)) {
            Write-Ok "Installed version: $installed ($CurrentDir)"
        } elseif (-not [string]::IsNullOrEmpty($installed)) {
            Write-Fail "Installed version: $installed, but missing binary $cliExe"
            $missingRequired = $true
        } else {
            Write-Fail "Installed version: not installed (expected $CurrentVersionFile)"
            $missingRequired = $true
        }

        if (Test-Path -LiteralPath $cliPdfExe) {
            Write-Ok "CLI command: $cliPdfExe"
        } elseif (Test-Path -LiteralPath $cliExe) {
            Write-Warn "CLI command: missing $cliPdfExe (run 'install' or 'update' to create it)"
        }

        if (Test-Path -LiteralPath $legacyShim) {
            Write-Warn "Legacy shim present: $legacyShim (run 'install' or 'update' to remove it)"
        }

        if (Test-Path -LiteralPath $appExe) {
            Write-Ok "Desktop app: $appExe"
        } else {
            Write-Warn "Desktop app: not found at $appExe"
        }

        # 2. Latest version
        try {
            $latest = Get-LatestVersion 8
            if (-not [string]::IsNullOrEmpty($installed)) {
                $cmp = Compare-SemVer $latest $installed
                if ($cmp -gt 0) {
                    Write-Warn "Latest release: $latest (update available: run 'update')"
                } else {
                    Write-Ok "Latest release: $latest (up to date)"
                }
            } else {
                Write-Info "Latest release: $latest"
            }
        } catch {
            Write-Warn "Latest release: unavailable ($($_.Exception.Message))"
        }

        # 3. uv
        $uvInfo = Get-UvInfo
        if ($null -ne $uvInfo) {
            Write-Ok "uv: $($uvInfo.Version) ($($uvInfo.Path))"
        } else {
            Write-Fail "uv: not found on PATH (required for image engine; install from https://docs.astral.sh/uv/)"
            $missingRequired = $true
        }

        # 4. Engine venv
        $venvDir = Join-Path $CurrentEngineDir '.venv'
        if (Test-Path -LiteralPath $venvDir) {
            Write-Ok "Engine venv: $venvDir"
        } elseif (Test-Path -LiteralPath (Join-Path $CurrentEngineDir 'pyproject.toml')) {
            Write-Warn "Engine venv: not synced yet (run: uv sync --project `"$CurrentEngineDir`" --frozen --no-dev)"
        } else {
            Write-Fail "Engine: missing at $CurrentEngineDir"
            $missingRequired = $true
        }

        # 5. WebView2
        if ($OnWindows) {
            $wv2 = Get-WebView2Version
            if ($null -ne $wv2) {
                Write-Ok "WebView2 runtime: $wv2"
            } else {
                Write-Warn "WebView2 runtime: not found (needed for desktop app; CLI works without it)"
            }
        } else {
            Write-Info "WebView2 runtime: skipped (not running on Windows)"
        }

        # 6. PATH & resolved folio-pdf command
        $inSessionPath = Test-PathContainsDir $env:Path $CurrentBinDir
        $inUserRegPath = if ($OnWindows -and -not $HasPrefix) { Test-PathContainsDir (Get-UserRegistryPathRaw) $CurrentBinDir } else { $false }
        if ($inUserRegPath -or $inSessionPath) {
            $where = @()
            if ($inUserRegPath) { $where += 'user PATH' }
            if ($inSessionPath) { $where += 'current session' }
            Write-Ok "PATH: $CurrentBinDir ($($where -join ', '))"
        } else {
            Write-Warn "PATH: $CurrentBinDir is not in PATH"
        }

        $resolvedCmd = Get-Command folio-pdf -ErrorAction SilentlyContinue
        if ($null -ne $resolvedCmd) {
            $cmdSource = $resolvedCmd.Source
            if ([string]::IsNullOrEmpty($cmdSource)) {
                $cmdSource = $resolvedCmd.Definition
            }
            $isOurCmd = (-not [string]::IsNullOrEmpty($cmdSource)) -and
                ([IO.Path]::GetFileName($cmdSource) -ieq 'folio-pdf.exe') -and
                (Test-PathUnderDir $cmdSource $InstallRoot)
            if ($isOurCmd) {
                Write-Ok "Command on PATH: folio-pdf -> $cmdSource"
            } else {
                Write-Warn "PATH: folio-pdf resolves to '$cmdSource', which is not this Folio installation ($CurrentBinDir)"
            }
        }

        # 7. Shortcut
        if ($OnWindows) {
            if (Test-Path -LiteralPath $ShortcutPath) {
                Write-Ok "Shortcut: $ShortcutPath"
            } else {
                Write-Warn "Shortcut: not found at $ShortcutPath"
            }
        }

        # 8. Config / vault
        if (Test-Path -LiteralPath $ConfigFile) {
            $vaultPath = Get-ConfiguredVault $ConfigFile
            if ([string]::IsNullOrWhiteSpace($vaultPath)) {
                Write-Warn "Config: $ConfigFile (no 'vault' key configured)"
            } elseif (Test-Path -LiteralPath $vaultPath) {
                Write-Ok "Config: $ConfigFile (vault: $vaultPath)"
            } else {
                Write-Warn "Config: $ConfigFile (vault path does not exist: $vaultPath)"
            }
        } else {
            Write-Warn "Config: $ConfigFile not found (optional; pass --vault on CLI or create config.toml)"
        }

        if ($missingRequired) {
            Write-Host ""
            Write-Fail "One or more required components are missing."
            $State.ExitCode = 1
        } else {
            Write-Host ""
            Write-Ok "All required components are healthy."
        }
    }

    function Invoke-Uninstall {
        Write-Header "Uninstalling Folio"

        Stop-RunningFolioApp

        Remove-FromUserPath $CurrentBinDir
        Uninstall-StartMenuShortcut

        if (Test-Path -LiteralPath $InstallRoot) {
            try {
                # Remove only what Folio created, then remove InstallRoot only if empty
                if (Test-Path -LiteralPath $CurrentDir) {
                    Remove-DirectoryOrLink $CurrentDir
                    Write-Ok "Removed $CurrentDir"
                }
                $previousCurrent = "$CurrentDir.previous"
                if (Test-Path -LiteralPath $previousCurrent) {
                    Remove-DirectoryOrLink $previousCurrent
                }
                if (Test-Path -LiteralPath $VersionsDir) {
                    foreach ($entry in @(Get-ChildItem -LiteralPath $VersionsDir -Force -ErrorAction SilentlyContinue)) {
                        if (Test-IsOurVersionEntry $entry) {
                            Remove-OurVersionEntry $entry
                        }
                    }
                    [void](Remove-DirIfEmpty $VersionsDir 'versions directory')
                }
                if ($HasPrefix -and (Test-PathUnderDir $ShortcutDir $InstallRoot)) {
                    [void](Remove-DirIfEmpty $ShortcutDir 'applications directory')
                }
                [void](Remove-DirIfEmpty $InstallRoot 'installation directory')
            } catch {
                throw "Failed to remove Folio files under '$InstallRoot' (a file may still be in use). Close all Folio windows/terminals and retry. Details: $($_.Exception.Message)"
            }
        } else {
            Write-Info "Installation directory not found: $InstallRoot"
        }

        if ($doPurge) {
            if (Test-Path -LiteralPath $ConfigFile) {
                Remove-Item -LiteralPath $ConfigFile -Force
                Write-Ok "Removed configuration file: $ConfigFile"
            } else {
                Write-Info "Configuration file not found: $ConfigFile"
            }
            if (Test-Path -LiteralPath $ConfigDir) {
                [void](Remove-DirIfEmpty $ConfigDir 'configuration directory')
            }
            Write-Info "Your Obsidian vault was not touched."
        } elseif (Test-Path -LiteralPath $ConfigFile) {
            Write-Info "Kept configuration file: $ConfigFile (pass -Purge to remove it; your Obsidian vault is never touched)"
        }

        Write-Host ""
        Write-Ok "Folio uninstalled."
    }

    # --- Dispatch ---

    try {
        switch ($cmd) {
            'install'   { Invoke-InstallOrUpdate $false }
            'update'    { Invoke-InstallOrUpdate $true }
            'doctor'    { Invoke-Doctor }
            'uninstall' { Invoke-Uninstall }
        }
    } catch {
        Write-Err $_.Exception.Message
        $State.ExitCode = 1
    }
} $runnerState $Command $Version $Purge.IsPresent $Yes.IsPresent $Force.IsPresent $Help.IsPresent $ExtraArgs

if ($runnerState.ExitCode -ne 0) {
    if ($isScriptFile) {
        exit $runnerState.ExitCode
    }
    $global:LASTEXITCODE = $runnerState.ExitCode
    throw "Folio installer failed (exit code $($runnerState.ExitCode))."
}
