# Far-view pictures and video (#786). Throwaway.
#
# What it does: builds the client once, then draws one place at one LOD setting per run, until the
# session's time is used. Run it again to go on: full runs are not repeated.
#
# Settings: 0.8 (today's bias on the 4090), 1, 2, 3, and two-2 / two-3 (0.8 up to 100 m, then 2 or 3).
# Places: forest, grove, mountains, coast, high (stills: noon.png and low-sun.png), flight (frames).
#
# A folder whose name ends in -NOT-FULL holds pictures of a half-loaded view. Do not show them as full.
#
# Usage (cmd.exe, from our own work tree of proto/far-view-session):
#   powershell -ExecutionPolicy Bypass -File scripts\far-view-4090.ps1
#   powershell -ExecutionPolicy Bypass -File scripts\far-view-4090.ps1 -Settings 0.8 -Places forest -SessionMinutes 58
param(
    [string]$Out = '',
    [string]$AgentDir = (Join-Path $env:USERPROFILE 'bvx-agent'),
    [double]$SessionMinutes = 55,
    [string[]]$Settings = @(),
    [string[]]$Places = @(),
    [switch]$SkipBuild
)
$ErrorActionPreference = 'Stop'
$clock = [System.Diagnostics.Stopwatch]::StartNew()
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
if (-not $Out) { $Out = Join-Path $root 'far-view-out' }
# -File passes "a,b" as one string.
$Settings = @($Settings | ForEach-Object { $_ -split ',' } | Where-Object { $_ })
$Places = @($Places | ForEach-Object { $_ -split ',' } | Where-Object { $_ })

# name = BIAS, FAR_BIAS, and the least minutes that are worth starting the run with (guesses).
$known = @{
    'two-2' = @{ Bias = '0.8'; Far = '2'; Least = 8 }
    'two-3' = @{ Bias = '0.8'; Far = '3'; Least = 5 }
    '2'     = @{ Bias = '2'; Far = ''; Least = 7 }
    '3'     = @{ Bias = '3'; Far = ''; Least = 4 }
    '0.8'   = @{ Bias = '0.8'; Far = ''; Least = 40 }
    '1'     = @{ Bias = '1'; Far = ''; Least = 30 }
}

# Most telling first. Cheap settings come before the slow baselines.
$cheap = 'two-2', '2', 'two-3', '3'
$queue = @()
foreach ($p in 'forest', 'grove') { foreach ($s in $cheap) { $queue += , @($p, $s) } }
foreach ($s in 'two-2', 'two-3') { $queue += , @('flight', $s) }
foreach ($p in 'mountains', 'coast', 'high') { foreach ($s in $cheap) { $queue += , @($p, $s) } }
foreach ($s in '2', '3') { $queue += , @('flight', $s) }
foreach ($s in '0.8', '1') {
    foreach ($p in 'forest', 'grove', 'flight', 'mountains', 'coast', 'high') { $queue += , @($p, $s) }
}
if ($Settings) { $queue = @($queue | Where-Object { $Settings -contains $_[1] }) }
if ($Places) { $queue = @($queue | Where-Object { $Places -contains $_[0] }) }
if (-not $queue) { throw 'no runs match -Settings and -Places' }

# Why the machine is not ours, or '' if it is.
function Get-Busy {
    if (Test-Path (Join-Path $AgentDir 'QUIET')) { return 'bvx-agent\QUIET exists' }
    $app = (Get-ItemProperty 'HKCU:\Software\Valve\Steam' -ErrorAction SilentlyContinue).RunningAppID
    # 431960 is Wallpaper Engine: the live wallpaper, not a game.
    if ($app -and $app -ne 431960) { return "a Steam game is running (app $app)" }
    $game = Get-Process -ErrorAction SilentlyContinue |
        Where-Object { $_.ProcessName -eq 'client' -or $_.Path -match '\\(steamapps\\common|Epic Games|XboxGames|Riot Games)\\' } |
        Where-Object { $_.Path -notmatch 'wallpaper' } |
        Select-Object -First 1
    if ($game) { return "a game or client is open ($($game.ProcessName))" }
    if (Get-Command nvidia-smi -ErrorAction SilentlyContinue) {
        $use = [int](@(nvidia-smi --query-gpu=utilization.gpu --format=csv,noheader,nounits)[0])
        if ($use -gt 50) { return "the GPU is $use% busy (a game?)" }
    }
    return ''
}

if (-not (Test-Path $AgentDir)) { throw "no $AgentDir: give -AgentDir" }
$timing = Join-Path $AgentDir 'TIMING'
if (Test-Path $timing) { throw 'bvx-agent\TIMING exists: another measurement is running. Nothing started.' }
$busy = Get-Busy
if ($busy) { throw "$busy. Nothing started." }

$mine = "far-view-786 pid $PID $(Get-Date -Format o)"
# No -Force: this fails if another session made the file since the check above.
New-Item -ItemType File -Path $timing -Value $mine | Out-Null
$process = $null
try {
    New-Item -ItemType Directory -Force $Out | Out-Null
    $env:CARGO_TARGET_DIR = Join-Path $root 'target'
    $client = Join-Path $env:CARGO_TARGET_DIR 'release\client.exe'
    if (-not $SkipBuild) {
        # Cargo writes progress to standard error: judge it by its exit code only.
        $ErrorActionPreference = 'Continue'
        cargo build --release -p client -j 8
        $code = $LASTEXITCODE
        $ErrorActionPreference = 'Stop'
        if ($code -ne 0) { throw "the build failed with exit code $code" }
    }
    $head = git log -1 --format='%h %s'
    $ran = 0

    foreach ($entry in $queue) {
        $place = $entry[0]
        $setting = $entry[1]
        $s = $known[$setting]
        $full = Join-Path $Out "$place\$setting"
        $partial = "$full-NOT-FULL"
        if (Test-Path (Join-Path $full 'result.txt')) { continue }

        # Two minutes are kept back to start the client, draw and write.
        $leftS = $SessionMinutes * 60 - $clock.Elapsed.TotalSeconds
        $waitS = [int]($leftS - 120)
        # A run that was not full is tried again only with more waiting time than it had.
        $before = Join-Path $partial 'result.txt'
        if (Test-Path $before) {
            $had = [int]((Get-Content $before | Where-Object { $_ -like 'wait_budget_s=*' }) -replace '.*=', '')
            if ($waitS -le $had * 1.2) { continue }
        }
        if ($waitS -lt 60) { break }
        # The first run of a session always starts, so that every session makes progress.
        if ($ran -gt 0 -and $waitS -lt $s.Least * 60) { continue }
        $busy = Get-Busy
        if ($busy) { Write-Host "$busy. Stopping."; break }

        $dir = $partial
        if (Test-Path $dir) { Rename-Item $dir "$(Split-Path -Leaf $dir).old-$(Get-Date -Format yyyyMMdd-HHmmss)" }
        New-Item -ItemType Directory -Force $dir | Out-Null
        $env:BHAYANAK_LOD_BIAS = $s.Bias
        if ($s.Far) { $env:BHAYANAK_LOD_FAR_BIAS = $s.Far }
        else { Remove-Item Env:\BHAYANAK_LOD_FAR_BIAS -ErrorAction SilentlyContinue }

        Write-Host "== $place, $setting, up to $waitS s of loading ($([int]($leftS / 60)) min left)"
        $arguments = @(
            'flythrough', "`"$(Join-Path $root "far-view\$place.toml")`"",
            '--offline', '--out', "`"$dir`"",
            '--view-only', '--wait-budget', "$waitS", '--stall-cap', "$waitS",
            '--max-unsettled', '100000', '--hole-every', '1000'
        )
        $began = $clock.Elapsed.TotalSeconds
        $process = Start-Process -FilePath $client -ArgumentList $arguments -WorkingDirectory $root `
            -NoNewWindow -PassThru -RedirectStandardError (Join-Path $dir 'log.txt') `
            -RedirectStandardOutput (Join-Path $dir 'out.txt')
        $null = $process.Handle  # or ExitCode is empty later
        $killed = -not $process.WaitForExit([int](($leftS + 60) * 1000))
        if ($killed) { $process.Kill(); $process.WaitForExit() }
        $code = $process.ExitCode
        $process = $null
        $tookS = [int]($clock.Elapsed.TotalSeconds - $began)
        $ran++

        $stats = Join-Path $dir 'stats.csv'
        $rows = @()
        if (Test-Path $stats) { $rows = @(Import-Csv $stats) }
        $frames = @($rows | Where-Object { $_.frame -ne 'start' })
        # Status 2 is a frame not full, a hole or a camera under ground; 1 is an error.
        $finished = -not $killed -and ($code -eq 0 -or $code -eq 2) -and $frames.Count -gt 0
        $isFull = $finished -and -not @($frames | Where-Object { $_.view_full -ne '1' -or $_.cap_steps -ne '0' })
        $start = $rows | Where-Object { $_.frame -eq 'start' } | Select-Object -First 1
        $last = $frames | Select-Object -Last 1

        if ($place -ne 'flight') {
            foreach ($pair in @(@('frame_000000.png', 'noon.png'), @('frame_000001.png', 'low-sun.png'))) {
                $from = Join-Path $dir $pair[0]
                if (Test-Path $from) { Rename-Item $from $pair[1] }
            }
        }
        $result = [ordered]@{
            time = (Get-Date -Format s); commit = $head; place = $place; setting = $setting
            view_full = [int][bool]$isFull; finished = [int]$finished; exit = $code
            wait_budget_s = $waitS; fill_s = $start.wait_s; run_s = $tookS
            frames = $frames.Count; bricks = $last.bricks; scene_mib = $last.scene_mib
            cap_steps = $last.cap_steps; view_coarse = $last.view_coarse
            view_tree_passes = $last.view_tree_passes; ram_peak_mib = $last.ram_peak_mib
        }
        $result.GetEnumerator() | ForEach-Object { "$($_.Key)=$($_.Value)" } |
            Set-Content (Join-Path $dir 'result.txt')
        [pscustomobject]$result | Export-Csv (Join-Path $Out 'summary.csv') -Append -NoTypeInformation
        if ($isFull) {
            if (Test-Path $full) { Rename-Item $full "$setting.old-$(Get-Date -Format yyyyMMdd-HHmmss)" }
            Rename-Item $dir $setting
        }
        Write-Host "   full view: $([bool]$isFull), first fill $($start.wait_s) s, run $tookS s, exit $code"
        # An error that is not about time would repeat on every run.
        if (-not $killed -and $code -ne 0 -and $code -ne 2) {
            throw "the client failed with exit code $code (see $dir\log.txt)"
        }
    }
    Write-Host "$ran runs in $([int]($clock.Elapsed.TotalMinutes)) minutes; output in $Out"
}
finally {
    if ($process -and -not $process.HasExited) { $process.Kill() }
    Remove-Item Env:\BHAYANAK_LOD_BIAS, Env:\BHAYANAK_LOD_FAR_BIAS -ErrorAction SilentlyContinue
    if ((Test-Path $timing) -and ((Get-Content $timing -Raw).Trim() -eq $mine)) { Remove-Item $timing }
}
