# Far-view pictures, clips and GPU times (#785; #786, #790 to #793). Throwaway.
#
# One session: one client process per run loads the world once and goes through its settings.
# The plan (runs, settings, guessed times) is in the client: `far-view plan`. Without -Runs only the
# step-1 runs are drawn (#790): <view>-today and <view>-step1 for forest, mountains and high, at
# 2560 x 1440. Guess: 2 hours. Each run may take 3 times its guess, so it is planned for 360 minutes
# and stops by itself at 390. Run it again to go on: a setting that was drawn in full is not
# repeated.
#
# Usage (cmd.exe, from our own work tree of proto/far-view-shots):
#   powershell -ExecutionPolicy Bypass -File scripts\far-view-4090.ps1 -BuildOnly    (before the session)
#   powershell -ExecutionPolicy Bypass -File scripts\far-view-4090.ps1 -DryRun       (print the plan)
#   powershell -ExecutionPolicy Bypass -File scripts\far-view-4090.ps1               (the session)
#
# -Runs forest,grove   only these runs       -Settings two-2,today   only these settings
# -Width 960           columns of the picture, of 2560 (0 is each run's own width)
param(
    [string]$Out = '',
    [string]$AgentDir = (Join-Path $env:USERPROFILE 'bvx-agent'),
    [double]$SessionMinutes = 570,
    [double]$HardMinutes = 600,
    [string[]]$Runs = @(),
    [string[]]$Settings = @(),
    [int]$Width = 0,
    # Who holds bvx-agent\TIMING, and for how long (minutes, a guess).
    [string]$Name = 'far-view-790',
    [int]$Minutes = 30,
    [switch]$Quick,
    [switch]$NoClips,
    [switch]$ClipsOnly,
    [switch]$AtHill,
    [int]$FillCap = 0,
    [int]$LimitKm = 0,
    [switch]$BuildOnly,
    [switch]$SkipBuild,
    [switch]$DryRun
)
$ErrorActionPreference = 'Stop'
# Both ends count from here, so a build made in the session is part of it.
$startS = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
$softEnd = $startS + [long]($SessionMinutes * 60)
$hardEnd = $startS + [long]($HardMinutes * 60)
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
if (-not $Out) { $Out = Join-Path $root 'far-view-out' }
$Out = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out)
# -File passes "a,b" as one string.
$Runs = @($Runs | ForEach-Object { $_ -split ',' } | Where-Object { $_ })
$Settings = @($Settings | ForEach-Object { $_ -split ',' } | Where-Object { $_ })
$env:CARGO_TARGET_DIR = Join-Path $root 'target'
$client = Join-Path $env:CARGO_TARGET_DIR 'release\client.exe'

# The brick variants ("mix", "canopy") come from proto/far-view-materials. Without that code the
# client would draw today's bricks under a variant's name, so those runs are left out.
function Test-BrickVariants {
    $sources = Get-ChildItem (Join-Path $root 'bins'), (Join-Path $root 'crates') -Recurse -Filter *.rs |
        Where-Object { $_.Name -ne 'farview.rs' }
    return [bool]($sources | Select-String -SimpleMatch 'BHAYANAK_FAR_BRICKS' -List | Select-Object -First 1)
}

# The runs of the client's plan, in order: id and brick variant.
function Get-Plan {
    $lines = & $client far-view plan
    if ($LASTEXITCODE -ne 0) { throw 'the client could not print the plan' }
    foreach ($line in $lines) {
        $cells = $line -split '\s+'
        if ($cells.Count -gt 2 -and ('today', 'mix', 'canopy', 'cover', 'cover,trunk-dark', 'cover,trunk-leaf') -contains $cells[1]) {
            $bricks = if ($cells[1] -eq 'today') { '' } else { $cells[1] }
            [pscustomobject]@{ Id = $cells[0]; Bricks = $bricks; Old = $line.EndsWith('[old]') }
        }
    }
}

if ($DryRun) {
    if (-not (Test-Path $client)) { throw 'no client built yet: run with -BuildOnly first' }
    & $client far-view plan
    if (-not (Test-BrickVariants)) { Write-Host 'The mix and canopy runs are LEFT OUT: this tree has no brick variants.' }
    Write-Host "Session: $SessionMinutes min planned, stops at $HardMinutes min. Output: $Out"
    if ($Runs) { Write-Host "Only the runs: $($Runs -join ', ')" }
    if ($Settings) { Write-Host "Only the settings: $($Settings -join ', ')" }
    return
}

# Why the machine is not ours, or '' if it is. $ours is the client that this script started.
function Get-Busy($ours = 0, [switch]$Gpu) {
    if (Test-Path (Join-Path $AgentDir 'QUIET')) { return 'bvx-agent\QUIET exists' }
    $app = (Get-ItemProperty 'HKCU:\Software\Valve\Steam' -ErrorAction SilentlyContinue).RunningAppID
    # 431960 is Wallpaper Engine: the live wallpaper, not a game.
    if ($app -and $app -ne 431960) { return "a Steam game is running (app $app)" }
    $game = Get-Process -ErrorAction SilentlyContinue |
        Where-Object { $_.Id -ne $ours } |
        Where-Object { $_.ProcessName -eq 'client' -or $_.Path -match '\\(steamapps\\common|Epic Games|XboxGames|Riot Games)\\' } |
        # The Riot launcher stays open in the tray: not a game (the games have their own folders).
        Where-Object { $_.Path -notmatch 'wallpaper|\\Riot Games\\Riot Client\\' } |
        Select-Object -First 1
    if ($game) { return "a game or client is open ($($game.ProcessName))" }
    # Only asked while our own client is not drawing.
    if ($Gpu -and (Get-Command nvidia-smi -ErrorAction SilentlyContinue)) {
        $use = [int](@(nvidia-smi --query-gpu=utilization.gpu --format=csv,noheader,nounits)[0])
        if ($use -gt 50) { return "the GPU is $use% busy (a game?)" }
    }
    return ''
}

if (-not (Test-Path $AgentDir)) { throw "no ${AgentDir}: give -AgentDir" }
$timing = Join-Path $AgentDir 'TIMING'
if (Test-Path $timing) { throw 'bvx-agent\TIMING exists: another measurement is running. Nothing started.' }
$busy = Get-Busy -Gpu
if ($busy) { throw "$busy. Nothing started." }

$mine = "$Name, expected $Minutes min, pid $PID, from $(Get-Date -Format o)"
# No -Force: this fails if another session made the file since the check above.
New-Item -ItemType File -Path $timing -Value $mine | Out-Null
$process = $null
try {
    if (-not $SkipBuild) {
        # Cargo writes progress to standard error: judge it by its exit code only.
        $ErrorActionPreference = 'Continue'
        cargo build --release -p client -j 6
        $code = $LASTEXITCODE
        $ErrorActionPreference = 'Stop'
        if ($code -ne 0) { throw "the build failed with exit code $code" }
    }
    if ($BuildOnly) {
        Write-Host "Built $client"
        return
    }
    New-Item -ItemType Directory -Force $Out | Out-Null
    git log -1 --format='%h %s' | Set-Content (Join-Path $Out 'commit.txt')

    $queue = @(Get-Plan)
    if ($Runs) { $queue = @($queue | Where-Object { $Runs -contains $_.Id }) }
    else { $queue = @($queue | Where-Object { -not $_.Old }) }
    if (-not (Test-BrickVariants)) {
        Write-Host 'Leaving out the mix and canopy runs: this tree has no brick variants.'
        $queue = @($queue | Where-Object { -not $_.Bricks })
    }
    if (-not $queue) { throw 'no runs match -Runs' }

    $env:BHAYANAK_LOD_BIAS = '0.8'
    Remove-Item Env:\BHAYANAK_LOD_FAR_BIAS -ErrorAction SilentlyContinue
    $failures = 0

    foreach ($run in $queue) {
        if ([DateTimeOffset]::UtcNow.ToUnixTimeSeconds() -ge $softEnd) { break }
        $busy = Get-Busy -Gpu
        if ($busy) { Write-Host "$busy. Stopping."; break }

        if ($run.Bricks) { $env:BHAYANAK_FAR_BRICKS = $run.Bricks }
        else { Remove-Item Env:\BHAYANAK_FAR_BRICKS -ErrorAction SilentlyContinue }
        $dir = Join-Path $Out $run.Id
        New-Item -ItemType Directory -Force $dir | Out-Null
        $stamp = Get-Date -Format yyyyMMdd-HHmmss
        $log = Join-Path $dir "log-$stamp.txt"

        $arguments = @(
            '--gpu-regions', 'off',
            'far-view', 'run', '--run', $run.Id,
            '--shots', "`"$(Join-Path $root 'far-view')`"", '--out', "`"$Out`"",
            '--soft-end', "$softEnd", '--hard-end', "$hardEnd"
        )
        if ($Width -gt 0) { $arguments += '--width', "$Width" }
        if ($Settings) { $arguments += '--settings', ($Settings -join ',') }
        if ($Quick) { $arguments += '--quick' }
        if ($NoClips) { $arguments += '--no-clips' }
        if ($ClipsOnly) { $arguments += '--clips-only' }
        if ($AtHill) { $arguments += '--at-hill' }
        if ($FillCap -gt 0) { $arguments += '--fill-cap', "$FillCap" }
        if ($LimitKm -gt 0) { $arguments += '--limit-km', "$LimitKm" }

        Write-Host "== $($run.Id) at $([int](([DateTimeOffset]::UtcNow.ToUnixTimeSeconds() - $startS) / 60)) min (log: $log)"
        $process = Start-Process -FilePath $client -ArgumentList $arguments -WorkingDirectory $root `
            -NoNewWindow -PassThru -RedirectStandardError $log `
            -RedirectStandardOutput (Join-Path $dir "out-$stamp.txt")
        $null = $process.Handle  # or ExitCode is empty later
        $stopped = ''
        while (-not $process.WaitForExit(15000)) {
            if ([DateTimeOffset]::UtcNow.ToUnixTimeSeconds() -ge $hardEnd) { $stopped = 'the hard end of the session' }
            else { $stopped = Get-Busy $process.Id }
            if ($stopped) { $process.Kill(); $process.WaitForExit(); break }
        }
        $code = $process.ExitCode
        $process = $null
        Get-Content $log | Where-Object { $_ -match 'view (full|NOT FULL)|clip |world made|no time|not started|every setting|far-view:' } |
            ForEach-Object { Write-Host "   $_" }
        if ($stopped) { Write-Host "Stopped: $stopped."; break }
        # Exit code 2 is a view that did not fill in time; anything else but 0 is an error.
        if ($code -ne 0 -and $code -ne 2) {
            $failures++
            Write-Host "   the client failed with exit code $code (see $log)"
            # An error that repeats would use the session up on loading.
            if ($failures -ge 2) { throw 'two runs in a row failed: stopping' }
        }
        else { $failures = 0 }
    }
    & $client far-view index --out $Out
    Write-Host "Done after $([int](([DateTimeOffset]::UtcNow.ToUnixTimeSeconds() - $startS) / 60)) minutes. Open $(Join-Path $Out 'index.html')"
}
finally {
    if ($process -and -not $process.HasExited) { $process.Kill() }
    Remove-Item Env:\BHAYANAK_LOD_BIAS, Env:\BHAYANAK_FAR_BRICKS -ErrorAction SilentlyContinue
    if ((Test-Path $timing) -and ((Get-Content $timing -Raw).Trim() -eq $mine)) { Remove-Item $timing }
}
