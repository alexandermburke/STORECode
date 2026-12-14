# Offline relay fixture. Build a tiny argument recorder in an isolated checkout.
# Requires Git and rustc. Never launches a provider or changes a real review.
$ErrorActionPreference = 'Stop'
$import = Join-Path $PSScriptRoot 'Import-EditEvents.ps1'
$parent = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\', '/')
$name = 'store-edit-' + [guid]::NewGuid().ToString('N')
$repo = (New-Item -ItemType Directory -Path (Join-Path $parent $name)).FullName
$previous = $env:STORE_CODE_AGENT_ID
try {
    $stub = Join-Path $repo 'recorder.rs'
    $exe = Join-Path $repo 'store-code.exe'
    [IO.File]::WriteAllText($stub, @'
fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    assert_eq!(args.len(), 6);
    assert!(std::path::Path::new(".git").is_dir());
    println!("{}|{}", std::env::var("STORE_CODE_AGENT_ID").unwrap(), args.join("|"));
}
'@)
    & rustc $stub -o $exe
    if ($LASTEXITCODE) { throw 'Cannot build offline test recorder.' }
    git -C $repo init --quiet
    if ($LASTEXITCODE) { throw 'Cannot create test checkout.' }
    git -C $repo -c user.name=Test -c user.email=test@example.org commit --quiet --allow-empty --no-gpg-sign -m base
    if ($LASTEXITCODE) { throw 'Cannot create test commit.' }
    $sha = git -C $repo rev-parse HEAD
    $file = Join-Path $repo 'file a.rs'
    [IO.File]::WriteAllText($file, 'test')
    $options = @{ RepoPath = $repo; Base = $sha.Substring(0, 9); Executable = $exe }
    $codex = @(
        '{"type":"turn.started"}'
        '{"type":"item.completed","item":{"type":"file_change","id":"first","status":"completed","changes":[{"kind":"add","path":"file a.rs"}]}}'
        '{"type":"item.completed","item":{"type":"file_change","id":"last","status":"completed","changes":[{"kind":"update","path":"file a.rs"},{"kind":"update","path":"missing.rs"},{"kind":"update","path":"../outside"},{"kind":"add","path":".git/HEAD"},{"kind":"delete","path":"recorder.rs"}]}}'
        '{"type":"item.completed","item":{"type":"file_change","id":"failed","status":"failed","changes":[{"kind":"update","path":"file a.rs"}]}}'
        '{"type":"item.completed","item":{"type":"command_execution","id":"shell","status":"completed","changes":[{"kind":"add","path":"recorder.rs"}]}}'
        '{"type":"turn.completed"}'
    )
    $env:STORE_CODE_AGENT_ID = 'terminal-3'
    $out = @($codex | & $import @options -Provider Codex -Live)
    if ($out.Count -ne 2 -or $out[0] -cne "terminal-3|review|--base|$sha|record-edit|file a.rs|last") { throw "Unexpected Codex arguments: $out" }

    $quoted = ConvertTo-Json -InputObject $file -Compress
    $claude = @(
        ('{"type":"assistant","message":{"content":[{"type":"tool_use","id":"ok","name":"Write","input":{"file_path":' + $quoted + '}},{"type":"tool_use","id":"fail","name":"Edit","input":{"file_path":"file a.rs"}},{"type":"tool_use","id":"unknown","name":"MultiEdit","input":{"file_path":"recorder.rs"}}]}}')
        '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"ok","is_error":false},{"type":"tool_result","tool_use_id":"fail","is_error":true},{"type":"tool_result","tool_use_id":"unknown"},{"type":"tool_result","tool_use_id":"wrong","is_error":false}]}}'
        '{"type":"result","subtype":"success","is_error":false}'
    )
    $env:STORE_CODE_AGENT_ID = $null
    $out = @($claude | & $import @options -Provider Claude -Live)
    if ($out.Count -ne 2 -or $out[0] -cne "Claude|review|--base|$sha|record-edit|file a.rs|ok" -or $env:STORE_CODE_AGENT_ID) { throw "Unexpected Claude arguments: $out" }

    foreach ($case in @(
        @{ Provider='Codex'; Events=$codex; Live=$false }
        @{ Provider='Codex'; Events=$codex[0..3]; Live=$true }
        @{ Provider='Codex'; Events=$codex[0..3] + '{"type":"turn.failed"}'; Live=$true }
        @{ Provider='Codex'; Events=$codex + $codex; Live=$true }
        @{ Provider='Claude'; Events=$claude[0..1] + '{"type":"result","subtype":"success","is_error":true}'; Live=$true }
    )) {
        $failed = $false
        $published = [Collections.Generic.List[string]]::new()
        try {
            $case.Events | & $import @options -Provider $case.Provider -Live:$case.Live | ForEach-Object { $published.Add($_) }
        } catch { $failed = $true }
        if (!$failed -or $published.Count) { throw 'Invalid stream reached the recorder.' }
    }
    'Edit event fixtures passed.'
} finally {
    $env:STORE_CODE_AGENT_ID = $previous
    $resolved = (Resolve-Path -LiteralPath $repo).ProviderPath
    if ((Split-Path -Parent $resolved) -eq $parent -and (Split-Path -Leaf $resolved) -eq $name) {
        Remove-Item -LiteralPath $resolved -Recurse -Force
    }
}
