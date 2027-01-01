param([string]$Exe, [string]$Out)
$ErrorActionPreference = 'Continue'
New-Item -ItemType Directory -Force $Out | Out-Null
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Windows.Forms, System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class W {
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int c);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("kernel32.dll")] static extern IntPtr OpenProcess(uint a, bool i, int p);
  [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
  [DllImport("kernel32.dll")] static extern bool IsProcessInJob(IntPtr p, IntPtr j, out bool r);
  [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern int GetPackageFullName(IntPtr p, ref uint n, System.Text.StringBuilder s);
  [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern int GetApplicationUserModelId(IntPtr p, ref uint n, System.Text.StringBuilder s);
  [DllImport("advapi32.dll")] static extern bool OpenProcessToken(IntPtr p, uint a, out IntPtr t);
  [DllImport("advapi32.dll")] static extern bool GetTokenInformation(IntPtr t, int c, IntPtr b, int n, out int r);
  public static string Info(int pid) {
    IntPtr h = OpenProcess(0x1000, false, pid); if (h == IntPtr.Zero) return "no access";
    bool job; IsProcessInJob(h, IntPtr.Zero, out job);
    uint n = 512; var a = new System.Text.StringBuilder(512); int ra = GetPackageFullName(h, ref n, a);
    n = 512; var b = new System.Text.StringBuilder(512); int rb = GetApplicationUserModelId(h, ref n, b);
    string il = "?"; IntPtr t;
    if (OpenProcessToken(h, 8, out t)) {
      IntPtr m = Marshal.AllocHGlobal(256); int r;
      if (GetTokenInformation(t, 25, m, 256, out r)) { IntPtr sid = Marshal.ReadIntPtr(m); il = Marshal.ReadInt32(sid, 8).ToString("x"); }
      Marshal.FreeHGlobal(m); CloseHandle(t);
    }
    CloseHandle(h);
    return "job=" + job + " package=" + (ra == 0 ? a.ToString() : "-") + " aumid=" + (rb == 0 ? b.ToString() : "-") + " level=" + il;
  }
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
function Variant($name, [string[]]$flags, [scriptblock]$launch) {
  Write-Host "=== $name ($flags)"
  $data = Join-Path $env:RUNNER_TEMP "wv-$name"
  Set-Content (Join-Path (Split-Path $Exe) 'args.txt') (@($data) + $flags)
  & $launch
  for ($i = 0; $i -lt 60 -and -not (Test-Path "$data/ready.txt"); $i++) { Start-Sleep 1 }
  Write-Host (Get-Content "$data/ready.txt" -Raw)
  Start-Sleep 4
  $h = Get-Process probehost | Select-Object -First 1
  Get-CimInstance Win32_Process -Filter "Name='explorer.exe'" | ForEach-Object { Write-Host "explorer $($_.ProcessId)" }
  Get-CimInstance Win32_Process | Where-Object { $_.Name -match 'msedgewebview2|probehost|SearchHost' } | ForEach-Object {
    $k = if ($_.CommandLine -match '--type=(\S+)') { $Matches[1] } elseif ($_.CommandLine -match 'webview-exe-name=(\S+)') { "browser of $($Matches[1])" } else { '' }
    Write-Host "PROC $($_.ProcessId) parent=$($_.ParentProcessId) $($_.Name) $k $([W]::Info($_.ProcessId))" }
  if (-not (Get-Process Taskmgr -ErrorAction SilentlyContinue)) { Start-Process taskmgr }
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
  $l | Where-Object { $_ -match 'Probe|WebView2|TreeItem \[Search|Group \[[ABW]' } | ForEach-Object { Write-Host $_ }
  Shot "$name-2"
  Stop-Process -Id $tm.Id -Force
  Stop-Process -Id $h.Id -Force
  Start-Sleep 5
}
Write-Host ([Environment]::OSVersion.VersionString)

Get-ComputerInfo OsName, OsDisplayVersion, OsBuildNumber | Out-String | Write-Host
$dir = Split-Path $Exe
$link = Join-Path ([Environment]::GetFolderPath('Programs')) 'ProbeHost.lnk'
$s = (New-Object -ComObject WScript.Shell).CreateShortcut($link); $s.TargetPath = "$Exe"; $s.Save()
icacls.exe "$Exe" /setintegritylevel medium | ForEach-Object { Write-Host $_ }
Variant 'medium' @() { explorer.exe "$Exe" }
Variant 'medium-aumid' @('aumid') { explorer.exe "$Exe" }
Variant 'medium-composition' @('composition') { explorer.exe "$Exe" }
Variant 'medium-composition-aumid' @('composition', 'aumid') { explorer.exe "$Exe" }

New-Item 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\AppModelUnlock' -Force | Out-Null
Set-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\AppModelUnlock' AllowDevelopmentWithoutDevLicense 1 -Type DWord
$b = New-Object System.Drawing.Bitmap 150, 150; $b.Save("$dir/logo.png"); $b.Dispose()
@"
<?xml version="1.0" encoding="utf-8"?>
<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10" xmlns:uap="http://schemas.microsoft.com/appx/manifest/uap/windows10" xmlns:rescap="http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities" IgnorableNamespaces="uap rescap">
  <Identity Name="OwnCord.Probe" Publisher="CN=Probe" Version="1.0.0.0" ProcessorArchitecture="neutral" />
  <Properties><DisplayName>Probe</DisplayName><PublisherDisplayName>Probe</PublisherDisplayName><Logo>logo.png</Logo></Properties>
  <Dependencies><TargetDeviceFamily Name="Windows.Desktop" MinVersion="10.0.19041.0" MaxVersionTested="10.0.26100.0" /></Dependencies>
  <Resources><Resource Language="en-us" /></Resources>
  <Applications><Application Id="App" Executable="probehost.exe" EntryPoint="Windows.FullTrustApplication">
    <uap:VisualElements DisplayName="ProbePackaged" Description="Probe" BackgroundColor="transparent" Square150x150Logo="logo.png" Square44x44Logo="logo.png" />
  </Application></Applications>
  <Capabilities><rescap:Capability Name="runFullTrust" /></Capabilities>
</Package>
"@ | Set-Content "$dir/AppxManifest.xml"
powershell.exe -NoProfile -Command "Add-AppxPackage -Register '$dir\AppxManifest.xml'" 2>&1 | ForEach-Object { Write-Host $_ }
$fam = powershell.exe -NoProfile -Command "(Get-AppxPackage OwnCord.Probe).PackageFamilyName"
Write-Host "family $fam"
if ($fam) { Variant 'packaged' @('composition') { explorer.exe "shell:AppsFolder\$fam!App" } }
exit 0
