# Windows IME run of the IME probe on a GitHub-hosted runner.
#
# Installs a Microsoft input method (Pinyin for zh-CN, or the Microsoft
# Japanese IME), starts the probe, clicks the single-line input and types
# real key events with SendInput, so the IME composes them itself. Writes the
# probe's stdout, screenshots and summary.tsv (one PASS/FAIL row per
# scenario) to -Out. Exit 0 when the harness ran; with -Strict, 1 on a FAIL;
# 3 when the probe window never opened.
#
# Usage: run-windows.ps1 -Probe path\to\owncord-ime-probe.exe -Out dir [-Ime pinyin|japanese] [-Strict]
param(
    [Parameter(Mandatory = $true)][string]$Probe,
    [Parameter(Mandatory = $true)][string]$Out,
    [ValidateSet('pinyin', 'japanese')][string]$Ime = 'pinyin',
    [switch]$Strict
)
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force -Path $Out | Out-Null

Add-Type -AssemblyName System.Drawing
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class Kb {
    [StructLayout(LayoutKind.Sequential)] public struct KEYBDINPUT { public ushort wVk; public ushort wScan; public uint dwFlags; public uint time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Sequential)] public struct MOUSEINPUT { public int dx; public int dy; public uint mouseData; public uint dwFlags; public uint time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Explicit)] public struct INPUTUNION { [FieldOffset(0)] public MOUSEINPUT mi; [FieldOffset(0)] public KEYBDINPUT ki; }
    [StructLayout(LayoutKind.Sequential)] public struct INPUT { public uint type; public INPUTUNION u; }
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
    [DllImport("user32.dll", SetLastError = true)] public static extern uint SendInput(uint n, INPUT[] inputs, int size);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref POINT p);
    [DllImport("user32.dll")] public static extern IntPtr LoadKeyboardLayout(string id, uint flags);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] public static extern IntPtr GetKeyboardLayout(uint thread);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, IntPtr pid);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern IntPtr SendMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
    [DllImport("imm32.dll")] public static extern IntPtr ImmGetDefaultIMEWnd(IntPtr h);
    // WM_IME_CONTROL to the window's default IME window works across
    // processes, unlike ImmGetContext.
    public static int ImeControl(IntPtr h, int cmd, int value) {
        var ime = ImmGetDefaultIMEWnd(h);
        if (ime == IntPtr.Zero) return -1;
        return SendMessage(ime, 0x0283, (IntPtr)cmd, (IntPtr)value).ToInt32();
    }
    public static void Key(ushort vk, bool up) {
        var i = new INPUT[1];
        i[0].type = 1; i[0].u.ki.wVk = vk; i[0].u.ki.dwFlags = up ? 2u : 0u;
        SendInput(1, i, Marshal.SizeOf(typeof(INPUT)));
    }
    public static void Click() {
        var i = new INPUT[2];
        i[0].type = 0; i[0].u.mi.dwFlags = 0x0002;
        i[1].type = 0; i[1].u.mi.dwFlags = 0x0004;
        SendInput(2, i, Marshal.SizeOf(typeof(INPUT)));
    }
}
'@

function Shot([string]$name) {
    Start-Sleep -Milliseconds 600
    $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
    $bmp.Save((Join-Path $Out "$name.png"), [System.Drawing.Imaging.ImageFormat]::Png)
    $g.Dispose(); $bmp.Dispose()
}
Add-Type -AssemblyName System.Windows.Forms

$vk = @{ space = 0x20; enter = 0x0D; esc = 0x1B; back = 0x08; left = 0x25; down = 0x28; shift = 0x10 }
function Keys([string[]]$keys) {
    foreach ($k in $keys) {
        if ($vk.ContainsKey($k)) { $code = $vk[$k] }
        elseif ($k.Length -eq 1) { $code = [int][char]$k.ToUpper() }
        else { throw "unknown key $k" }
        [Kb]::Key([uint16]$code, $false); Start-Sleep -Milliseconds 40
        [Kb]::Key([uint16]$code, $true); Start-Sleep -Milliseconds 120
    }
}

# ------------------------------------------------------------ input method
$tip = @{
    pinyin   = @{ lang = 'zh-CN'; tip = '0804:{81D4E9C9-1D3B-41BC-9E6C-4B40BF79E35E}{FA550B04-5AD7-411F-A5AC-CA038EC515D7}'; hkl = '00000804' }
    japanese = @{ lang = 'ja-JP'; tip = '0411:{03B5835F-F03C-411B-9CE2-AA23E1171E36}{A76C93D9-5523-4E90-AAFA-4DB112F9AC76}'; hkl = '00000411' }
}[$Ime]
"windows: $([Environment]::OSVersion.VersionString)" | Tee-Object -FilePath (Join-Path $Out 'env.txt')
"session: $([Environment]::UserInteractive) user $env:USERNAME" | Tee-Object -FilePath (Join-Path $Out 'env.txt') -Append
try {
    $caps = Get-WindowsCapability -Online -Name "Language.Basic~~~$($tip.lang)*" -ErrorAction Stop
    $caps | Format-List Name, State | Out-String | Tee-Object -FilePath (Join-Path $Out 'env.txt') -Append
    foreach ($c in $caps) { if ($c.State -ne 'Installed') { Add-WindowsCapability -Online -Name $c.Name | Out-Null } }
} catch { "capability step failed: $_" | Tee-Object -FilePath (Join-Path $Out 'env.txt') -Append }
$list = New-WinUserLanguageList en-US
$list.Add($tip.lang)
$list[1].InputMethodTips.Clear()
$list[1].InputMethodTips.Add($tip.tip)
Set-WinUserLanguageList $list -Force
Set-WinDefaultInputMethodOverride -InputTip $tip.tip
Get-WinUserLanguageList | Format-List | Out-String | Tee-Object -FilePath (Join-Path $Out 'env.txt') -Append

# ------------------------------------------------------------------ probe
$stdout = Join-Path $Out 'probe.log'
$p = Start-Process -FilePath $Probe -RedirectStandardOutput $stdout -RedirectStandardError (Join-Path $Out 'probe.err') -PassThru
$hwnd = [IntPtr]::Zero
for ($i = 0; $i -lt 60 -and $hwnd -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 500; $p.Refresh(); $hwnd = $p.MainWindowHandle }
if ($hwnd -eq [IntPtr]::Zero) { "probe window not found"; exit 3 }
Start-Sleep -Seconds 2
[Kb]::SetForegroundWindow($hwnd) | Out-Null
$scale = [Kb]::GetDpiForWindow($hwnd) / 96.0
$pt = New-Object Kb+POINT; $pt.X = [int](360 * $scale); $pt.Y = [int](198 * $scale)
[Kb]::ClientToScreen($hwnd, [ref]$pt) | Out-Null
[Kb]::SetCursorPos($pt.X, $pt.Y) | Out-Null; [Kb]::Click(); Start-Sleep -Milliseconds 500
# Ask the window's thread to switch to the IME's layout (WM_INPUTLANGCHANGEREQUEST).
$hkl = [Kb]::LoadKeyboardLayout($tip.hkl, 1)
[Kb]::PostMessage($hwnd, 0x0050, [IntPtr]::Zero, $hkl) | Out-Null
Start-Sleep -Seconds 1
$thread = [Kb]::GetWindowThreadProcessId($hwnd, [IntPtr]::Zero)
"foreground ok: $([Kb]::GetForegroundWindow() -eq $hwnd); layout 0x{0:X}" -f [Kb]::GetKeyboardLayout($thread).ToInt64() | Tee-Object -FilePath (Join-Path $Out 'env.txt') -Append
Shot '00-window'

function Mark { (Get-Content $stdout -ErrorAction SilentlyContinue | Measure-Object -Line).Lines }
function Slice([int]$from) { Get-Content $stdout -Encoding utf8 | Select-Object -Skip $from }
$summary = Join-Path $Out 'summary.tsv'
"ime`tscenario`tresult`texpected`tgot" | Set-Content -Path $summary -Encoding utf8
# Commits the probe printed since $from (`[commit #N single] "text"`).
function Commits([int]$from) {
    # A busy runner needs a moment to print the last key's commit.
    Start-Sleep -Milliseconds 1000
    Slice $from | ForEach-Object { if ($_ -match '^\[commit #\d+ single\] "(.*)"') { $Matches[1] } }
}
# The selection of the last preedit line since $from (`selection A..B`).
function LastSelection([int]$from) {
    $sel = 'none'
    Slice $from | ForEach-Object { if ($_ -match 'preedit: composing .* selection (\d+\.\.\d+)') { $sel = $Matches[1] } }
    $sel
}
function Judge([string]$scenario, [bool]$ok, [string]$expected, [string]$got) {
    $r = if ($ok) { 'PASS' } else { 'FAIL' }
    "$Ime`t$scenario`t$r`t$expected`t$got" | Add-Content -Path $summary -Encoding utf8
    "  ${scenario}: $r (expected $expected, got $got)"
    if (-not $ok) { Slice $script:m | Select-Object -Last 40 | ForEach-Object { "    probe: $_" } }
}

if ($Ime -eq 'pinyin') {
    $m = Mark; Keys n, i, h, a, o; Shot '1-nihao-preedit'; Keys space; Keys enter; Shot '1-nihao-sent'
    $got = @(Commits $m) -join '|'
    Judge '1-nihao' ($got -eq '你好') '你好' $got
    $m = Mark; Keys z, h, o, n, g, g, u, o; $before = LastSelection $m
    Keys left, left; Shot '4-zhongguo-left'; $after = LastSelection $m
    Keys space; Keys enter
    $got = @(Commits $m) -join '|'
    Judge '4-zhongguo-left' ($got -eq '中国') '中国' $got
    Judge '4-caret-in-preedit' ($before -ne $after -and $after -ne 'none') 'collapsed caret moves left' "$before -> $after"
    $m = Mark; Keys n, i, h, a, o; Keys esc; Shot '8-after-esc'; Keys enter; Shot '8-esc-sent'
    $got = @(Commits $m) -join '|'
    Judge '8-esc-cancel' ($got -eq '') 'nothing sent' $got
} else {
    # The Microsoft IME starts closed or in alphanumeric mode, and a Kanji
    # key toggle depends on that start state (G-249): open it and set
    # hiragana (native, full shape, roman) directly, then read it back.
    $mode = 'none'
    for ($i = 0; $i -lt 10; $i++) {
        [Kb]::ImeControl($hwnd, 0x0006, 1) | Out-Null
        [Kb]::ImeControl($hwnd, 0x0002, 0x19) | Out-Null
        Start-Sleep -Milliseconds 300
        $open = [Kb]::ImeControl($hwnd, 0x0005, 0)
        $conv = [Kb]::ImeControl($hwnd, 0x0001, 0)
        $mode = "open $open, conversion 0x{0:X}" -f $conv
        if ($open -eq 1 -and ($conv -band 1)) { break }
    }
    if (-not ($mode -like 'open 1,*')) {
        [Kb]::Key(0x19, $false); [Kb]::Key(0x19, $true); Start-Sleep -Milliseconds 500
        $mode += "; after Kanji key: open $([Kb]::ImeControl($hwnd, 0x0005, 0))"
    }
    "ime mode: $mode" | Tee-Object -FilePath (Join-Path $Out 'env.txt') -Append
    $m = Mark; Keys n, i, h, o, n, g, o; Shot '5-nihongo-preedit'; Keys space; Shot '5-nihongo-converted'; Keys enter; Keys enter
    $got = @(Commits $m) -join '|'
    Judge '5a-nihongo' ($got -eq '日本語') '日本語' $got
}
Stop-Process -Id $p.Id -Force
Get-Content $summary -Encoding utf8
if ($Strict -and (Select-String -Path $summary -Pattern "`tFAIL`t" -Quiet)) { exit 1 }
exit 0
