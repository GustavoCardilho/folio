<#
.SYNOPSIS
    End-to-end test of Folio-Setup.exe: install, update, failure and uninstall.

.DESCRIPTION
    Runs the setup program silently. Folio goes to a temporary FOLIO_PREFIX, but
    the setup program's own folder and "Installed apps" entry are the real ones,
    so the test refuses to start if Folio is already installed with it.

    Set FOLIO_SKIP_DEPS=1 to skip downloading uv, WebView2 and the image engine.

.EXAMPLE
    .\scripts\test-setup.ps1 -Setup dist\Folio-Setup.exe -Version 0.3.0
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$Setup,

    [Parameter(Mandatory = $true)]
    [string]$Version,

    # For fake archives, whose folio.exe cannot convert anything.
    [switch]$SkipConversion
)

$ErrorActionPreference = 'Stop'

# AppId in packaging/windows/folio-setup.iss plus the suffix Inno Setup adds.
$EntryKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{B0020073-8396-43D3-A2E1-10A4426D38C3}_is1'
$SetupFolder = Join-Path $env:LOCALAPPDATA 'Programs\FolioSetup'
$RepoRoot = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).ProviderPath
$InstallScript = Join-Path $RepoRoot 'install.ps1'
$StoredScript = Join-Path $SetupFolder 'install.ps1'
$Fixture = Join-Path $RepoRoot 'fixtures\en-figures.pdf'
$WindowsPowerShell = Join-Path $env:WINDIR 'System32\WindowsPowerShell\v1.0\powershell.exe'
$SilentArgs = '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART'
$TimeoutMinutes = 15

$script:Passed = 0

function Assert-True([bool]$Condition, [string]$Message) {
    if (-not $Condition) {
        Write-Host "  [FAIL] $Message" -ForegroundColor Red
        throw "Assertion failed: $Message"
    }
    Write-Host "  [PASS] $Message" -ForegroundColor Green
    $script:Passed++
}

function Assert-Equal($Actual, $Expected, [string]$Message) {
    Assert-True ($Actual -ceq $Expected) "$Message (expected '$Expected', got '$Actual')"
}

function Write-Step([string]$Text) {
    Write-Host "`n--- $Text ---" -ForegroundColor Cyan
}

function Invoke-Program([string]$Path, [string]$LogName) {
    $log = Join-Path $LogDir $LogName
    $process = Start-Process -FilePath $Path -ArgumentList "$SilentArgs /LOG=`"$log`"" -PassThru
    # Windows PowerShell only keeps ExitCode if the handle was read in time.
    $null = $process.Handle
    if (-not $process.WaitForExit($TimeoutMinutes * 60 * 1000)) {
        $process.Kill()
        throw "$Path did not finish in $TimeoutMinutes minutes."
    }
    return $process.ExitCode
}

function Invoke-InstallScript([string]$Command) {
    & $WindowsPowerShell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $InstallScript $Command -Yes
    Assert-Equal $LASTEXITCODE 0 "install.ps1 $Command exit code"
}

function Get-UninstallerPath {
    return (Get-ItemProperty -LiteralPath $EntryKey).UninstallString.Trim('"')
}

# The uninstaller continues in a copy of itself in TEMP, which may still be
# deleting the original when the first process exits.
function Wait-Uninstalled {
    $deadline = (Get-Date).AddSeconds(60)
    while ((Get-Date) -lt $deadline) {
        if (-not (Test-Path -LiteralPath $EntryKey) -and -not (Test-Path -LiteralPath $SetupFolder)) {
            return
        }
        Start-Sleep -Milliseconds 250
    }
}

function Assert-Uninstalled {
    Wait-Uninstalled
    Assert-True (-not (Test-Path -LiteralPath $EntryKey)) 'the uninstall entry is gone'
    Assert-True (-not (Test-Path -LiteralPath $SetupFolder)) "the setup program's own folder is gone"
    Assert-True (-not (Test-Path -LiteralPath (Join-Path $prefix 'current'))) 'current\ is gone'
    Assert-True (-not (Test-Path -LiteralPath (Join-Path $prefix 'versions'))) 'versions\ is gone'
}

# The uninstaller cannot remove Folio without its script: it must fail, keep the
# entry and say how to recover.
function Assert-UninstallNeedsRepair([string]$LogName) {
    $code = Invoke-Program (Get-UninstallerPath) $LogName
    Assert-True ($code -ne 0) "uninstalling without the script exits with a non-zero code ($code)"
    Assert-True (Test-Path -LiteralPath $EntryKey) 'the entry is kept'
    Assert-True (Test-Path -LiteralPath (Join-Path $prefix 'versions')) 'the files are kept'
    $text = [IO.File]::ReadAllText((Join-Path $tempDir 'Folio-Uninstall.log'))
    Assert-True ($text.Contains('Folio-Setup.exe')) 'the message says to run Folio-Setup.exe again'
}

function Assert-Installed {
    $current = Join-Path $prefix 'current'
    $cli = Join-Path $current 'bin\folio.exe'
    Assert-True (Test-Path -LiteralPath $cli) 'current\bin\folio.exe exists'
    Assert-Equal ((& $cli --version | Out-String).Trim()) "folio $Version" 'folio.exe --version'
    Assert-True (Test-Path -LiteralPath $EntryKey) 'the uninstall entry exists'
    $entry = Get-ItemProperty -LiteralPath $EntryKey
    Assert-Equal $entry.DisplayName 'Folio' 'DisplayName'
    Assert-Equal $entry.DisplayVersion $Version 'DisplayVersion'
    Assert-Equal $entry.Publisher 'GustavoCardilho' 'Publisher'
    if ($env:FOLIO_SKIP_DEPS -ne '1') {
        # The setup program looks for this folder to warn about a missing engine.
        Assert-True (Test-Path -LiteralPath (Join-Path $current 'engine\.venv\Lib\site-packages\pymupdf')) 'the image engine was downloaded'
    }
}

if (Test-Path -LiteralPath $EntryKey) {
    throw 'Folio is already installed with Folio-Setup.exe. Uninstall it before running this test.'
}
if (@(Get-Process -Name 'folio-app' -ErrorAction SilentlyContinue).Count -gt 0) {
    throw 'Folio is open and the setup program would close it. Close it before running this test.'
}
$setupPath = (Resolve-Path -LiteralPath $Setup).ProviderPath

$savedEnv = @{}
foreach ($name in 'TEMP', 'TMP', 'FOLIO_PREFIX', 'FOLIO_ARCHIVE', 'FOLIO_SHA256SUMS', 'FOLIO_VERSION', 'FOLIO_SKIP_DEPS') {
    $savedEnv[$name] = [Environment]::GetEnvironmentVariable($name)
}

# A space, an apostrophe and an accent, as in a real user name. TEMP is in there
# too, since Setup extracts the script and the archive to it. Kept short because
# the engine's paths are long. [char]: this file is ASCII for PowerShell 5.1.
$workDir = Join-Path ([IO.Path]::GetTempPath()) ("Jo$([char]0xE3)o's " + [Guid]::NewGuid().ToString('N').Substring(0, 8))
$tempDir = Join-Path $workDir 'temp'
$LogDir = Join-Path $workDir 'logs'
$vault = Join-Path $workDir 'vault'
$prefix = Join-Path $workDir 'my folio'
New-Item -ItemType Directory -Path $tempDir, $LogDir, $vault | Out-Null

$succeeded = $false
try {
    Write-Host "=== Testing $setupPath ($Version) in $workDir ===" -ForegroundColor Cyan
    $env:TEMP = $tempDir
    $env:TMP = $tempDir
    $env:FOLIO_ARCHIVE = $null
    $env:FOLIO_SHA256SUMS = $null
    # Setup must ignore this one: it would reject the embedded archive.
    $env:FOLIO_VERSION = '0.0.1'

    Write-Step 'A failed install'
    $blocker = Join-Path $workDir 'a file'
    [IO.File]::WriteAllText($blocker, 'not a folder')
    $env:FOLIO_PREFIX = Join-Path $blocker 'folio'
    $code = Invoke-Program $setupPath '1-install-fails.log'
    Assert-True ($code -ne 0) "a failed install exits with a non-zero code ($code)"
    Assert-True (-not (Test-Path -LiteralPath $EntryKey)) 'a failed install leaves no uninstall entry'
    Assert-True (-not (Test-Path -LiteralPath $SetupFolder)) 'a failed install leaves no setup folder'
    $scriptLog = Join-Path $tempDir 'Folio-Setup.log'
    Assert-True (Test-Path -LiteralPath $scriptLog) 'the log is still there after a failed install'
    $logText = [IO.File]::ReadAllText($scriptLog)
    Assert-True ($logText -match '(?m)^Error: ') 'the log has the reason'
    # Only this folder's name: Windows may shorten the ones above it.
    Assert-True ($logText.Contains((Split-Path -Leaf $workDir))) 'the log keeps accented paths readable'

    Write-Step 'Install'
    $env:FOLIO_PREFIX = $prefix
    Assert-Equal (Invoke-Program $setupPath '2-install.log') 0 'install exit code'
    Assert-Installed

    if (-not $SkipConversion) {
        Write-Step 'Convert a PDF'
        & (Join-Path $prefix 'current\bin\folio.exe') convert $Fixture --vault $vault
        Assert-Equal $LASTEXITCODE 0 'convert exit code'
        $articles = Join-Path $vault 'Articles'
        Assert-Equal (@(Get-ChildItem -LiteralPath $articles -Filter '*.md' -File).Count) 1 'notes'
        Assert-Equal (@(Get-ChildItem -LiteralPath (Join-Path $articles 'assets') -Filter '*.png' -File -Recurse).Count) 2 'figures'
    }

    Write-Step 'Install again over it'
    Assert-Equal (Invoke-Program $setupPath '3-reinstall.log') 0 'second install exit code'
    Assert-Installed

    Write-Step 'Uninstall without the stored script'
    $hiddenScript = "$StoredScript.hidden"
    Move-Item -LiteralPath $StoredScript -Destination $hiddenScript
    Assert-UninstallNeedsRepair '4-uninstall-no-script.log'
    Assert-Installed
    Move-Item -LiteralPath $hiddenScript -Destination $StoredScript

    Write-Step 'A failed uninstall'
    $lock = [IO.File]::Open((Join-Path $prefix 'current\LICENSE'), 'Open', 'Read', 'None')
    try {
        $code = Invoke-Program (Get-UninstallerPath) '5-uninstall-fails.log'
    } finally {
        $lock.Dispose()
    }
    Assert-True ($code -ne 0) "a failed uninstall exits with a non-zero code ($code)"
    Assert-True (Test-Path -LiteralPath $EntryKey) 'a failed uninstall keeps the entry, to try again'

    Write-Step 'Try that uninstall again'
    Assert-Equal (Invoke-Program (Get-UninstallerPath) '6-uninstall.log') 0 'uninstall exit code'
    Assert-Uninstalled

    # The engine was checked above; the rest is about files and the entry.
    $env:FOLIO_SKIP_DEPS = '1'

    Write-Step 'Upgrade an install made by install.ps1'
    $oldVersion = $env:FOLIO_VERSION # install.ps1 does honour it
    & (Join-Path $PSScriptRoot 'new-fake-archive.ps1') -Version $oldVersion -OutDir $workDir
    $env:FOLIO_ARCHIVE = Join-Path $workDir "folio-$oldVersion-x86_64-pc-windows-msvc.zip"
    Invoke-InstallScript 'install'
    $env:FOLIO_ARCHIVE = $null
    Assert-Equal ([IO.File]::ReadAllText((Join-Path $prefix 'current\VERSION')).Trim()) $oldVersion 'version installed by install.ps1'
    Assert-True (-not (Test-Path -LiteralPath $EntryKey)) 'install.ps1 adds no uninstall entry'
    Assert-Equal (Invoke-Program $setupPath '7-upgrade.log') 0 'upgrade exit code'
    Assert-Installed
    Assert-True (-not (Test-Path -LiteralPath (Join-Path $prefix "versions\$oldVersion"))) 'the old version is gone'

    Write-Step 'Repair a half-removed install that lost the stored script'
    # Not recursive: current\ is a junction, and versions\ has to stay.
    [IO.Directory]::Delete((Join-Path $prefix 'current'), $false)
    Remove-Item -LiteralPath $StoredScript
    Assert-UninstallNeedsRepair '8-uninstall-no-script.log'
    Assert-Equal (Invoke-Program $setupPath '9-repair.log') 0 'repair exit code'
    Assert-Installed
    Assert-True (Test-Path -LiteralPath $StoredScript) 'the stored script is back'

    Write-Step 'Uninstall after install.ps1 already removed Folio'
    Invoke-InstallScript 'uninstall'
    Assert-True (-not (Test-Path -LiteralPath (Join-Path $prefix 'current'))) 'install.ps1 removed current\'
    Assert-True (Test-Path -LiteralPath $EntryKey) 'install.ps1 leaves the uninstall entry (docs/release.md)'
    Assert-Equal (Invoke-Program (Get-UninstallerPath) '10-uninstall.log') 0 'uninstall exit code'
    Assert-Uninstalled

    Write-Step 'Uninstall when both Folio and the stored script are gone'
    Assert-Equal (Invoke-Program $setupPath '11-install.log') 0 'install exit code'
    Assert-Installed
    Invoke-InstallScript 'uninstall'
    Remove-Item -LiteralPath $StoredScript
    Assert-Equal (Invoke-Program (Get-UninstallerPath) '12-uninstall.log') 0 'uninstall exit code'
    Assert-Uninstalled

    $succeeded = $true
    Write-Host "`n=== All $($script:Passed) assertions passed ===" -ForegroundColor Green
} finally {
    if (-not $succeeded) {
        # Setup's own logs include the output of install.ps1.
        foreach ($file in @(Get-ChildItem -LiteralPath $LogDir -Filter '*.log' | Sort-Object LastWriteTime | Select-Object -Last 2)) {
            Write-Host "`n===== $($file.Name) ====="
            Write-Host ([IO.File]::ReadAllText($file.FullName))
        }
        if (Test-Path -LiteralPath $EntryKey) {
            try {
                # A failed step may have taken the script the uninstaller needs.
                Copy-Item -LiteralPath $InstallScript -Destination $StoredScript -Force
                $null = Invoke-Program (Get-UninstallerPath) 'cleanup.log'
                Wait-Uninstalled
            } catch {
                Write-Host "Cleanup failed: $($_.Exception.Message)"
            }
        }
    }
    foreach ($name in $savedEnv.Keys) {
        [Environment]::SetEnvironmentVariable($name, $savedEnv[$name])
    }
    Remove-Item -LiteralPath $workDir -Recurse -Force -ErrorAction SilentlyContinue
}
