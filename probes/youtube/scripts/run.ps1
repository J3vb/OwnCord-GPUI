# Runs the probe, photographs its window in each stage, points and clicks at
# the player, and samples the private memory of its process tree.
$out = "dist"; New-Item -ItemType Directory -Force $out | Out-Null
$exe = "target/debug/owncord-youtube-probe.exe"
$log = "$out/probe.log"
$env:RUST_BACKTRACE = "1"
$p = Start-Process $exe -PassThru -RedirectStandardOutput $log -RedirectStandardError "$out/probe.err"
$clock = [Diagnostics.Stopwatch]::StartNew()
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type @"
using System; using System.Runtime.InteropServices;
public struct POINT { public int X, Y; }
public static class Win {
  [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref POINT p);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, int d, IntPtr e);
}
"@
function Point-At($x, $y) {
  $q = [POINT]::new(); $q.X = $x; $q.Y = $y
  [void][Win]::ClientToScreen($p.MainWindowHandle, [ref]$q)
  [void][Win]::SetCursorPos($q.X - 6, $q.Y - 6); Start-Sleep -Milliseconds 150
  [void][Win]::SetCursorPos($q.X, $q.Y); Start-Sleep -Milliseconds 150
}
function Click { [Win]::mouse_event(2, 0, 0, 0, 0); Start-Sleep -Milliseconds 80; [Win]::mouse_event(4, 0, 0, 0, 0) }
function Shot($name) {
  $q = [POINT]::new(); [void][Win]::ClientToScreen($p.MainWindowHandle, [ref]$q)
  $bmp = [Drawing.Bitmap]::new(700, 500)
  [Drawing.Graphics]::FromImage($bmp).CopyFromScreen($q.X, $q.Y, 0, 0, $bmp.Size)
  $bmp.Save((Join-Path (Resolve-Path $out) "$name.jpg"), [Drawing.Imaging.ImageFormat]::Jpeg)
}
function Memory($name) {
  $all = Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId
  $ids = [Collections.Generic.HashSet[uint32]]::new(); [void]$ids.Add($p.Id)
  do { $n = $ids.Count; foreach ($x in $all) { if ($ids.Contains($x.ParentProcessId)) { [void]$ids.Add($x.ProcessId) } } } while ($ids.Count -gt $n)
  $perf = Get-CimInstance Win32_PerfFormattedData_PerfProc_Process | Where-Object { $ids.Contains([uint32]$_.IDProcess) }
  Write-Host ("{0,5:N0}s {1}: processes={2} private_ws={3:N0}MB" -f $clock.Elapsed.TotalSeconds, $name, $ids.Count, (($perf | Measure-Object WorkingSetPrivate -Sum).Sum / 1MB))
}
function Wait-For($text) {
  while (-not $p.HasExited -and $clock.Elapsed.TotalSeconds -lt 120 -and -not (Select-String -Quiet -SimpleMatch $text $log)) { Start-Sleep -Milliseconds 200 }
  Start-Sleep 1
}
Wait-For "open window"; $p.Refresh(); [void][Win]::SetForegroundWindow($p.MainWindowHandle); Memory "before"
Wait-For "stage rest"; Start-Sleep 8; Shot "1-rest"; Memory "rest"
# "Learn more", a link on the page YouTube shows build machines.
Point-At 310 297; [Win]::mouse_event(0x800, 0, 0, -120, 0); Start-Sleep 1; Shot "2-hover"; Write-Host "cursor over the link: $([Windows.Forms.Cursor]::Current)"
Click
Wait-For "stage menu"; Point-At 400 200; Click; Start-Sleep 1; Shot "3-menu"
Wait-For "stage clipped"; Start-Sleep 1; Shot "4-clipped"
Wait-For "stage out"; Shot "5-out"
Wait-For "stage back"; Shot "6-back"
Wait-For "stage restored"; Start-Sleep 2; Shot "6b-restored"
Wait-For "stage closed"; Start-Sleep 3; Shot "7-closed"; Memory "closed"
Wait-For "stage end"; Start-Sleep 2
if (-not $p.HasExited) { $p.Kill($true) }
Write-Host "exit code $($p.ExitCode)"
Get-Content $log, "$out/probe.err"
Get-ChildItem "$out/*.jpg" | ForEach-Object { Write-Host "SCREEN $($_.BaseName) $([Convert]::ToBase64String([IO.File]::ReadAllBytes($_.FullName)))" }
