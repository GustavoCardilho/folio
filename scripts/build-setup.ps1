<#
.SYNOPSIS
    Build Folio-Setup.exe from a Windows release archive.

.DESCRIPTION
    Checks that the archive matches VERSION, writes the SHA256SUMS file that is
    embedded with it, and compiles packaging/windows/folio-setup.iss.
    Works in Windows PowerShell 5.1 and PowerShell 7+. Needs Inno Setup 6.7+.

.EXAMPLE
    .\scripts\build-setup.ps1 -Archive dist\folio-0.3.0-x86_64-pc-windows-msvc.zip -OutDir dist
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$Archive,

    [Parameter(Mandatory = $true)]
    [string]$OutDir
)

$ErrorActionPreference = 'Stop'

$RepoRoot = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).ProviderPath
$ScriptFile = Join-Path (Join-Path (Join-Path $RepoRoot 'packaging') 'windows') 'folio-setup.iss'

function Find-Iscc {
    $onPath = Get-Command 'ISCC.exe' -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($null -ne $onPath) {
        return $onPath.Source
    }

    $folders = New-Object System.Collections.Generic.List[string]
    foreach ($base in @(${env:ProgramFiles(x86)}, $env:ProgramFiles)) {
        if (-not [string]::IsNullOrWhiteSpace($base)) {
            $folders.Add($base)
        }
    }
    if (-not [string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) {
        $folders.Add((Join-Path $env:LOCALAPPDATA 'Programs'))
    }

    foreach ($folder in $folders) {
        $candidate = Join-Path (Join-Path $folder 'Inno Setup 6') 'ISCC.exe'
        if (Test-Path -LiteralPath $candidate) {
            return $candidate
        }
    }
    throw "ISCC.exe (Inno Setup 6) was not found on PATH or under: $($folders -join '; '). Install Inno Setup 6.7 or newer from https://jrsoftware.org/isdl.php"
}

# The version recorded inside the archive, in folio-<version>/VERSION.
function Get-ArchiveVersion([string]$Path) {
    Add-Type -AssemblyName System.IO.Compression
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $zip = [IO.Compression.ZipFile]::OpenRead($Path)
    try {
        # Compress-Archive in Windows PowerShell may write "\" separators.
        $entries = @($zip.Entries | Where-Object { $_.FullName -match '^folio-[^/\\]+[/\\]VERSION$' })
        if ($entries.Count -ne 1) {
            throw "'$Path' is not a Folio release archive: expected one folio-<version>/VERSION, found $($entries.Count)."
        }
        $reader = New-Object IO.StreamReader($entries[0].Open())
        try {
            return $reader.ReadToEnd().Trim()
        } finally {
            $reader.Dispose()
        }
    } finally {
        $zip.Dispose()
    }
}

if (-not (Test-Path -LiteralPath $Archive -PathType Leaf)) {
    throw "Archive not found: $Archive"
}
$archivePath = (Resolve-Path -LiteralPath $Archive).ProviderPath
$archiveName = [IO.Path]::GetFileName($archivePath)

$version = (Get-Content -LiteralPath (Join-Path $RepoRoot 'VERSION') -Raw).Trim()
$archiveVersion = Get-ArchiveVersion $archivePath
if ($archiveVersion -cne $version) {
    throw "Archive version '$archiveVersion' ($archiveName) does not match VERSION '$version'."
}

$iscc = Find-Iscc

if (-not (Test-Path -LiteralPath $OutDir)) {
    New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
}
$outPath = (Resolve-Path -LiteralPath $OutDir).ProviderPath.TrimEnd('\', '/')
$setupPath = Join-Path $outPath 'Folio-Setup.exe'
if (Test-Path -LiteralPath $setupPath) {
    Remove-Item -LiteralPath $setupPath -Force
}

$stageDir = Join-Path ([IO.Path]::GetTempPath()) ('folio-build-setup-' + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $stageDir | Out-Null
try {
    $hash = (Get-FileHash -LiteralPath $archivePath -Algorithm SHA256).Hash.ToLowerInvariant()
    $sumsPath = Join-Path $stageDir 'SHA256SUMS'
    [IO.File]::WriteAllText($sumsPath, "$hash  $archiveName`n", (New-Object Text.UTF8Encoding($false)))

    Write-Host "Building Folio-Setup.exe $version with $iscc"
    & $iscc '/Qp' "/DAppVersion=$version" "/DArchive=$archivePath" "/DSums=$sumsPath" "/O$outPath" $ScriptFile
    if ($LASTEXITCODE -ne 0) {
        throw "ISCC failed with exit code $LASTEXITCODE."
    }
} finally {
    Remove-Item -LiteralPath $stageDir -Recurse -Force -ErrorAction SilentlyContinue
}

if (-not (Test-Path -LiteralPath $setupPath)) {
    throw "ISCC reported success but did not write $setupPath."
}
Write-Host "Built: $setupPath"
