<#
.SYNOPSIS
    End-to-end test suite for install.ps1 using fake release archives and env hooks.

.DESCRIPTION
    Builds fake Windows release .zip archives conforming to docs/release.md and exercises
    install, checksum verification, force reinstall, doctor, update, iex/scriptblock
    invocation, and uninstall (with and without -Purge) using FOLIO_PREFIX and
    FOLIO_SKIP_DEPS=1.

    Runs natively on Windows (PowerShell 5.1 and 7+) and on Linux with pwsh (skipping
    Windows-only Start Menu shortcut checks when not on Windows).
#>
$ErrorActionPreference = 'Stop'

$OnWindows = ($env:OS -eq 'Windows_NT') -or ($PSVersionTable.PSVersion.Major -lt 6) -or ($PSVersionTable.Platform -eq 'Win32NT')
$RepoRoot = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$InstallerPath = Join-Path $RepoRoot 'install.ps1'

if (-not (Test-Path -LiteralPath $InstallerPath)) {
    throw "Installer not found at $InstallerPath"
}

$script:Passed = 0
$script:Failed = 0

function Assert-True([bool]$Condition, [string]$Message) {
    if ($Condition) {
        Write-Host "  [PASS] $Message" -ForegroundColor Green
        $script:Passed++
    } else {
        Write-Host "  [FAIL] $Message" -ForegroundColor Red
        $script:Failed++
        throw "Assertion failed: $Message"
    }
}

function Assert-Equal($Actual, $Expected, [string]$Message) {
    if ($Actual -eq $Expected) {
        Write-Host "  [PASS] $Message" -ForegroundColor Green
        $script:Passed++
    } else {
        Write-Host "  [FAIL] $Message (expected '$Expected', got '$Actual')" -ForegroundColor Red
        $script:Failed++
        throw "Assertion failed: $Message (expected '$Expected', got '$Actual')"
    }
}

function Write-Utf8NoBom([string]$Path, [string]$Content) {
    $parent = Split-Path -Parent $Path
    if (-not (Test-Path -LiteralPath $parent)) {
        New-Item -ItemType Directory -Path $parent -Force | Out-Null
    }
    $utf8 = New-Object System.Text.UTF8Encoding($false)
    [IO.File]::WriteAllText($Path, $Content, $utf8)
}

function New-FakeReleaseArchive([string]$WorkDir, [string]$Version) {
    $stageRoot = Join-Path $WorkDir "stage-$Version"
    $topDir = Join-Path $stageRoot "folio-$Version"

    New-Item -ItemType Directory -Path (Join-Path $topDir 'bin') -Force | Out-Null
    New-Item -ItemType Directory -Path (Join-Path (Join-Path (Join-Path $topDir 'engine') 'src') 'folio_images') -Force | Out-Null
    New-Item -ItemType Directory -Path (Join-Path $topDir 'share') -Force | Out-Null

    Write-Utf8NoBom (Join-Path $topDir 'VERSION') "$Version`n"
    Write-Utf8NoBom (Join-Path $topDir 'LICENSE') "AGPL-3.0-only`n"
    Write-Utf8NoBom (Join-Path $topDir 'README.md') "# Folio $Version`n"
    Write-Utf8NoBom (Join-Path (Join-Path $topDir 'bin') 'folio.exe') "fake-folio-$Version"
    Write-Utf8NoBom (Join-Path (Join-Path $topDir 'bin') 'folio-app.exe') "fake-folio-app-$Version"
    Write-Utf8NoBom (Join-Path (Join-Path $topDir 'engine') 'pyproject.toml') "[project]`nname = `"folio-images`"`nversion = `"$Version`"`n"
    Write-Utf8NoBom (Join-Path (Join-Path $topDir 'engine') 'uv.lock') "version = 1`n"
    Write-Utf8NoBom (Join-Path (Join-Path (Join-Path (Join-Path $topDir 'engine') 'src') 'folio_images') '__init__.py') "# fake`n"
    Write-Utf8NoBom (Join-Path (Join-Path $topDir 'share') 'folio.png') "fake-png"

    $assetName = "folio-$Version-x86_64-pc-windows-msvc.zip"
    $zipPath = Join-Path $WorkDir $assetName
    if (Test-Path -LiteralPath $zipPath) {
        Remove-Item -LiteralPath $zipPath -Force
    }

    $prevProgress = $global:ProgressPreference
    $global:ProgressPreference = 'SilentlyContinue'
    try {
        Compress-Archive -Path $topDir -DestinationPath $zipPath -Force
    } finally {
        $global:ProgressPreference = $prevProgress
    }

    $hash = (Get-FileHash -LiteralPath $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()
    $sumsPath = Join-Path $WorkDir "SHA256SUMS-$Version"
    Write-Utf8NoBom $sumsPath "$hash  $assetName`n"

    return [PSCustomObject]@{
        Version   = $Version
        AssetName = $assetName
        ZipPath   = $zipPath
        SumsPath  = $sumsPath
        Hash      = $hash
    }
}

function Invoke-InstallerFile([string[]]$Arguments) {
    $shellExe = (Get-Process -Id $PID).Path
    $argList = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $InstallerPath) + $Arguments
    if (-not $OnWindows) {
        $argList = @('-NoProfile', '-File', $InstallerPath) + $Arguments
    }
    # Windows PowerShell 5.1 turns expected stderr output into a terminating error.
    $ErrorActionPreference = 'Continue'
    $output = & $shellExe @argList 2>&1
    $code = $LASTEXITCODE
    return [PSCustomObject]@{
        ExitCode = $code
        Output   = ($output | Out-String)
    }
}

# Save caller environment
$savedEnv = @{
    FOLIO_ARCHIVE    = $env:FOLIO_ARCHIVE
    FOLIO_SHA256SUMS = $env:FOLIO_SHA256SUMS
    FOLIO_PREFIX     = $env:FOLIO_PREFIX
    FOLIO_SKIP_DEPS  = $env:FOLIO_SKIP_DEPS
    FOLIO_VERSION    = $env:FOLIO_VERSION
    FOLIO_YES        = $env:FOLIO_YES
    APPDATA          = $env:APPDATA
    PATH             = $env:Path
}

$workDir = Join-Path ([IO.Path]::GetTempPath()) ("folio-ps1-test-" + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $workDir -Force | Out-Null

try {
    Write-Host "=== Testing install.ps1 (OnWindows=$OnWindows, PS=$($PSVersionTable.PSVersion)) ===" -ForegroundColor Cyan

    # 0. Syntax check via PowerShell AST parser
    Write-Host "`n--- 0. Parser syntax check ---" -ForegroundColor Cyan
    $tokens = $null
    $parseErrors = $null
    $null = [System.Management.Automation.Language.Parser]::ParseFile($InstallerPath, [ref]$tokens, [ref]$parseErrors)
    Assert-Equal $parseErrors.Count 0 "install.ps1 parses with zero syntax errors"

    $prefixDir = Join-Path $workDir 'prefix'
    $appdataDir = Join-Path $workDir 'appdata'
    $vaultDir = Join-Path $workDir 'obsidian-vault'
    New-Item -ItemType Directory -Path $appdataDir -Force | Out-Null
    New-Item -ItemType Directory -Path $vaultDir -Force | Out-Null

    $rel1 = New-FakeReleaseArchive $workDir '0.1.0'
    $rel2Rc = New-FakeReleaseArchive $workDir '0.2.0-rc.1'
    $rel2 = New-FakeReleaseArchive $workDir '0.2.0'
    $badSums = Join-Path $workDir 'SHA256SUMS-bad'
    Write-Utf8NoBom $badSums ("0" * 64 + "  $($rel1.AssetName)`n")

    $env:FOLIO_PREFIX = $prefixDir
    $env:FOLIO_SKIP_DEPS = '1'
    $env:APPDATA = $appdataDir
    $env:FOLIO_VERSION = ''
    $env:FOLIO_YES = ''

    # 1. Help flags (-Help and --help)
    Write-Host "`n--- 1. Help output ---" -ForegroundColor Cyan
    $r = Invoke-InstallerFile @('-Help')
    Assert-Equal $r.ExitCode 0 "-Help exits 0"
    Assert-True ($r.Output -match 'Folio installer for Windows') "-Help displays usage"

    $r = Invoke-InstallerFile @('--help')
    Assert-Equal $r.ExitCode 0 "--help exits 0"

    $r = Invoke-InstallerFile @('bogus-command')
    Assert-Equal $r.ExitCode 1 "unknown command exits 1"

    $env:FOLIO_ARCHIVE = $rel1.ZipPath
    $env:FOLIO_SHA256SUMS = $rel1.SumsPath
    $r = Invoke-InstallerFile @('update', '-Yes')
    Assert-Equal $r.ExitCode 1 "update before install exits 1"
    Assert-True ($r.Output -match 'not installed') "update before install reports not installed"

    # 2. Checksum mismatch must fail before touching prefix
    Write-Host "`n--- 2. SHA256 mismatch rejection ---" -ForegroundColor Cyan
    $env:FOLIO_ARCHIVE = $rel1.ZipPath
    $env:FOLIO_SHA256SUMS = $badSums
    $r = Invoke-InstallerFile @('install', '-Yes')
    Assert-Equal $r.ExitCode 1 "Install rejects mismatched SHA256"
    Assert-True ($r.Output -match 'SHA256 mismatch') "Error reports SHA256 mismatch"
    Assert-True (-not (Test-Path -LiteralPath (Join-Path $prefixDir 'current'))) "Prefix was not modified on checksum failure"

    # 3. Install 0.1.0 with valid checksum
    Write-Host "`n--- 3. Fresh install 0.1.0 ---" -ForegroundColor Cyan
    $env:FOLIO_ARCHIVE = $rel1.ZipPath
    $env:FOLIO_SHA256SUMS = $rel1.SumsPath
    $r = Invoke-InstallerFile @('install', '-Yes')
    if ($r.ExitCode -ne 0) { Write-Host $r.Output }
    Assert-Equal $r.ExitCode 0 "Install 0.1.0 exits 0"
    Assert-True (Test-Path -LiteralPath (Join-Path (Join-Path $prefixDir 'versions') '0.1.0')) "versions/0.1.0 created"
    Assert-True (Test-Path -LiteralPath (Join-Path (Join-Path $prefixDir 'current') 'VERSION')) "current/VERSION exists"
    $installedVer = (Get-Content -LiteralPath (Join-Path (Join-Path $prefixDir 'current') 'VERSION') -Raw).Trim()
    Assert-Equal $installedVer '0.1.0' "current/VERSION reads 0.1.0"
    $folioExePath = Join-Path (Join-Path (Join-Path $prefixDir 'current') 'bin') 'folio.exe'
    $folioPdfExePath = Join-Path (Join-Path (Join-Path $prefixDir 'current') 'bin') 'folio-pdf.exe'
    $legacyShimPath = Join-Path (Join-Path (Join-Path $prefixDir 'current') 'bin') 'folio-pdf.cmd'
    Assert-True (Test-Path -LiteralPath $folioExePath) "current/bin/folio.exe exists"
    Assert-True (Test-Path -LiteralPath $folioPdfExePath) "current/bin/folio-pdf.exe created next to folio.exe"
    Assert-True (-not (Test-Path -LiteralPath $legacyShimPath)) "no folio-pdf.cmd shim created"
    Assert-Equal (Get-Content -LiteralPath $folioPdfExePath -Raw) (Get-Content -LiteralPath $folioExePath -Raw) "folio-pdf.exe matches folio.exe"
    Assert-True (Test-Path -LiteralPath (Join-Path (Join-Path (Join-Path $prefixDir 'current') 'engine') 'pyproject.toml')) "current/engine/pyproject.toml exists"
    if ($OnWindows) {
        Assert-True (Test-Path -LiteralPath (Join-Path (Join-Path $prefixDir 'applications') 'Folio.lnk')) "Windows shortcut created in <prefix>/applications/Folio.lnk"
    }

    # 4. Reinstall same version without -Force repairs missing folio-pdf.exe and removes leftover folio-pdf.cmd
    Write-Host "`n--- 4. Same-version guard, repair & -Force ---" -ForegroundColor Cyan
    Remove-Item -LiteralPath $folioPdfExePath -Force
    Write-Utf8NoBom $legacyShimPath "@echo off`r`n"
    $r = Invoke-InstallerFile @('install', '-Yes')
    Assert-Equal $r.ExitCode 0 "Reinstall same version without -Force exits 0"
    Assert-True ($r.Output -match 'already installed') "Reports already installed"
    Assert-True (Test-Path -LiteralPath $folioPdfExePath) "Same-version install repairs missing folio-pdf.exe"
    Assert-True (-not (Test-Path -LiteralPath $legacyShimPath)) "Same-version install removes leftover folio-pdf.cmd"

    $r = Invoke-InstallerFile @('install', '-Yes', '-Force')
    if ($r.ExitCode -ne 0) { Write-Host $r.Output }
    Assert-Equal $r.ExitCode 0 "Reinstall same version with -Force exits 0"
    Assert-True ($r.Output -match 'Activated Folio 0\.1\.0') "Reinstall with -Force re-activates 0.1.0"
    Assert-True (Test-Path -LiteralPath $folioPdfExePath) "folio-pdf.exe exists after -Force"

    if ($OnWindows) {
        Write-Host "`n--- 4b. Failed -Force reinstall on locked file restores current ---" -ForegroundColor Cyan
        $lockedFile = Join-Path (Join-Path (Join-Path (Join-Path $prefixDir 'versions') '0.1.0') 'bin') 'folio-pdf.exe'
        $lockStream = [IO.File]::Open($lockedFile, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::None)
        try {
            $r = Invoke-InstallerFile @('install', '-Yes', '-Force')
            Assert-Equal $r.ExitCode 1 "install -Force fails with exit 1 when a file in versions/0.1.0 is in use"
            Assert-True ($r.Output -match 'Cannot replace existing version directory') "install -Force reports locked version directory"
            Assert-True (Test-Path -LiteralPath (Join-Path $prefixDir 'current')) "current junction is restored after failed -Force"
            Assert-Equal ((Get-Content -LiteralPath (Join-Path (Join-Path $prefixDir 'current') 'VERSION') -Raw).Trim()) '0.1.0' "restored current still serves 0.1.0"
            Assert-True (Test-Path -LiteralPath $folioPdfExePath) "current/bin/folio-pdf.exe still accessible after failed -Force"
            $leftoverStaging = @(Get-ChildItem -LiteralPath (Join-Path $prefixDir 'versions') -Directory -Force | Where-Object { $_.Name -like '.staging-*' })
            Assert-Equal $leftoverStaging.Count 0 "failed -Force cleaned up staging directory"
        } finally {
            $lockStream.Dispose()
        }
    }

    # 5. Doctor with installed 0.1.0 and valid config/vault
    Write-Host "`n--- 5. Doctor checks ---" -ForegroundColor Cyan
    $configFile = Join-Path (Join-Path $appdataDir 'folio') 'config.toml'
    Write-Utf8NoBom $configFile "vault = '$vaultDir'`n"
    $hasUv = $null -ne (Get-Command uv -ErrorAction SilentlyContinue)
    $currentBin = Join-Path (Join-Path $prefixDir 'current') 'bin'
    $prevPath = $env:Path
    $env:Path = "$currentBin$([IO.Path]::PathSeparator)$prevPath"
    $r = Invoke-InstallerFile @('doctor')
    Assert-True ($r.Output -match 'Installed version: 0\.1\.0') "doctor reports installed version 0.1.0"
    Assert-True ($r.Output -match 'CLI command:.*folio-pdf\.exe') "doctor reports folio-pdf.exe"
    if ($OnWindows) {
        Assert-True ($r.Output -match 'Command on PATH: folio-pdf') "doctor confirms folio-pdf on PATH belongs to this install"
    }
    Assert-True ($r.Output -match 'Config:') "doctor reports config status"
    if ($hasUv) {
        Assert-Equal $r.ExitCode 0 "doctor exits 0 when installed and uv is present"
    } else {
        Assert-Equal $r.ExitCode 1 "doctor exits 1 when uv is missing"
    }

    # 5b. Doctor warns when folio-pdf on PATH is shadowed by a foreign command
    $shadowDir = Join-Path $workDir 'shadow-bin'
    New-Item -ItemType Directory -Path $shadowDir -Force | Out-Null
    if ($OnWindows) {
        Write-Utf8NoBom (Join-Path $shadowDir 'folio-pdf.exe') "foreign-exe"
    } else {
        $foreignCmd = Join-Path $shadowDir 'folio-pdf'
        Write-Utf8NoBom $foreignCmd "#!/bin/sh`necho foreign`n"
        chmod +x $foreignCmd
    }
    $env:Path = "$shadowDir$([IO.Path]::PathSeparator)$currentBin$([IO.Path]::PathSeparator)$prevPath"
    $r = Invoke-InstallerFile @('doctor')
    Assert-True ($r.Output -match 'folio-pdf resolves to .* which is not this Folio installation') "doctor warns when folio-pdf on PATH is not ours"
    $env:Path = $prevPath

    # 6. Update with same version repairs missing folio-pdf.exe and removes leftover folio-pdf.cmd
    Write-Host "`n--- 6. Update (already up to date + repair) ---" -ForegroundColor Cyan
    Remove-Item -LiteralPath $folioPdfExePath -Force
    Write-Utf8NoBom $legacyShimPath "@echo off`r`n"
    $r = Invoke-InstallerFile @('update', '-Yes')
    Assert-Equal $r.ExitCode 0 "update with same version exits 0"
    Assert-True ($r.Output -match 'already up to date') "update reports already up to date"
    Assert-True (Test-Path -LiteralPath $folioPdfExePath) "same-version update repairs missing folio-pdf.exe"
    Assert-True (-not (Test-Path -LiteralPath $legacyShimPath)) "same-version update removes leftover folio-pdf.cmd"

    # 7. Update through prerelease 0.2.0-rc.1 -> 0.2.0 (SemVer + skip checksum warning + old version cleanup)
    Write-Host "`n--- 7. Update SemVer (0.1.0 -> 0.2.0-rc.1 -> 0.2.0, no downgrade) ---" -ForegroundColor Cyan
    $env:FOLIO_ARCHIVE = $rel2Rc.ZipPath
    $env:FOLIO_SHA256SUMS = $rel2Rc.SumsPath
    $r = Invoke-InstallerFile @('update', '-Yes')
    if ($r.ExitCode -ne 0) { Write-Host $r.Output }
    Assert-Equal $r.ExitCode 0 "update from 0.1.0 to 0.2.0-rc.1 exits 0"
    $installedVer = (Get-Content -LiteralPath (Join-Path (Join-Path $prefixDir 'current') 'VERSION') -Raw).Trim()
    Assert-Equal $installedVer '0.2.0-rc.1' "current/VERSION updated to 0.2.0-rc.1"
    Assert-True (-not (Test-Path -LiteralPath (Join-Path (Join-Path $prefixDir 'versions') '0.1.0'))) "older version 0.1.0 deleted after update"

    $env:FOLIO_ARCHIVE = $rel2.ZipPath
    $env:FOLIO_SHA256SUMS = ''
    $r = Invoke-InstallerFile @('update', '-Yes')
    if ($r.ExitCode -ne 0) { Write-Host $r.Output }
    Assert-Equal $r.ExitCode 0 "update from 0.2.0-rc.1 to 0.2.0 exits 0"
    Assert-True ($r.Output -match 'skipping SHA256 verification') "warns when FOLIO_SHA256SUMS is unset with FOLIO_ARCHIVE"
    $installedVer = (Get-Content -LiteralPath (Join-Path (Join-Path $prefixDir 'current') 'VERSION') -Raw).Trim()
    Assert-Equal $installedVer '0.2.0' "current/VERSION updated to 0.2.0"
    Assert-True (Test-Path -LiteralPath (Join-Path (Join-Path $prefixDir 'versions') '0.2.0')) "versions/0.2.0 exists"
    Assert-True (Test-Path -LiteralPath $folioPdfExePath) "current/bin/folio-pdf.exe exists after update"
    Assert-Equal (Get-Content -LiteralPath $folioPdfExePath -Raw) 'fake-folio-0.2.0' "folio-pdf.exe updated to 0.2.0"
    Assert-True (-not (Test-Path -LiteralPath (Join-Path (Join-Path $prefixDir 'versions') '0.2.0-rc.1'))) "older version 0.2.0-rc.1 deleted after update"

    # Attempting to update from 0.2.0 to 0.2.0-rc.1 must NOT downgrade
    $env:FOLIO_ARCHIVE = $rel2Rc.ZipPath
    $env:FOLIO_SHA256SUMS = $rel2Rc.SumsPath
    $r = Invoke-InstallerFile @('update', '-Yes')
    Assert-Equal $r.ExitCode 0 "update from 0.2.0 to 0.2.0-rc.1 exits 0 (no-op)"
    Assert-True ($r.Output -match 'already up to date') "does not downgrade 0.2.0 to 0.2.0-rc.1"
    $installedVer = (Get-Content -LiteralPath (Join-Path (Join-Path $prefixDir 'current') 'VERSION') -Raw).Trim()
    Assert-Equal $installedVer '0.2.0' "remains on 0.2.0"

    # 8. Scriptblock and iex invocation forms
    Write-Host "`n--- 8. Scriptblock & iex invocation forms ---" -ForegroundColor Cyan
    $scriptText = Get-Content -LiteralPath $InstallerPath -Raw
    $env:FOLIO_YES = '1'
    $env:FOLIO_ARCHIVE = $rel2.ZipPath
    $env:FOLIO_SHA256SUMS = $rel2.SumsPath
    # iex form (default action install; 0.2.0 already installed -> no-op, must not kill process)
    $scriptText | Invoke-Expression
    Assert-True $true "iex invocation completed without terminating session"

    # scriptblock form with POSIX --help
    & ([scriptblock]::Create($scriptText)) --help
    Assert-True $true "scriptblock invocation with --help completed"

    # 9. Uninstall without -Purge keeps config and vault
    Write-Host "`n--- 9. Uninstall (keep config & vault) ---" -ForegroundColor Cyan
    $r = Invoke-InstallerFile @('uninstall', '-Yes')
    if ($r.ExitCode -ne 0) { Write-Host $r.Output }
    Assert-Equal $r.ExitCode 0 "uninstall exits 0"
    Assert-True (-not (Test-Path -LiteralPath $prefixDir)) "install root removed"
    Assert-True (Test-Path -LiteralPath $configFile) "config.toml preserved without -Purge"
    Assert-True (Test-Path -LiteralPath $vaultDir) "Obsidian vault untouched"

    # 10. Doctor fails when Folio is not installed
    Write-Host "`n--- 10. Doctor after uninstall ---" -ForegroundColor Cyan
    $r = Invoke-InstallerFile @('doctor')
    Assert-Equal $r.ExitCode 1 "doctor exits 1 when Folio is not installed"

    # 11. Reinstall and uninstall with -Purge preserves foreign files in config, install root, and versions/
    Write-Host "`n--- 11. Uninstall -Purge (preserves foreign files, removes empty dirs) ---" -ForegroundColor Cyan
    $env:FOLIO_ARCHIVE = $rel2.ZipPath
    $env:FOLIO_SHA256SUMS = $rel2.SumsPath
    $r = Invoke-InstallerFile @('install', '-Yes')
    Assert-Equal $r.ExitCode 0 "reinstall before purge exits 0"

    $foreignConfig = Join-Path (Join-Path $appdataDir 'folio') 'folio.conf'
    $foreignRootFile = Join-Path $prefixDir 'foreign-data.txt'
    $foreignVerFile = Join-Path (Join-Path (Join-Path $prefixDir 'versions') 'mine') 'f.txt'
    $foreignVerNote = Join-Path (Join-Path $prefixDir 'versions') 'note.txt'
    Write-Utf8NoBom $foreignConfig "theme = 'other'`n"
    Write-Utf8NoBom $foreignRootFile "keep-me`n"
    Write-Utf8NoBom $foreignVerFile "keep-ver`n"
    Write-Utf8NoBom $foreignVerNote "keep-note`n"

    # Re-install with -Force must NOT delete foreign files inside versions/
    $r = Invoke-InstallerFile @('install', '-Yes', '-Force')
    Assert-Equal $r.ExitCode 0 "force reinstall with foreign files in versions/ exits 0"
    Assert-True (Test-Path -LiteralPath $foreignVerFile) "foreign subdir in versions/ survives install"
    Assert-True (Test-Path -LiteralPath $foreignVerNote) "foreign file in versions/ survives install"

    $r = Invoke-InstallerFile @('uninstall', '-Purge', '-Yes')
    if ($r.ExitCode -ne 0) { Write-Host $r.Output }
    Assert-Equal $r.ExitCode 0 "uninstall -Purge with foreign files exits 0"
    Assert-True (-not (Test-Path -LiteralPath (Join-Path $prefixDir 'current'))) "current removed on purge"
    Assert-True (-not (Test-Path -LiteralPath (Join-Path (Join-Path $prefixDir 'versions') '0.2.0'))) "Folio version 0.2.0 removed on purge"
    Assert-True (Test-Path -LiteralPath $foreignVerFile) "foreign subdir in versions/ survives uninstall -Purge"
    Assert-True (Test-Path -LiteralPath $foreignVerNote) "foreign file in versions/ survives uninstall -Purge"
    Assert-True (Test-Path -LiteralPath $foreignRootFile) "foreign file in install root survives uninstall -Purge"
    Assert-True (-not (Test-Path -LiteralPath $configFile)) "config.toml removed on -Purge"
    Assert-True (Test-Path -LiteralPath $foreignConfig) "foreign file in config folder survives -Purge"
    Assert-True (Test-Path -LiteralPath $vaultDir) "Obsidian vault STILL untouched after -Purge"

    # Remove foreign files, reinstall, and verify empty install root and config dir ARE removed on -Purge
    Remove-Item -LiteralPath $foreignConfig, $foreignRootFile, $foreignVerNote -Force
    Remove-Item -LiteralPath (Join-Path (Join-Path $prefixDir 'versions') 'mine') -Recurse -Force
    Write-Utf8NoBom $configFile "vault = '$vaultDir'`n"
    $r = Invoke-InstallerFile @('install', '-Yes')
    Assert-Equal $r.ExitCode 0 "reinstall before clean purge exits 0"

    # A half-removed .old-* version folder (missing VERSION and bin/) is still recognized and cleaned
    $halfRemoved = Join-Path (Join-Path (Join-Path (Join-Path $prefixDir 'versions') '.old-0.0.9-deadbeef') 'engine') '.venv'
    Write-Utf8NoBom (Join-Path $halfRemoved 'marker.txt') "leftover`n"

    if ($OnWindows) {
        # Uninstall must fail (not report success) if a Folio version file is locked, then succeed on retry
        $lockedUninstallFile = Join-Path (Join-Path (Join-Path (Join-Path $prefixDir 'versions') '0.2.0') 'engine') 'pyproject.toml'
        $uninstallLock = [IO.File]::Open($lockedUninstallFile, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::None)
        try {
            $r = Invoke-InstallerFile @('uninstall', '-Purge', '-Yes')
            Assert-Equal $r.ExitCode 1 "uninstall fails with exit 1 when a Folio version file is locked"
            Assert-True ($r.Output -notmatch 'Folio uninstalled\.') "uninstall does not report success when removal failed"
        } finally {
            $uninstallLock.Dispose()
        }
    }

    $r = Invoke-InstallerFile @('uninstall', '-Purge', '-Yes')
    if ($r.ExitCode -ne 0) { Write-Host $r.Output }
    Assert-Equal $r.ExitCode 0 "clean uninstall -Purge exits 0"
    Assert-True (-not (Test-Path -LiteralPath $prefixDir)) "empty install root removed on purge"
    Assert-True (-not (Test-Path -LiteralPath (Join-Path $appdataDir 'folio'))) "empty config directory removed on -Purge"
    Assert-True (Test-Path -LiteralPath $vaultDir) "Obsidian vault STILL untouched after clean -Purge"

    Write-Host "`n=== All $($script:Passed) assertions passed! ===" -ForegroundColor Green
} finally {
    # Restore environment
    $env:FOLIO_ARCHIVE = $savedEnv.FOLIO_ARCHIVE
    $env:FOLIO_SHA256SUMS = $savedEnv.FOLIO_SHA256SUMS
    $env:FOLIO_PREFIX = $savedEnv.FOLIO_PREFIX
    $env:FOLIO_SKIP_DEPS = $savedEnv.FOLIO_SKIP_DEPS
    $env:FOLIO_VERSION = $savedEnv.FOLIO_VERSION
    $env:FOLIO_YES = $savedEnv.FOLIO_YES
    $env:APPDATA = $savedEnv.APPDATA
    $env:Path = $savedEnv.PATH

    if (Test-Path -LiteralPath $workDir) {
        Remove-Item -LiteralPath $workDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}
