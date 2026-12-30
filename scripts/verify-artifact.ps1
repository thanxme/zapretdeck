<#
.SYNOPSIS
    Verifies the built ZapretDeck.exe artifact.

.DESCRIPTION
    Checks that the executable exists, has a plausible size, carries the
    version from Cargo.toml in its Windows version resource, and prints its
    SHA-256. Exits with code 0 on success, 1 when verification fails and 2
    when the script cannot read its inputs (for example Cargo.toml).

.PARAMETER Path
    Path to ZapretDeck.exe. Defaults to target\release\ZapretDeck.exe.

.PARAMETER CargoToml
    Path to Cargo.toml used as the expected version source. Defaults to Cargo.toml.

.PARAMETER MinSizeMB
    Lower size bound in MiB. Defaults to 3.

.PARAMETER MaxSizeMB
    Upper size bound in MiB. Defaults to 15.

.PARAMETER SummaryPath
    Optional path to a Markdown file (for example GITHUB_STEP_SUMMARY) where a
    verification table is appended.

.EXAMPLE
    pwsh -NoProfile -File scripts\verify-artifact.ps1
#>
[CmdletBinding()]
param(
    [string]$Path = "target\release\ZapretDeck.exe",
    [string]$CargoToml = "Cargo.toml",
    [double]$MinSizeMB = 3,
    [double]$MaxSizeMB = 15,
    [string]$SummaryPath = ""
)

$ErrorActionPreference = "Stop"

function Get-ExpectedVersion {
    param([string]$TomlPath)
    if (-not (Test-Path -LiteralPath $TomlPath -PathType Leaf)) {
        throw "Cargo.toml not found: $TomlPath"
    }
    $inPackage = $false
    foreach ($line in Get-Content -LiteralPath $TomlPath -Encoding UTF8) {
        $trim = $line.Trim()
        if ($trim -match '^\[([^\]]+)\]$') {
            $inPackage = ($Matches[1].Trim() -eq "package")
            continue
        }
        if ($inPackage -and $trim -match '^version\s*=\s*"([^"]+)"') {
            return $Matches[1]
        }
    }
    throw "No [package] version found in $TomlPath"
}

function Add-Summary {
    param(
        [string]$SummaryFile,
        [string]$Status,
        [string]$FileName,
        [long]$SizeBytes,
        [string]$ExpectedVersion,
        [string]$Sha256,
        [string[]]$Problems
    )
    if ([string]::IsNullOrWhiteSpace($SummaryFile)) {
        return
    }
    $lines = New-Object System.Collections.Generic.List[string]
    $lines.Add("### Artifact verification: $Status")
    $lines.Add("")
    $lines.Add("| Field | Value |")
    $lines.Add("|---|---|")
    $lines.Add("| File | ``$FileName`` |")
    $lines.Add("| Size | $SizeBytes bytes ($([math]::Round($SizeBytes / 1MB, 2)) MiB) |")
    $lines.Add("| Expected version | ``$ExpectedVersion`` |")
    $lines.Add("| SHA-256 | ``$Sha256`` |")
    $lines.Add("| Status | **$Status** |")
    if ($Problems.Count -gt 0) {
        $lines.Add("")
        $lines.Add("Problems:")
        foreach ($p in $Problems) {
            $lines.Add("- $p")
        }
    }
    $lines.Add("")
    Add-Content -LiteralPath $SummaryFile -Value ($lines -join "`n") -Encoding UTF8
}

$problems = New-Object System.Collections.Generic.List[string]

# 1) Inputs required to know what to validate.
try {
    $expectedVersion = Get-ExpectedVersion -TomlPath $CargoToml
} catch {
    Write-Output "ERROR: $($_.Exception.Message)"
    exit 2
}

$exePath = $Path
if (-not (Test-Path -LiteralPath $exePath -PathType Leaf)) {
    $resolved = Resolve-Path -LiteralPath $exePath -ErrorAction SilentlyContinue
    if ($resolved) { $exePath = $resolved.Path }
}

$fileName = [System.IO.Path]::GetFileName($exePath)
$sizeBytes = 0L
$sha256 = ""
$exists = Test-Path -LiteralPath $exePath -PathType Leaf

Write-Output "Artifact : $exePath"
Write-Output "Version  : expected $expectedVersion (from $CargoToml)"

if (-not $exists) {
    $problems.Add("File not found: $exePath")
    Write-Output "ERROR: file not found: $exePath"
} else {
    $item = Get-Item -LiteralPath $exePath
    $sizeBytes = [long]$item.Length
    $sha256 = (Get-FileHash -LiteralPath $exePath -Algorithm SHA256).Hash.ToLowerInvariant()

    Write-Output ("Size     : {0} bytes ({1} MiB)" -f $sizeBytes, [math]::Round($sizeBytes / 1MB, 2))
    Write-Output "SHA-256  : $sha256"

    # 2) Size bounds.
    $minBytes = [long]($MinSizeMB * 1MB)
    $maxBytes = [long]($MaxSizeMB * 1MB)
    if ($sizeBytes -lt $minBytes -or $sizeBytes -gt $maxBytes) {
        $problems.Add("Size $sizeBytes bytes is outside the expected range $minBytes..$maxBytes bytes ($MinSizeMB..$MaxSizeMB MiB)")
    }

    # 3) Windows version resource.
    $vi = $item.VersionInfo
    $checks = @(
        @{ Name = "FileVersion"; Expected = $expectedVersion },
        @{ Name = "ProductVersion"; Expected = $expectedVersion },
        @{ Name = "OriginalFilename"; Expected = "ZapretDeck.exe" },
        @{ Name = "ProductName"; Expected = "ZapretDeck" },
        @{ Name = "FileDescription"; Expected = "ZapretDeck" },
        @{ Name = "InternalName"; Expected = "ZapretDeck" }
    )
    foreach ($c in $checks) {
        $actual = [string]$vi.($c.Name)
        if ($null -eq $actual) { $actual = "" }
        $actual = $actual.Trim()
        if ($actual -ne $c.Expected) {
            $problems.Add("$($c.Name) is '$actual', expected '$($c.Expected)'")
        } else {
            Write-Output "OK: $($c.Name) = $actual"
        }
    }
}

if ($problems.Count -eq 0) {
    $status = "PASSED"
    Write-Output "Artifact verification PASSED."
} else {
    $status = "FAILED"
    foreach ($p in $problems) {
        Write-Output "FAIL: $p"
    }
    Write-Output ("Artifact verification FAILED ({0} problem(s))." -f $problems.Count)
}

try {
    Add-Summary -SummaryFile $SummaryPath -Status $status -FileName $fileName -SizeBytes $sizeBytes `
        -ExpectedVersion $expectedVersion -Sha256 $sha256 -Problems $problems.ToArray()
} catch {
    Write-Output "WARNING: could not write summary file: $($_.Exception.Message)"
}

if ($problems.Count -eq 0) {
    exit 0
} else {
    exit 1
}
