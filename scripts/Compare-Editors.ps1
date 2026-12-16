# Compare STORE Code and VS Code with the same project open in each.
# Opens temporary windows with throwaway profiles. Your own sessions, settings
# and extensions are not read or changed. Build the release app first.
[CmdletBinding()]
param(
    [string]$Executable,
    [string]$VSCode = (Join-Path $env:LOCALAPPDATA 'Programs\Microsoft VS Code\Code.exe'),
    [string]$Source,
    # The project is checked out with the edits since this commit uncommitted.
    [string]$Base = 'HEAD~3',
    [int]$Trials = 5,
    [int]$Settle = 30,
    [int]$Samples = 15
)
$ErrorActionPreference = 'Stop'
# Windows PowerShell leaves $PSScriptRoot empty in parameter defaults.
if (!$Executable) { $Executable = Join-Path $PSScriptRoot '..\target\release\store-code.exe' }
if (!$Source) { $Source = Join-Path $PSScriptRoot '..' }
$Executable = (Resolve-Path -LiteralPath $Executable).Path
$VSCode = (Resolve-Path -LiteralPath $VSCode).Path
$work = Join-Path ([IO.Path]::GetTempPath()) "store-compare-$PID"
$project = Join-Path $work 'project'
$profileDir = Join-Path $work 'vscode'
$local = Join-Path $work 'local'
New-Item -ItemType Directory -Path "$profileDir\User", $local | Out-Null

$commit = git -C $Source rev-parse --verify "$Base^{commit}"
if ($LASTEXITCODE) { throw "Unknown base $Base" }
git clone --quiet --no-hardlinks -c core.longpaths=true $Source $project
if ($LASTEXITCODE) { throw 'Clone failed.' }
git -C $project reset --quiet $commit
if ($LASTEXITCODE) { throw 'Reset failed.' }
# An update during a trial would distort it. Everything else stays default.
[IO.File]::WriteAllText("$profileDir\User\settings.json", '{"update.mode":"none"}')

$apps = [ordered]@{
    'STORE Code' = @{ File = $Executable; Args = "`"$project`"" }
    'VS Code'    = @{ File = $VSCode; Args = "--user-data-dir `"$profileDir`" --extensions-dir `"$work\extensions`" --shared-data-dir `"$work\shared`" --agent-plugins-dir `"$work\plugins`" --disable-extensions --disable-workspace-trust --new-window `"$project`"" }
}

# The app's own processes, helpers included. Short-lived Git commands are not.
function Get-AppTree([int]$Root, [string]$Name) {
    $all = Get-CimInstance Win32_Process -Property ProcessId, ParentProcessId, Name
    $ids = [Collections.Generic.List[int]]::new()
    $ids.Add($Root)
    for ($i = 0; $i -lt $ids.Count; $i++) {
        foreach ($p in $all) {
            if ($p.ParentProcessId -eq $ids[$i] -and $p.Name -eq $Name -and !$ids.Contains([int]$p.ProcessId)) {
                $ids.Add([int]$p.ProcessId)
            }
        }
    }
    $ids
}

function Measure-App([string]$Label, [int]$Trial) {
    $app = $apps[$Label]
    $info = [Diagnostics.ProcessStartInfo]::new($app.File, $app.Args)
    $info.UseShellExecute = $false
    $info.WorkingDirectory = $work
    if ($Label -eq 'STORE Code') { $info.EnvironmentVariables['LOCALAPPDATA'] = $local }
    # Let a run from inside an editor terminal behave like a normal launch.
    $info.EnvironmentVariables.Remove('ELECTRON_RUN_AS_NODE')
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $root = [Diagnostics.Process]::Start($info)
    $ids = @($root.Id)
    try {
        while ($true) {
            $root.Refresh()
            if ($root.HasExited) { throw "$Label exited during launch." }
            if ($root.MainWindowHandle -ne [IntPtr]::Zero) { break }
            if ($clock.Elapsed.TotalSeconds -gt 60) { throw "$Label opened no window." }
            Start-Sleep -Milliseconds 5
        }
        $window = $clock.Elapsed.TotalMilliseconds
        Start-Sleep -Seconds $Settle
        $ids = @(Get-AppTree $root.Id (Split-Path $app.File -Leaf))
        $private = @(); $working = @()
        # A helper can exit at any time. Compare CPU only for those still running.
        $start = @{}
        Get-Process -Id $ids -ErrorAction SilentlyContinue | ForEach-Object { $start[$_.Id] = $_.CPU }
        $clock.Restart()
        foreach ($i in 1..$Samples) {
            Start-Sleep -Seconds 1
            $now = @(Get-Process -Id $ids -ErrorAction SilentlyContinue)
            $private += ($now | Measure-Object PrivateMemorySize64 -Sum).Sum / 1MB
            $working += ($now | Measure-Object WorkingSet64 -Sum).Sum / 1MB
        }
        $used = ($now | Where-Object { $start.ContainsKey($_.Id) } |
            ForEach-Object { $_.CPU - $start[$_.Id] } | Measure-Object -Sum).Sum
        [pscustomobject]@{
            app = $Label; trial = $Trial
            windowMs = [math]::Round($window)
            processes = $now.Count
            privateMiB = [math]::Round(($private | Measure-Object -Average).Average, 1)
            workingMiB = [math]::Round(($working | Measure-Object -Average).Average, 1)
            idleCpuOneCore = [math]::Round(100 * $used / $clock.Elapsed.TotalSeconds, 2)
        }
    } finally {
        # Only processes started above.
        $root.Refresh()
        if (!$root.HasExited) { [void]$root.CloseMainWindow(); [void]$root.WaitForExit(5000) }
        foreach ($id in $ids) { Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
        Start-Sleep -Seconds 2
    }
}

function Get-Median($values) {
    $sorted = @($values | Sort-Object)
    $sorted[[math]::Floor($sorted.Count / 2)]
}

# One discarded launch each, so first-run setup stays out of the numbers.
$settleTime = $Settle; $Settle = 10
foreach ($label in $apps.Keys) { [void](Measure-App $label 0) }
$Settle = $settleTime
$rows = foreach ($trial in 1..$Trials) {
    $order = @($apps.Keys)
    if ($trial % 2 -eq 0) { [array]::Reverse($order) }
    foreach ($label in $order) { Measure-App $label $trial }
}

$version = (Get-Item -LiteralPath $VSCode).VersionInfo.ProductVersion
# The Windows installer keeps old versions beside the current one.
$folder = Get-ChildItem -LiteralPath (Split-Path $VSCode) -Directory | Where-Object {
    $package = Join-Path $_.FullName 'resources\app\package.json'
    (Test-Path -LiteralPath $package) -and $version.StartsWith((Get-Content -Raw -LiteralPath $package | ConvertFrom-Json).version)
} | Select-Object -First 1
$size = if ($folder) { (Get-ChildItem -LiteralPath $folder.FullName -Recurse -File | Measure-Object Length -Sum).Sum + (Get-Item -LiteralPath $VSCode).Length }
"VS Code $version, base $commit, files changed: $(@(git -C $project status --porcelain).Count)"
"On disk MiB: STORE Code $([math]::Round((Get-Item -LiteralPath $Executable).Length/1MB,1)), VS Code $([math]::Round($size/1MB,1))"
$rows | ConvertTo-Csv -NoTypeInformation
foreach ($group in $rows | Group-Object app) {
    [pscustomobject]@{
        app = $group.Name
        windowMs = Get-Median $group.Group.windowMs
        processes = Get-Median $group.Group.processes
        privateMiB = Get-Median $group.Group.privateMiB
        workingMiB = Get-Median $group.Group.workingMiB
        idleCpuOneCore = Get-Median $group.Group.idleCpuOneCore
    } | Format-List | Out-String
}
foreach ($group in $rows | Group-Object app) {
    foreach ($name in 'windowMs', 'privateMiB', 'idleCpuOneCore') {
        $range = $group.Group.$name | Measure-Object -Minimum -Maximum
        "$($group.Name) $name range: $($range.Minimum) to $($range.Maximum)"
    }
}
"Temporary files: $work"
