<#
.SYNOPSIS
Record file-level edit events from one fresh local JSONL session.
.DESCRIPTION
Run from the checkout root. Pass -Live only when piping a new provider run
directly into this script. Do not replay transcripts. STORE Code hashes the
working file at import time, not at the time of the edit. Use an isolated
checkout without concurrent writers. This is reported attribution, not proof
of authorship. Keep the original pinned commit even if the agent commits.

Codex requires one completed turn and successful file_change add/update events.
Claude requires Edit, Write or MultiEdit and a matching tool_result with
is_error false. Missing acknowledgments, deletions, links, shell commands
and generated changes are skipped. Only the last successful edit per file is
recorded. The CLI may reject unchanged, unsupported or unreadable files.
Each CLI call is independent. A failed write does not undo earlier records.
.EXAMPLE
codex exec --json "..." | & .\scripts\Import-EditEvents.ps1 -Live -Provider Codex -RepoPath $repo -Base $base -Executable $storeCode
.EXAMPLE
claude -p "..." --output-format stream-json --verbose | & .\scripts\Import-EditEvents.ps1 -Live -Provider Claude -RepoPath $repo -Base $base -Executable $storeCode
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory, ValueFromPipeline)][AllowEmptyString()][string]$EventJson,
    [Parameter(Mandatory)][ValidateSet('Claude', 'Codex')][string]$Provider,
    [Parameter(Mandatory)][string]$RepoPath,
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-fA-F]{7,64}$')][string]$Base,
    [Parameter(Mandatory)][string]$Executable,
    [switch]$Live
)

begin {
    $ErrorActionPreference = 'Stop'
    if (!$Live -or !$MyInvocation.ExpectingInput) { throw 'Use -Live and pipe one fresh run directly.' }
    $exe = Get-Item -LiteralPath $Executable
    if ($exe.PSIsContainer -or ($env:OS -eq 'Windows_NT' -and $exe.Extension -ne '.exe')) {
        throw 'Expected the path to the STORE Code executable.'
    }
    $root = (Get-Item -LiteralPath $RepoPath -Force).FullName
    $prefix = git -C $root rev-parse --show-prefix
    if ($LASTEXITCODE -or $prefix) { throw 'RepoPath must be a Git checkout root.' }
    $sha = git -C $root rev-parse --verify --end-of-options "$Base^{commit}"
    if ($LASTEXITCODE -or $sha -notmatch '^[0-9a-f]{40}([0-9a-f]{24})?$') { throw 'Invalid base commit.' }

    $started = $false
    $completed = $false
    $pending = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::Ordinal)
    $edits = [Collections.Generic.List[object]]::new()

    function Add-RecordedEdit($FileName, $ToolId) {
        if ($FileName -isnot [string] -or !$FileName -or $FileName.Length -gt 4096 -or
            $ToolId -isnot [string] -or $ToolId -cnotmatch '^[A-Za-z0-9_.:-]{1,256}$') { return }
        if ($edits.Count -ge 256) { throw 'More than 256 edit events. Import canceled.' }
        $edits.Add(@{ Name = $FileName; Id = $ToolId })
    }

    function Get-ReviewPath([string]$FileName) {
        if ($FileName -match '[*?"<>|\p{Cc}]|(^|[\\/])\.\.([\\/]|$)|^[\\/]{2}') { return }
        try {
            $absolute = [IO.Path]::GetFullPath([IO.Path]::Combine($root, $FileName))
            $directory = $root.TrimEnd('\', '/') + [IO.Path]::DirectorySeparatorChar
            $comparison = [StringComparison]::Ordinal
            if ($env:OS -eq 'Windows_NT') { $comparison = [StringComparison]::OrdinalIgnoreCase }
            if (!$absolute.StartsWith($directory, $comparison)) { return }
            $relative = $absolute.Substring($directory.Length).Replace('\', '/')
            $partPath = $root
            foreach ($part in $relative.Split('/')) {
                if (!$part -or $part -match ':|[. ]$|^\.git$|^(con|prn|aux|nul|com[0-9]|lpt[0-9])(\.|$)') { return }
                $partPath = [IO.Path]::Combine($partPath, $part)
                if ([IO.File]::GetAttributes($partPath) -band [IO.FileAttributes]::ReparsePoint) { return }
            }
            if ([IO.File]::Exists($partPath)) { return $relative }
        } catch { return }
    }
}

process {
    if (![string]::IsNullOrWhiteSpace($EventJson)) {
        if ($completed) { throw 'Unexpected event after completion.' }
        $data = ConvertFrom-Json -InputObject $EventJson
        if ($data.type -isnot [string]) { throw 'Invalid event.' }
        if ($data.type -ceq 'error') { throw 'Provider error. No edits recorded.' }
        if ($Provider -eq 'Codex') {
            switch -CaseSensitive ($data.type) {
                'turn.started' {
                    if ($started) { throw 'Expected one Codex turn.' }
                    $started = $true
                }
                'turn.failed' { throw 'Codex turn failed.' }
                'item.completed' {
                    $item = $data.item
                    if ($started -and $item.type -ceq 'file_change' -and $item.status -ceq 'completed' -and $item.changes -is [array]) {
                        foreach ($change in $item.changes) {
                            if ($change.kind -cin 'add','update') { Add-RecordedEdit $change.path $item.id }
                        }
                    }
                }
                'turn.completed' {
                    if (!$started) { throw 'Missing Codex turn start.' }
                    $completed = $true
                }
            }
        } elseif ($data.type -ceq 'result') {
            if ($data.subtype -cne 'success' -or $data.is_error -isnot [bool] -or $data.is_error) {
                throw 'Claude did not report a successful result.'
            }
            $completed = $true
        } elseif ($data.message.content -is [array]) {
            foreach ($block in $data.message.content) {
                if ($data.type -ceq 'assistant' -and $block.type -ceq 'tool_use' -and
                    $block.name -cin 'Edit','Write','MultiEdit' -and $block.id -is [string] -and
                    $block.input.file_path -is [string]) {
                    if ($pending.Count -ge 256 -or $pending.ContainsKey($block.id)) { throw 'Ambiguous Claude tool stream.' }
                    $pending.Add($block.id, $block.input.file_path)
                } elseif ($data.type -ceq 'user' -and $block.type -ceq 'tool_result' -and
                    $block.tool_use_id -is [string] -and $pending.ContainsKey($block.tool_use_id)) {
                    if ($block.is_error -is [bool] -and !$block.is_error) {
                        Add-RecordedEdit $pending[$block.tool_use_id] $block.tool_use_id
                    }
                    [void]$pending.Remove($block.tool_use_id)
                }
            }
        }
    }
}

end {
    if (!$completed) { throw 'Incomplete session. No edits recorded.' }
    $paths = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::Ordinal)
    foreach ($edit in $edits) {
        $name = Get-ReviewPath $edit.Name
        if ($name) { $paths[$name] = $edit.Id }
    }

    $previous = $env:STORE_CODE_AGENT_ID
    Push-Location -LiteralPath $root
    try {
        if ([string]::IsNullOrWhiteSpace($previous)) { $env:STORE_CODE_AGENT_ID = $Provider }
        foreach ($entry in $paths.GetEnumerator()) {
            & $exe.FullName review --base $sha record-edit $entry.Key $entry.Value
            if ($LASTEXITCODE) { throw "Could not record edit for $($entry.Key)." }
        }
        "Recorded edits for $($paths.Count) files."
    } finally {
        $env:STORE_CODE_AGENT_ID = $previous
        Pop-Location
    }
}
