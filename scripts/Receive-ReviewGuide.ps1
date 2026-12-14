# Pipe one structured session into the existing worktree guide publisher.
[CmdletBinding()]
param(
    [Parameter(Mandatory, ValueFromPipeline)][AllowEmptyString()][string]$EventJson,
    [Parameter(Mandatory)][ValidateSet('Claude', 'Codex')][string]$Provider,
    [Parameter(Mandatory)][string]$RepoPath,
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-fA-F]{7,64}$')][string]$Base
)

begin {
    $ErrorActionPreference = 'Stop'
    $started = $false
    $completed = $false
    $lastMessage = $null
    $result = $null
}
process {
    if (![string]::IsNullOrWhiteSpace($EventJson)) {
        if ($completed) { throw 'Expected one session. Received data after the final result.' }
        $eventData = ConvertFrom-Json -InputObject $EventJson
        if ($eventData.type -isnot [string]) { throw 'Expected a JSON event with a type.' }
        if ($Provider -eq 'Claude') {
            if ($eventData.type -ceq 'result') {
                if ($eventData.subtype -cne 'success' -or $eventData.is_error -isnot [bool] -or $eventData.is_error) {
                    throw 'Claude did not report a successful result.'
                }
                $result = $eventData.structured_output
                $completed = $true
            }
        } else {
            switch -CaseSensitive ($eventData.type) {
                'turn.started' {
                    if ($started) { throw 'Expected one Codex turn.' }
                    $started = $true
                }
                'item.completed' {
                    if ($started -and $eventData.item.type -ceq 'agent_message') {
                        $lastMessage = $eventData.item.text
                    }
                }
                'turn.failed' { throw 'Codex turn failed.' }
                'error' { throw 'Codex reported an error.' }
                'turn.completed' {
                    if (!$started -or $lastMessage -isnot [string]) { throw 'Missing Codex final message.' }
                    $result = ConvertFrom-Json -InputObject $lastMessage
                    $completed = $true
                }
            }
        }
    }
}
end {
    if (!$completed -or $result.review_notes -isnot [array]) {
        throw 'Expected a completed session with a review_notes array.'
    }
    if ($result.review_notes.Count -gt 0) {
        $json = ConvertTo-Json -InputObject $result.review_notes -Depth 4 -Compress
        & (Join-Path $PSScriptRoot 'Set-ReviewGuide.ps1') -RepoPath $RepoPath -Base $Base -NotesJson $json -Merge
    }
}
