param([string]$Exe, [string]$Out)
$ErrorActionPreference = 'Continue'
New-Item -ItemType Directory -Force $Out | Out-Null
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Windows.Forms, System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class W {
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int c);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
}
'@
$A = [System.Windows.Automation.AutomationElement]
$walker = [System.Windows.Automation.TreeWalker]::ControlViewWalker
function Shot($name) {
  $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
  $i = New-Object System.Drawing.Bitmap $b.Width, $b.Height
  $g = [System.Drawing.Graphics]::FromImage($i); $g.CopyFromScreen(0, 0, 0, 0, $i.Size)
  $i.Save("$Out/$name.png"); $g.Dispose(); $i.Dispose()
}
function Dump($e, $depth, $lines, [switch]$expand) {
  if ($depth -gt 14) { return }
  $c = $walker.GetFirstChild($e)
  while ($c) {
    $n = $c.Current.Name; $t = $c.Current.ControlType.ProgrammaticName -replace 'ControlType.', ''
    if ($expand) {
      $p = $null
      if ($c.TryGetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern, [ref]$p) -and $n -match 'Probe|WebView2') {
        try { $p.Expand(); Start-Sleep -Milliseconds 300 } catch {}
      }
    }
    if ($t -notin 'Text', 'Image') { $r = $c.Current.BoundingRectangle; $lines.Add(('  ' * $depth) + "$t [$n] x=$($r.X) y=$($r.Y)") }
    Dump $c ($depth + 1) $lines -expand:$expand
    $c = $walker.GetNextSibling($c)
  }
}
function Variant($name, [string[]]$flags) {
  Write-Host "=== $name ($flags)"
  $data = Join-Path $env:RUNNER_TEMP "wv-$name"
  $h = Start-Process $Exe -ArgumentList (@($data) + $flags) -PassThru
  for ($i = 0; $i -lt 60 -and -not (Test-Path "$data/ready.txt"); $i++) { Start-Sleep 1 }
  Write-Host (Get-Content "$data/ready.txt" -Raw)
  Start-Sleep 4
  Get-CimInstance Win32_Process | Where-Object { $_.Name -match 'msedgewebview2|probehost' } |
    ForEach-Object { "{0} parent={1} {2} {3}" -f $_.ProcessId, $_.ParentProcessId, $_.Name, $_.CommandLine } | Tee-Object "$Out/$name-procs.txt" | ForEach-Object { Write-Host $_.Substring(0, [Math]::Min(220, $_.Length)) }
  Start-Process taskmgr
  Start-Sleep 8
  $tm = Get-Process Taskmgr | Select-Object -First 1
  [W]::ShowWindow($tm.MainWindowHandle, 3) | Out-Null
  [W]::SetForegroundWindow($tm.MainWindowHandle) | Out-Null
  Start-Sleep 3
  Shot "$name-1"
  $root = $A::FromHandle($tm.MainWindowHandle)
  $l = New-Object System.Collections.Generic.List[string]
  Dump $root 0 $l -expand
  Start-Sleep 2
  $l = New-Object System.Collections.Generic.List[string]
  Dump $root 0 $l
  $l | Set-Content "$Out/$name-tree.txt"
  $l | Where-Object { $_ -match 'Probe|WebView2|Apps|Background' } | ForEach-Object { Write-Host $_ }
  Shot "$name-2"
  Stop-Process -Id $tm.Id -Force
  Stop-Process -Id $h.Id -Force
  Start-Sleep 5
}
Write-Host ([Environment]::OSVersion.VersionString)
Variant 'plain' @()
Variant 'aumid' @('aumid')
Variant 'aumid-late' @('aumid-late')
Variant 'composition' @('composition')
Variant 'composition-aumid' @('composition', 'aumid')
