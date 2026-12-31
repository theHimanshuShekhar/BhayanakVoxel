# The GPU region trial (#562): how much sooner near ground arrives when the GPU makes plain
# ground. Each round runs, in turn: main plus the load measure, this branch with
# `--region-jobs --gpu-regions off`, and with `--gpu-regions on`. The base is built in a work tree
# and target folder of its own (target\load-base). Run it on a machine doing nothing else. At the
# end it prints the medians. It works in Windows PowerShell 5.1 and in PowerShell 7.
# Usage: powershell -ExecutionPolicy Bypass -File scripts\gpu-regions-4090.ps1 [-Runs 3]
#        [-Base origin/bench/load-near-main] [-Edges gpu|cpu] [-Wanted <regions>] [-Log <file>]
# -Wanted sets the most regions the GPU maker holds at once (0: four a thread).
param(
    [int]$Runs = 3,
    [string]$Base = 'origin/bench/load-near-main',
    [ValidateSet('gpu', 'cpu')][string]$Edges = 'gpu',
    [int]$Wanted = 0,
    [string]$Log = ''
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
$tree = Join-Path $root 'target\load-base'
if (-not $Log) { $Log = Join-Path $root 'target\gpu-regions-4090.log' }

# Native programs write progress to standard error: judge them by their exit code only.
function Invoke-Native([string]$what, [scriptblock]$run) {
    $ErrorActionPreference = 'Continue'
    & $run
    if ($LASTEXITCODE -ne 0) { throw "$what failed with exit code $LASTEXITCODE" }
}

Invoke-Native 'git worktree prune' { git worktree prune }
if (-not (Test-Path (Join-Path $tree '.git'))) {
    Invoke-Native 'git worktree add' { git worktree add --detach $tree $Base }
}
Invoke-Native 'git checkout' { git -C $tree checkout -q --detach $Base }

$target = $env:CARGO_TARGET_DIR
Push-Location $tree
$env:CARGO_TARGET_DIR = Join-Path $tree 'target'
Invoke-Native 'base build' { cargo build --release -p client }
Pop-Location
$env:CARGO_TARGET_DIR = $target
Invoke-Native 'branch build' { cargo build --release -p client }
if (-not $target) { $target = Join-Path $root 'target' }
$main = Join-Path $tree 'target\release\client.exe'
$branch = Join-Path $target 'release\client.exe'

$head = (git log -1 --format='%h %s')
$baseHead = (git -C $tree log -1 --format='%h %s')
"base $baseHead, branch $head, edges $Edges, wanted $Wanted" | Tee-Object -FilePath $Log

$builds = [ordered]@{
    main = @{ Client = $main; Switches = @() }
    off  = @{ Client = $branch; Switches = @('--region-jobs', '--gpu-regions', 'off') }
    on   = @{ Client = $branch; Switches = @('--region-jobs', '--gpu-regions', 'on', '--gpu-edges', $Edges) }
}
if ($Wanted -gt 0) { $builds.on.Switches += '--gpu-wanted', "$Wanted" }
$lines = @{}
foreach ($place in 'spawn', 'coast') {
    foreach ($run in 1..$Runs) {
        foreach ($name in $builds.Keys) {
            $others = @(Get-Process cargo, rustc, cargo-nextest, clippy-driver -ErrorAction SilentlyContinue).Count
            "== $place, run $run, $name; $others other build or test processes" | Tee-Object -FilePath $Log -Append
            $client = $builds[$name].Client
            $switches = $builds[$name].Switches
            $ErrorActionPreference = 'Continue'
            $out = & $client bench --load-near $place @switches 2>$null
            $code = $LASTEXITCODE
            $ErrorActionPreference = 'Stop'
            if ($code -ne 0) { throw "$name at $place failed with exit code $code" }
            $load = @($out | Where-Object { $_ -like 'LOAD*' })
            $load | Tee-Object -FilePath $Log -Append
            $key = "$name $place"
            if (-not $lines.ContainsKey($key)) { $lines[$key] = @() }
            $lines[$key] += $load
        }
    }
}

function Get-Median([double[]]$values) {
    if (-not $values -or $values.Count -eq 0) { return '-' }
    $sorted = @($values | Sort-Object)
    $n = $sorted.Count
    ($sorted[[math]::Floor(($n - 1) / 2)] + $sorted[[math]::Floor($n / 2)]) / 2
}

# Each "LOAD <place>: ..." line is words and numbers. A line's words (its numbers taken out) name
# it, so each number's median is over the runs' lines with the same words. The medians are put
# back between the words: the output reads as the load measure's own lines.
function Show-Medians([string]$place) {
    $number = '(?<![A-Za-z0-9.])\d+(?:\.\d+)?'
    $shapes = [ordered]@{}
    foreach ($name in $builds.Keys) {
        foreach ($line in $lines["$name $place"]) {
            $shape = [regex]::Replace($line, $number, '#')
            if (-not $shapes.Contains($shape)) { $shapes[$shape] = @{} }
            if (-not $shapes[$shape].ContainsKey($name)) { $shapes[$shape][$name] = @() }
            $found = @([regex]::Matches($line, $number) | ForEach-Object { [double]$_.Value })
            $shapes[$shape][$name] += , $found
        }
    }
    foreach ($shape in $shapes.Keys) {
        ''
        $words = $shape.Split('#')
        foreach ($name in $builds.Keys) {
            $rows = $shapes[$shape][$name]
            if (-not $rows) { continue }
            $text = $words[0]
            for ($i = 0; $i -lt $words.Count - 1; $i++) {
                $median = Get-Median ([double[]]@($rows | ForEach-Object { $_[$i] }))
                $text += [string][math]::Round($median, 3) + $words[$i + 1]
            }
            "{0,-4} {1}" -f $name, $text
        }
    }
}

"`nmedians of $Runs runs, by build" | Tee-Object -FilePath $Log -Append
foreach ($place in 'spawn', 'coast') {
    "`n=== $place" | Tee-Object -FilePath $Log -Append
    Show-Medians $place | Tee-Object -FilePath $Log -Append
}
"log: $Log"
