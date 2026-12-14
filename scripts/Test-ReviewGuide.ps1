# Offline fixtures for both providers. Only a fresh temporary Git checkout is touched.
$ErrorActionPreference = 'Stop'
$receive = Join-Path $PSScriptRoot 'Receive-ReviewGuide.ps1'
$publish = Join-Path $PSScriptRoot 'Set-ReviewGuide.ps1'
$parent = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\', '/')
$name = 'store-review-' + [guid]::NewGuid().ToString('N')
$repo = (New-Item -ItemType Directory -Path (Join-Path $parent $name)).FullName
try {
    git -C $repo init --quiet
    if ($LASTEXITCODE) { throw 'Could not initialize the test repository.' }
    git -C $repo -c user.name=Test -c user.email=test@example.org commit --quiet --allow-empty --no-gpg-sign -m base
    if ($LASTEXITCODE) { throw 'Could not create a test base.' }
    $base = git -C $repo rev-parse HEAD
    $guide = Join-Path $repo '.git/store-code-review.json'
    $file = Join-Path $repo 'source file.rs'
    [IO.File]::WriteAllText($file, 'old')
    $argsForGuide = @{ RepoPath = $repo; Base = $base }
    $manual = '[{"path":"source file.rs","line":1,"reason":"Manual review"}]'
    & $publish @argsForGuide -NotesJson $manual | Out-Null
    $oldHash = (Get-FileHash -LiteralPath $file).Hash
    [IO.File]::WriteAllText($file, "first`nsecond")
    $codex = @(
        '{"type":"turn.started"}'
        '{"type":"item.completed","item":{"type":"agent_message","text":"Progress"}}'
        '{"type":"item.completed","item":{"type":"agent_message","text":"{\"review_notes\":[{\"path\":\"source file.rs\",\"line\":2,\"reason\":\"Check rounding\"}]}"}}'
        '{"type":"turn.completed"}'
    )
    $claude = @(
        '{"type":"assistant","message":{"content":[]}}'
        '{"type":"result","subtype":"success","is_error":false,"structured_output":{"review_notes":[{"path":"source file.rs","line":1,"reason":"Check units"}]}}'
    )
    $codex | & $receive @argsForGuide -Provider Codex | Out-Null
    $claude | & $receive @argsForGuide -Provider Claude | Out-Null
    $claude | & $receive @argsForGuide -Provider Claude | Out-Null
    $data = ConvertFrom-Json -InputObject ([IO.File]::ReadAllText($guide))
    if ($data.base -ne $base -or $data.notes.Count -ne 3 -or $data.notes[0].sha256 -ne $oldHash -or
        $data.notes[1].sha256 -ne (Get-FileHash -LiteralPath $file).Hash -or $data.notes[1].line -ne 2 -or
        $data.notes[1].reason -ne 'Check rounding' -or $data.notes[2].reason -ne 'Check units') {
        throw 'Unexpected notes, duplicates or changed prior hashes.'
    }

    $original = [IO.File]::ReadAllText($guide)
    git -C $repo -c user.name=Test -c user.email=test@example.org commit --quiet --allow-empty --no-gpg-sign -m later
    if ($LASTEXITCODE) { throw 'Could not create a second test commit.' }
    $later = git -C $repo rev-parse HEAD
    $failed = $false
    try { $codex | & $receive -RepoPath $repo -Base $later -Provider Codex | Out-Null }
    catch { $failed = $_.Exception.Message -like '*different base*' }
    if (!$failed) { throw 'Merged a different base.' }

    '{"type":"result","subtype":"success","is_error":false,"structured_output":{"review_notes":[]}}' |
        & $receive @argsForGuide -Provider Claude | Out-Null
    foreach ($case in @(
        @{ Provider = 'Codex'; Events = $codex[0..2] }
        @{ Provider = 'Codex'; Events = $codex[0..2] + '{"type":"turn.failed"}' }
        @{ Provider = 'Codex'; Events = $codex + $codex }
        @{ Provider = 'Claude'; Events = $claude[1].Replace('false','true') }
        @{ Provider = 'Claude'; Events = $claude[1].Replace('source file.rs','../bad.rs') }
        @{ Provider = 'Claude'; Events = $claude[1].Replace('Check units','bad\u202enote') }
        @{ Provider = 'Claude'; Events = $claude[1].Replace('review_notes','other') }
    )) {
        $failed = $false
        try { $case.Events | & $receive @argsForGuide -Provider $case.Provider | Out-Null }
        catch { $failed = $true }
        if (!$failed) { throw 'Invalid session was accepted.' }
    }
    if ([IO.File]::ReadAllText($guide) -cne $original) { throw 'A rejected or empty session changed the guide.' }

    & $publish @argsForGuide -NotesJson '[]' | Out-Null
    $empty = ConvertFrom-Json -InputObject ([IO.File]::ReadAllText($guide))
    if ($empty.notes -isnot [array] -or $empty.notes.Count -ne 0) { throw 'Manual clear failed.' }
    $codex | & $receive @argsForGuide -Provider Codex | Out-Null
    $single = ConvertFrom-Json -InputObject ([IO.File]::ReadAllText($guide))
    if ($single.notes -isnot [array] -or $single.notes.Count -ne 1) { throw 'Single-note merge failed.' }
    'Review guide session fixtures passed.'
} finally {
    $resolved = (Resolve-Path -LiteralPath $repo).ProviderPath
    if ((Split-Path -Parent $resolved) -eq $parent -and (Split-Path -Leaf $resolved) -eq $name) {
        Remove-Item -LiteralPath $resolved -Recurse -Force
    }
}
