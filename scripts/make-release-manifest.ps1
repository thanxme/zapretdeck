# Generates latest.json for a GitHub Release of ZapretDeck.
#
# The manifest is downloaded by the built-in updater from
# https://github.com/thanxme/zapretdeck/releases/latest/download/latest.json
# and must match the parser in src/update.rs (parse_manager_manifest):
#   schema   - always 1
#   version  - X.Y.Z (without a leading "v")
#   url      - https://github.com/<owner>/<repo>/releases/download/vX.Y.Z/ZapretDeck.exe
#   sha256   - 64 lowercase hex characters of the exe
#   size     - exe size in bytes
#   notes    - release notes shown in the update dialog
#
# ASCII-only on purpose: Windows PowerShell 5.1 reads BOM-less scripts in the
# system code page. Output JSON is UTF-8 without BOM.
#
# Exit codes: 0 - ok, 1 - validation or IO error.

[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$ExePath,
    [Parameter(Mandatory = $true)][string]$Version,
    [Parameter(Mandatory = $true)][string]$Tag,
    [Parameter(Mandatory = $true)][string]$OutPath,
    [string]$NotesFile = "",
    [string]$Repo = "thanxme/zapretdeck"
)

$ErrorActionPreference = "Stop"

try {
    if ($Version -notmatch '^[0-9]+\.[0-9]+\.[0-9]+$') {
        throw "Version must be X.Y.Z, got '$Version'"
    }
    if ($Tag -ne "v$Version") {
        throw "Tag '$Tag' does not match version '$Version' (expected 'v$Version')"
    }
    if (-not (Test-Path -LiteralPath $ExePath -PathType Leaf)) {
        throw "exe not found: $ExePath"
    }
    $exe = Get-Item -LiteralPath $ExePath
    if ($exe.Length -le 0) {
        throw "exe is empty: $ExePath"
    }
    $sha256 = (Get-FileHash -LiteralPath $ExePath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($sha256 -notmatch '^[0-9a-f]{64}$') {
        throw "unexpected SHA-256 value: $sha256"
    }

    $notes = ""
    if ($NotesFile -ne "") {
        if (-not (Test-Path -LiteralPath $NotesFile -PathType Leaf)) {
            throw "notes file not found: $NotesFile"
        }
        $notes = [IO.File]::ReadAllText((Resolve-Path -LiteralPath $NotesFile).Path, [Text.Encoding]::UTF8)
        $notes = $notes.TrimEnd() + "`n"
    }

    $url = "https://github.com/$Repo/releases/download/$Tag/ZapretDeck.exe"
    $manifest = [ordered]@{
        schema  = 1
        version = $Version
        url     = $url
        sha256  = $sha256
        size    = [int64]$exe.Length
        notes   = $notes
    }
    $json = $manifest | ConvertTo-Json -Depth 4

    $outDir = Split-Path -Parent $OutPath
    if ($outDir -and -not (Test-Path -LiteralPath $outDir)) {
        New-Item -ItemType Directory -Force -Path $outDir | Out-Null
    }
    $utf8 = New-Object System.Text.UTF8Encoding($false)
    [IO.File]::WriteAllText($OutPath, $json + "`n", $utf8)

    Write-Output "version : $Version"
    Write-Output "tag     : $Tag"
    Write-Output "url     : $url"
    Write-Output "size    : $($exe.Length) bytes"
    Write-Output "sha256  : $sha256"
    Write-Output "manifest: $OutPath"
    Write-Output "OK: latest.json written."
    exit 0
} catch {
    Write-Output "ERROR: $($_.Exception.Message)"
    exit 1
}
