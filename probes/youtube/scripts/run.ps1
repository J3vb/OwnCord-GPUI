# Runs the probe and samples private memory of its whole process tree.
$out = "dist"; New-Item -ItemType Directory -Force $out | Out-Null
$exe = "target/release/owncord-youtube-probe.exe"
$p = Start-Process $exe -PassThru -RedirectStandardOutput "$out/probe.log" -RedirectStandardError "$out/probe.err"
$clock = [Diagnostics.Stopwatch]::StartNew()
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$shot = $false
while (-not $p.HasExited) {
  $all = Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId
  $ids = [Collections.Generic.HashSet[uint32]]::new(); [void]$ids.Add($p.Id)
  do { $n = $ids.Count; foreach ($x in $all) { if ($ids.Contains($x.ParentProcessId)) { [void]$ids.Add($x.ProcessId) } } } while ($ids.Count -gt $n)
  $perf = Get-CimInstance Win32_PerfFormattedData_PerfProc_Process | Where-Object { $ids.Contains([uint32]$_.IDProcess) }
  $mb = ($perf | Measure-Object WorkingSetPrivate -Sum).Sum / 1MB
  $cpu = ($perf | Measure-Object PercentProcessorTime -Sum).Sum
  $line = "{0,5:N0}s processes={1} private_ws={2:N0}MB cpu={3}%" -f $clock.Elapsed.TotalSeconds, $ids.Count, $mb, $cpu
  Write-Host $line; Add-Content "$out/memory.txt" $line
  if (-not $shot -and $clock.Elapsed.TotalSeconds -gt 35) {
    $b = [Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bmp = [Drawing.Bitmap]::new($b.Width, $b.Height)
    [Drawing.Graphics]::FromImage($bmp).CopyFromScreen(0, 0, 0, 0, $bmp.Size)
    $bmp.Save((Join-Path (Resolve-Path $out) "screen.png")); $shot = $true
  }
  Start-Sleep 4
}
Get-Content "$out/probe.log", "$out/probe.err"
