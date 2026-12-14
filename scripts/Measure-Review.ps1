# Measure only the STORE Code process. This command opens a temporary GPUI window.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Destination,
    [string]$Executable = (Join-Path $PSScriptRoot '..\target\release\store-code.exe')
)
$ErrorActionPreference = 'Stop'
$paths = 1..4 | ForEach-Object {
    $path = Join-Path $Destination "repo-$_"
    if (!(Test-Path -LiteralPath (Join-Path $path '.git/store-code-benchmark-base'))) {
        throw "Expected a synthetic benchmark fixture in $path."
    }
    (Resolve-Path -LiteralPath $path).Path
}
$results = [Collections.Generic.List[object]]::new()
$timer = [Diagnostics.Stopwatch]::StartNew()
& $Executable --bench-ui @paths | ForEach-Object {
    if ($_ -match '^STORE_BENCH pid=(\d+)') {
        $appId=[int]$Matches[1]
        $_
        Start-Sleep -Seconds 60
        foreach ($i in 1..30) {
            $proc=Get-Process -Id $appId -ErrorAction Stop
            $results.Add([pscustomobject]@{
                sample=$i
                workingMiB=[math]::Round($proc.WorkingSet64/1MB,2)
                privateMiB=[math]::Round($proc.PrivateMemorySize64/1MB,2)
                cpu=$proc.CPU
                elapsed=$timer.Elapsed.TotalSeconds
            })
            if ($i -lt 30) {Start-Sleep -Milliseconds 1000}
        }
    }
}
if ($LASTEXITCODE -or $results.Count -ne 30) { throw 'Incomplete benchmark run.' }
$results | ConvertTo-Csv -NoTypeInformation
$results | Measure-Object workingMiB,privateMiB -Minimum -Maximum -Average |
    Format-Table Property,Minimum,Maximum,Average
$duration=$results[-1].elapsed-$results[0].elapsed
"Idle CPU percent = $([math]::Round(100*($results[-1].cpu-$results[0].cpu)/$duration/[Environment]::ProcessorCount,3))"
