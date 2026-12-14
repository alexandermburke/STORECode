# Prepare the four Windows comparison projects described in docs/benchmarks.md.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Destination,
    [ValidateSet('Create', 'ReReview', 'Restore')][string]$Action = 'Create'
)

$ErrorActionPreference = 'Stop'
$utf8 = [Text.UTF8Encoding]::new($false, $true)
$root = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Destination)
$baseText = ((1..50 | ForEach-Object { "old $_" }) -join "`n") + "`n"
$draft = $baseText.Replace('old ', 'new ')
$revision = $draft.Replace("new 25`n", "updated 25`n")
$names = 1..100 | ForEach-Object { '{0:000}.txt' -f $_ }

# Never let an inherited Git environment redirect these writes into another checkout.
foreach ($name in 'GIT_DIR', 'GIT_WORK_TREE', 'GIT_INDEX_FILE', 'GIT_COMMON_DIR', 'GIT_OBJECT_DIRECTORY') {
    if ([Environment]::GetEnvironmentVariable($name)) { throw "Unset $name before running this script." }
}

function Invoke-FixtureGit([string]$Folder, [string[]]$Arguments) {
    $output = git -C $Folder @Arguments
    if ($LASTEXITCODE -ne 0) { throw "Git $($Arguments[0]) failed in $Folder." }
    $output
}

if ($Action -eq 'Create') {
    # No -Force. A repeated run must never initialize or stage an existing directory.
    New-Item -ItemType Directory -Path $root | Out-Null
    foreach ($number in 1..4) {
        $repo = Join-Path $root "repo-$number"
        New-Item -ItemType Directory -Path $repo | Out-Null
        Invoke-FixtureGit $repo @('init', '--quiet', '--template=', '-b', 'main')
        Invoke-FixtureGit $repo @('config', '--local', 'core.autocrlf', 'false')
        foreach ($name in $names) {
            [IO.File]::WriteAllText((Join-Path $repo $name), $baseText, $utf8)
        }
        Invoke-FixtureGit $repo (@('add', '-f', '--') + $names)
        Invoke-FixtureGit $repo @(
            '-c', 'user.name=STORE Code Benchmark', '-c', 'user.email=fixture@example.invalid',
            '-c', 'core.hooksPath=.git/hooks', 'commit', '--no-gpg-sign', '--quiet', '-m', 'Benchmark baseline'
        )
        $base = Invoke-FixtureGit $repo @('rev-parse', 'HEAD')
        [IO.File]::WriteAllText((Join-Path $repo '.git/store-code-benchmark-base'), $base, $utf8)
        foreach ($name in $names) {
            [IO.File]::WriteAllText((Join-Path $repo $name), $draft, $utf8)
        }
        $stats = @(Invoke-FixtureGit $repo @('diff', '--no-ext-diff', '--numstat', 'HEAD', '--'))
        $expected = $names | ForEach-Object { "50`t50`t$_" }
        if (($stats -join "`n") -cne ($expected -join "`n")) {
            throw "Expected 100 files with 50 additions and 50 deletions each in $repo."
        }
        [pscustomobject]@{
            Path = $repo
            Base = $base
            Files = $stats.Count
            AddedLines = 50 * $stats.Count
            RemovedLines = 50 * $stats.Count
        }
    }
    return
}

# Only the re-review scenario changes the fixture. Leave unrelated edits alone.
$repo = Join-Path $root 'repo-1'
$file = Join-Path $repo '005.txt'
$gitDir = Join-Path $repo '.git'
$marker = Join-Path $gitDir 'store-code-benchmark-base'
foreach ($path in $root, $repo, $gitDir, $marker, $file) {
    if ([IO.File]::GetAttributes($path) -band [IO.FileAttributes]::ReparsePoint) {
        throw "Expected an unlinked benchmark path: $path"
    }
}
$base = Invoke-FixtureGit $repo @('rev-parse', 'HEAD')
if (![IO.File]::ReadAllText($marker, $utf8).Equals($base)) {
    throw 'The benchmark base changed. Choose a fresh destination.'
}
$expected = $draft
$replacement = $revision
if ($Action -eq 'Restore') {
    $expected = $revision
    $replacement = $draft
}
if (!$utf8.GetString([IO.File]::ReadAllBytes($file)).Equals($expected)) {
    throw "Unexpected contents in $file. No changes made."
}

# Publish one complete edit so the file watcher never reads a partial write.
$temp = Join-Path $gitDir ([IO.Path]::GetRandomFileName())
try {
    [IO.File]::WriteAllText($temp, $replacement, $utf8)
    $started = [DateTimeOffset]::Now
    [IO.File]::Replace($temp, $file, [NullString]::Value)
    [pscustomobject]@{ Path = $file; Action = $Action; WriteStarted = $started.ToString('o') }
} finally {
    if ([IO.File]::Exists($temp)) { [IO.File]::Delete($temp) }
}
