<#
.SYNOPSIS
    Write a small stand-in for the Windows release archive, for CI only.

.DESCRIPTION
    Same layout as docs/release.md, without a Rust build. bin\folio.exe is a real
    program that only answers "folio <version>". Needs Windows, for the C#
    compiler that is part of the .NET Framework.

.EXAMPLE
    .\scripts\new-fake-archive.ps1 -Version 0.3.0 -OutDir dist
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$Version,

    [Parameter(Mandatory = $true)]
    [string]$OutDir
)

$ErrorActionPreference = 'Stop'

function Write-Utf8NoBom([string]$Path, [string]$Content) {
    [IO.File]::WriteAllText($Path, $Content, (New-Object Text.UTF8Encoding($false)))
}

$csc = Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
if (-not (Test-Path -LiteralPath $csc)) {
    throw "C# compiler not found: $csc"
}

New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
$outPath = (Resolve-Path -LiteralPath $OutDir).ProviderPath
$zipPath = Join-Path $outPath "folio-$Version-x86_64-pc-windows-msvc.zip"

$workDir = Join-Path ([IO.Path]::GetTempPath()) ('folio-fake-' + [Guid]::NewGuid().ToString('N'))
$topDir = Join-Path $workDir "folio-$Version"
try {
    foreach ($name in 'bin', 'engine\src\folio_images', 'share') {
        New-Item -ItemType Directory -Path (Join-Path $topDir $name) -Force | Out-Null
    }

    $source = Join-Path $workDir 'folio.cs'
    Write-Utf8NoBom $source "class P { static void Main() { System.Console.WriteLine(`"folio $Version`"); } }"
    & $csc '/nologo' "/out:$(Join-Path $topDir 'bin\folio.exe')" $source
    if ($LASTEXITCODE -ne 0) {
        throw "csc.exe failed with exit code $LASTEXITCODE."
    }

    Write-Utf8NoBom (Join-Path $topDir 'bin\folio-app.exe') "fake-folio-app-$Version"
    Write-Utf8NoBom (Join-Path $topDir 'VERSION') "$Version`n"
    Write-Utf8NoBom (Join-Path $topDir 'LICENSE') "AGPL-3.0-only`n"
    Write-Utf8NoBom (Join-Path $topDir 'README.md') "# Folio $Version`n"
    Write-Utf8NoBom (Join-Path $topDir 'engine\pyproject.toml') "[project]`nname = `"folio-images`"`nversion = `"$Version`"`n"
    Write-Utf8NoBom (Join-Path $topDir 'engine\uv.lock') "version = 1`n"
    Write-Utf8NoBom (Join-Path $topDir 'engine\src\folio_images\__init__.py') "# fake`n"
    Write-Utf8NoBom (Join-Path $topDir 'share\folio.png') 'fake-png'

    $ProgressPreference = 'SilentlyContinue'
    Compress-Archive -LiteralPath $topDir -DestinationPath $zipPath -Force
} finally {
    Remove-Item -LiteralPath $workDir -Recurse -Force -ErrorAction SilentlyContinue
}
Write-Host "Packaged: $zipPath"
