# B1, B1c, B2 and B7 (docs/history/spike-plan.md, docs/measurements.md) from one run
# of the `measure` example of owncord-app, on Windows.
#
#   pwsh scripts/measure.ps1 -Binary <measure.exe> -Out <dir> [-Secs 600]
#
# Starts the binary against its in-process fake server and reads, at 30 s and
# at the end of the run, its private bytes (committed private memory), private
# working set (Task Manager's Memory column) and working set, plus the peak
# working set. Writes result.json, summary.md and the binary's own output to
# -Out. Windows trims both working sets of an idle process, so B2 is private
# bytes, which trimming does not change (G-322). With MEASURE_SERVERS set, the
# binary signs in on that many populated servers (B3; scripts/measure-b3.sh
# compares the runs).
param(
  [Parameter(Mandatory)] [string] $Binary,
  [Parameter(Mandatory)] [string] $Out,
  [ValidateRange(60, 86400)] [int] $Secs = 600
)
$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

New-Item -ItemType Directory -Force -Path $Out | Out-Null
$log = Join-Path $Out "measure.log"
$err = Join-Path $Out "measure.err.log"

function Get-PrivateWorkingSet([int] $id) {
  $row = Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Filter "IDProcess = $id"
  if ($null -eq $row) { return $null }
  return [int64]$row.WorkingSetPrivate
}

function MB($bytes) {
  if ($null -eq $bytes) { return $null }
  return [math]::Round($bytes / 1MB)
}

$gpu = (Get-CimInstance Win32_VideoController | Select-Object -ExpandProperty Name) -join ", "

# The app quits by itself once the hold ends (MEASURE_HOLD_SECS counts from
# READY, about 45 s after start), so it outlives the last sample.
$env:MEASURE_HOLD_SECS = "$Secs"
$proc = Start-Process -FilePath $Binary -PassThru -NoNewWindow `
  -RedirectStandardOutput $log -RedirectStandardError $err
$start = Get-Date

function Wait-Until([int] $at) {
  while (((Get-Date) - $start).TotalSeconds -lt $at) {
    if ($proc.HasExited) {
      Get-Content $log, $err -ErrorAction SilentlyContinue | Write-Host
      throw "measure: the app exited before $at s (code $($proc.ExitCode))"
    }
    Start-Sleep -Seconds 1
  }
  $proc.Refresh()
}

Wait-Until 30
$ws30 = $proc.WorkingSet64
$pb30 = $proc.PrivateMemorySize64
$pws30 = Get-PrivateWorkingSet $proc.Id
Wait-Until $Secs
$wsEnd = $proc.WorkingSet64
$pbEnd = $proc.PrivateMemorySize64
$pwsEnd = Get-PrivateWorkingSet $proc.Id
$peak = $proc.PeakWorkingSet64
if (-not $proc.HasExited) { Stop-Process -Id $proc.Id -Force }

$text = Get-Content $log -Raw -ErrorAction SilentlyContinue
if ($null -eq $text) { $text = "" }
if ($text -match "(?m)^ERROR") {
  Write-Host $text
  throw "measure: the app reported an error"
}
function Field([string] $pattern) {
  $m = [regex]::Match($text, $pattern)
  if ($m.Success) { return [int]$m.Groups[1].Value }
  return $null
}
$live = Field "(?m)^SERVERS live=(\d+)"
if ($env:MEASURE_SERVERS -and "$live" -ne $env:MEASURE_SERVERS) {
  Write-Host $text
  throw "measure: $live of $($env:MEASURE_SERVERS) servers were connected"
}
$result = [ordered]@{
  os               = "windows"
  renderer         = $gpu
  secs             = $Secs
  servers          = $live
  b1_ms            = Field "(?m)^B1 ms=(\d+)"
  b1c_ms           = Field "(?m)^B1c ms=(\d+)"
  b7_frames        = Field "(?m)^B7 frames=(\d+)"
  b2_rss_30s_mb    = MB $pb30
  b2_rss_end_mb    = MB $pbEnd
  b2_peak_mb       = MB $peak
  private_ws_30s_mb = MB $pws30
  private_ws_end_mb = MB $pwsEnd
  ws_30s_mb        = MB $ws30
  ws_end_mb        = MB $wsEnd
}
$result | ConvertTo-Json | Set-Content -Path (Join-Path $Out "result.json") -Encoding utf8

$summary = @"
### Windows: $gpu

| Budget | Target / fail | Result |
| --- | --- | --- |
| B1 | <= 500 ms / > 800 ms | $($result.b1_ms) ms |
| B1c | <= 150 ms / > 300 ms | $($result.b1c_ms) ms |
| B2 | <= 150 MB / > 220 MB | $(MB $pb30) MB private bytes at 30 s, $(MB $pbEnd) MB at $Secs s (private working set $(MB $pws30) / $(MB $pwsEnd) MB, working set $(MB $ws30) / $(MB $wsEnd) MB, peak working set $(MB $peak) MB) |
| B7 | 0 frames | $($result.b7_frames) frames while idle |
"@
Set-Content -Path (Join-Path $Out "summary.md") -Value $summary -Encoding utf8
Write-Host $summary
