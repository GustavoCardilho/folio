<#
.SYNOPSIS
    Tests Folio-Setup.exe as an ordinary Windows user, and that the app opens.

.DESCRIPTION
    Build machines run as an administrator, which hides problems that everybody
    else has: Windows trusts what an administrator made. This creates a user
    without rights, installs as that user, installs again over it, opens the app
    and uninstalls. Needs an administrator, and is meant for disposable machines:
    the user it creates is not removed.

    -Before is a Folio-Setup.exe of an earlier release to update from. Its own
    result is not checked: up to 0.5.0 it failed for these users.

.EXAMPLE
    .\scripts\test-setup-user.ps1 -Setup dist\Folio-Setup.exe -Version 0.5.1
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$Setup,

    [Parameter(Mandatory = $true)]
    [string]$Version,

    [string]$Before,

    # For fake archives, whose folio-app.exe is not a program.
    [switch]$SkipApp,

    # Set by the script itself, for the part that runs as the new user.
    [string]$AsUserIn
)

$ErrorActionPreference = 'Stop'

function Assert-True([bool]$Condition, [string]$Message) {
    if (-not $Condition) {
        throw "Assertion failed: $Message"
    }
    Write-Output "  [PASS] $Message"
}

function Invoke-Setup([string]$Path, [string]$Log) {
    $process = Start-Process -FilePath $Path -PassThru -ArgumentList "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /LOG=`"$Log`""
    $null = $process.Handle
    if (-not $process.WaitForExit(10 * 60 * 1000)) {
        $process.Kill()
        throw "$Path did not finish."
    }
    return $process.ExitCode
}

if (-not $AsUserIn) {
    $work = Join-Path $env:SystemDrive ('folio-user-' + [Guid]::NewGuid().ToString('N').Substring(0, 8))
    New-Item -ItemType Directory -Path $work | Out-Null
    & icacls.exe $work /grant '*S-1-5-32-545:(OI)(CI)F' | Out-Null
    Copy-Item -LiteralPath $PSCommandPath -Destination (Join-Path $work 'test.ps1')
    Copy-Item -LiteralPath $Setup -Destination (Join-Path $work 'Folio-Setup.exe')
    $arguments = "-Setup `"$work\Folio-Setup.exe`" -Version $Version -AsUserIn `"$work`""
    if ($Before) {
        Copy-Item -LiteralPath $Before -Destination (Join-Path $work 'before.exe')
        $arguments += " -Before `"$work\before.exe`""
    }
    if ($SkipApp) {
        $arguments += ' -SkipApp'
    }

    $name = 'folio' + [Guid]::NewGuid().ToString('N').Substring(0, 6)
    $password = ConvertTo-SecureString ('Aa1-' + [Guid]::NewGuid().ToString('N').Substring(0, 16)) -AsPlainText -Force
    New-LocalUser -Name $name -Password $password | Out-Null
    # By number: the group's name depends on the language of Windows.
    Add-LocalGroupMember -SID 'S-1-5-32-545' -Member $name -ErrorAction SilentlyContinue
    $credential = New-Object System.Management.Automation.PSCredential $name, $password

    $process = Start-Process -FilePath "$env:WINDIR\System32\WindowsPowerShell\v1.0\powershell.exe" -Credential $credential `
        -LoadUserProfile -WorkingDirectory $work -PassThru `
        -ArgumentList "-NoProfile -NonInteractive -ExecutionPolicy Bypass -File `"$work\test.ps1`" $arguments"
    $null = $process.Handle
    $finished = $process.WaitForExit(25 * 60 * 1000)
    Get-ChildItem -LiteralPath $work -Filter '*.txt' | Sort-Object Name | ForEach-Object {
        Write-Host "===== $($_.Name)"
        # The uninstaller ends in a copy of itself, which may still be writing:
        # not being able to show a log says nothing about Folio.
        try {
            $stream = [IO.File]::Open($_.FullName, 'Open', 'Read', 'ReadWrite, Delete')
            Write-Host (New-Object IO.StreamReader $stream).ReadToEnd()
            $stream.Dispose()
        } catch {
            Write-Host "(could not read it: $($_.Exception.Message))"
        }
    }
    if (-not $finished -or -not (Test-Path -LiteralPath (Join-Path $work 'passed'))) {
        throw 'Folio-Setup.exe does not work for an ordinary user.'
    }
    Write-Host '=== Folio-Setup.exe works for an ordinary user ===' -ForegroundColor Green
    return
}

# --- From here on, as the ordinary user ---

$report = Join-Path $AsUserIn '1-report.txt'
$root = Join-Path $env:LOCALAPPDATA 'Programs\Folio'
$app = Join-Path $root 'current\bin\folio-app.exe'
$shortcut = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\Folio.lnk'

& {
    try {
        $identity = [Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
        Assert-True (-not $identity.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) "$env:USERNAME is not an administrator"
        # Only the files, the shortcut and the app matter here.
        $env:FOLIO_SKIP_DEPS = '1'

        if ($Before) {
            Write-Output "  the earlier setup program exits with $(Invoke-Setup $Before (Join-Path $AsUserIn 'before.log'))"
        }
        foreach ($step in 'install', 'install again') {
            $log = Join-Path $AsUserIn "2-$step.txt"
            $code = Invoke-Setup $Setup $log
            Assert-True ($code -eq 0) "$step exits with 0 (got $code)"
            Assert-True (Test-Path -LiteralPath $app) "$step leaves folio-app.exe in place"
            Assert-True (Test-Path -LiteralPath $shortcut) "$step leaves a Start Menu shortcut"
            $installed = [IO.File]::ReadAllText((Join-Path $root 'current\VERSION')).Trim()
            Assert-True ($installed -eq $Version) "$step leaves version $Version (got $installed)"
        }

        if (-not $SkipApp) {
            # 0.5.0 closed as soon as it was opened, and only on Windows.
            foreach ($time in 'first', 'second') {
                $process = Start-Process -FilePath $app -PassThru -RedirectStandardError (Join-Path $AsUserIn "3-app-$time.txt")
                $null = $process.Handle
                $deadline = (Get-Date).AddSeconds(60)
                $title = ''
                while (-not $process.HasExited -and $title -ne 'Folio' -and (Get-Date) -lt $deadline) {
                    Start-Sleep -Milliseconds 500
                    $process.Refresh()
                    if (-not $process.HasExited) { $title = $process.MainWindowTitle }
                }
                Assert-True ($title -eq 'Folio') "the app shows its window the $time time (title '$title')"
                Start-Sleep -Seconds 10
                $code = if ($process.HasExited) { '0x{0:X8}' -f $process.ExitCode } else { 'running' }
                Assert-True ($code -eq 'running') "the app is still open 10 s later ($code)"
                $null = $process.CloseMainWindow()
                Assert-True ($process.WaitForExit(20000)) 'the app closes when asked'
                Assert-True ($process.ExitCode -eq 0) "the app closes cleanly ($($process.ExitCode))"
            }
        }

        $entry = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{B0020073-8396-43D3-A2E1-10A4426D38C3}_is1'
        $uninstaller = (Get-ItemProperty -LiteralPath $entry).UninstallString.Trim('"')
        $code = Invoke-Setup $uninstaller (Join-Path $AsUserIn '4-uninstall.txt')
        Assert-True ($code -eq 0) "uninstall exits with 0 (got $code)"
        Assert-True (-not (Test-Path -LiteralPath (Join-Path $root 'current'))) 'uninstall removes current\'
        [IO.File]::WriteAllText((Join-Path $AsUserIn 'passed'), '')
    } catch {
        Write-Output "  [FAIL] $($_.Exception.Message)"
    }
} *>&1 | Out-File -LiteralPath $report -Encoding UTF8
