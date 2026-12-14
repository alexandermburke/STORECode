# Publish a complete list of focus notes for this worktree. Pass [] to clear it.
param(
    [string]$RepoPath = '.',
    [Parameter(Mandatory)][string]$Base,
    [Parameter(Mandatory)][string]$NotesJson,
    [switch]$Merge
)

$ErrorActionPreference = 'Stop'
$utf8 = [Text.UTF8Encoding]::new($false, $true)
$repo = (Get-Item -LiteralPath $RepoPath -Force).FullName
$encoding = [Console]::OutputEncoding
try {
    [Console]::OutputEncoding = $utf8
    $root = git -C $repo rev-parse --show-toplevel
    if ($LASTEXITCODE -ne 0) { throw 'Choose a Git working tree.' }
    $commit = git -C $root rev-parse --verify --end-of-options "$Base^{commit}"
    if ($LASTEXITCODE -ne 0 -or $commit -notmatch '^[0-9a-f]{40}([0-9a-f]{24})?$') {
        throw 'Base must resolve to a commit.'
    }
    $target = git -C $root rev-parse --git-path store-code-review.json
    if ($LASTEXITCODE -ne 0 -or !$target) { throw 'Cannot locate the review guide.' }
} finally {
    [Console]::OutputEncoding = $encoding
}
if (![IO.Path]::IsPathRooted($target)) { $target = Join-Path $root $target }

# Keep single-note and empty arrays intact on Windows PowerShell 5.1.
$parsed = ConvertFrom-Json -InputObject ('{"notes":' + $NotesJson + '}')
if ($parsed.notes -isnot [array] -or $parsed.notes.Count -gt 100 -or @($parsed.PSObject.Properties).Count -ne 1) {
    throw 'NotesJson must be an array with at most 100 entries.'
}
$notes = foreach ($note in $parsed.notes) {
    $path = $note.path
    $reason = $note.reason
    $line = $note.line
    if ($path -isnot [string] -or $utf8.GetByteCount($path) -gt 4096 -or $path -match '[\\:*?"<>|\p{Cc}\u061c\u200b-\u200f\u2028-\u202e\u2060-\u206f\ufeff]') {
        throw 'Use a repository-relative path with forward slashes, up to 4096 bytes.'
    }
    if (($line -isnot [int] -and $line -isnot [long]) -or $line -lt 1 -or $line -gt [int]::MaxValue) {
        throw "Expected a positive line number for $path."
    }
    if ($reason -isnot [string] -or !$reason.Trim() -or $reason.Length -gt 280 -or $reason -match '[\p{Cc}\u061c\u200b-\u200f\u2028-\u202e\u2060-\u206f\ufeff]') {
        throw "Expected 1 to 280 characters of plain text for $path."
    }
    $source = $root
    foreach ($part in $path.Split('/')) {
        if (!$part -or $part -match '[. ]$|^\.git$|^(con|prn|aux|nul|com[0-9]|lpt[0-9])(\.|$)') {
            throw "Invalid repository path: $path"
        }
        $source = Join-Path $source $part
        if ([IO.File]::GetAttributes($source) -band [IO.FileAttributes]::ReparsePoint) {
            throw "Linked paths are unsupported: $path"
        }
    }
    if (![IO.File]::Exists($source)) { throw "Expected a file: $path" }
    $hash = (Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash.ToLowerInvariant()
    [ordered]@{ path = $path; sha256 = $hash; line = $line; reason = $reason.Trim() }
}

# Exclude overlapping publishers from the read/merge/replace window.
$lock = [IO.FileStream]::new("$target.lock", [IO.FileMode]::CreateNew, [IO.FileAccess]::Write,
    [IO.FileShare]::None, 4096, [IO.FileOptions]::DeleteOnClose)
try {
    if ($Merge) {
        # Keep original hashes so previously stale notes cannot become current.
        $combined = @()
        if ([IO.File]::Exists($target)) {
            $existing = Get-Item -LiteralPath $target -Force
            if ($existing.Length -gt 256KB -or ($existing.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
                throw 'Cannot merge this review guide.'
            }
            $previous = ConvertFrom-Json -InputObject ([IO.File]::ReadAllText($target, $utf8))
            if ($previous.base -cne $commit -or $previous.notes -isnot [array]) {
                throw 'Existing review guide has a different base or invalid format. Check it before replacing it.'
            }
            $combined = @($previous.notes)
        }
        foreach ($note in $notes) {
            $duplicate = $combined | Where-Object {
                $_.path -ceq $note.path -and $_.line -eq $note.line -and
                $_.sha256 -ceq $note.sha256 -and $_.reason -ceq $note.reason
            }
            if (!$duplicate) { $combined += $note }
        }
        if ($combined.Count -gt 100) { throw 'Merged guide exceeds 100 notes. Consolidate the existing guide first.' }
        $notes = $combined
    }

    $guide = [ordered]@{ base = $commit; notes = @($notes) }
    $json = ConvertTo-Json -InputObject $guide -Depth 4 -Compress
    if ($utf8.GetByteCount($json) -gt 256KB) { throw 'Review guide exceeds 256 KiB.' }
    $temp = Join-Path (Split-Path -Parent $target) ([IO.Path]::GetRandomFileName())
    try {
        [IO.File]::WriteAllText($temp, $json, $utf8)
        if ([IO.File]::Exists($target)) {
            [IO.File]::Replace($temp, $target, [NullString]::Value)
        } else {
            [IO.File]::Move($temp, $target)
        }
        $target
    } finally {
        if ([IO.File]::Exists($temp)) { [IO.File]::Delete($temp) }
    }
} finally {
    $lock.Dispose()
}
