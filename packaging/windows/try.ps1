# Installs the app as a user would, starts it, updates it while it runs and
# removes it. For a machine that is thrown away: it deletes the app's data.
#
#   try.ps1 <folder with the installer> <practice folder (D-366)> <release tool>
param([Parameter(Mandatory)][string]$Folder, [Parameter(Mandatory)][string]$Practice, [Parameter(Mandatory)][string]$Tool)
$ErrorActionPreference = 'Stop'

# The installer for this machine, among those for others.
$its = if ([Runtime.InteropServices.RuntimeInformation]::OSArchitecture -eq 'Arm64') { '*-arm64-setup.exe' } else { '*-x64-setup.exe' }
$setup = (Get-ChildItem $Folder -Filter $its).FullName
$version = [regex]::Match($setup, '-(\d+\.\d+\.\d+)-').Groups[1].Value
$dir = "$env:LOCALAPPDATA\Programs\OwnCordNative"
$exe = "$dir\owncord-native.exe"
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$scheme = 'HKCU:\Software\Classes\owncord-next'
$entry = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\com.owncord.native'

function Check([string]$What, [bool]$Holds) {
    if (-not $Holds) { throw "FAILED: $What" }
    Write-Host "ok: $What"
}
function Wait-Until([scriptblock]$Holds, [int]$Seconds) {
    foreach ($i in 1..($Seconds * 4)) {
        if (& $Holds) { return $true }
        Start-Sleep -Milliseconds 250
    }
    return $false
}
function App { Get-Process owncord-native -ErrorAction SilentlyContinue }
function Has-Window { [bool](App | Where-Object { $_.MainWindowHandle -ne 0 }) }
function Run-It([string]$File, [string[]]$With) {
    (Start-Process $File $With -PassThru -Wait).ExitCode
}

if ($its -like '*x64*') {
    $arm = (Get-ChildItem $Folder -Filter '*-arm64-setup.exe').FullName
    Check 'the ARM installer refuses this PC' ((Run-It $arm @('/S')) -eq 1 -and -not (Test-Path $dir))
}
Check 'it installs without a window' ((Run-It $setup @('/S')) -eq 0)
Check 'the program has the version' ((Get-Item $exe).VersionInfo.ProductVersion -eq $version)
$pe = [IO.File]::ReadAllBytes($exe)
$machine = [BitConverter]::ToUInt16($pe, [BitConverter]::ToInt32($pe, 60) + 4)
Check 'the program is made for this machine' ($machine -eq $(if ($its -like '*x64*') { 0x8664 } else { 0xaa64 }))
Check 'the licences are there' (Test-Path "$dir\third-party-notices.html")
Check 'Windows lists it' ((Get-ItemProperty $entry).DisplayVersion -eq $version)
$menu = (New-Object -ComObject Shell.Application).Namespace("$env:APPDATA\Microsoft\Windows\Start Menu\Programs")
$link = $menu.ParseName('OwnCord (Native).lnk')
Check 'its shortcut has the id' ($link.ExtendedProperty('System.AppUserModel.ID') -eq 'com.owncord.native')

Start-Process $exe
Check 'it opens a window' (Wait-Until { Has-Window } 60)
Start-Sleep 5
Check 'it still runs' ([bool](App))
$first = (App).Id
Check 'it opens its own links' ((Get-ItemProperty "$scheme\shell\open\command").'(default)' -like "`"$exe`"*")

# An update: the installer starts while the app is still closing.
$setupRun = Start-Process $setup @('/UPDATE', '/P', '/R') -PassThru
Start-Sleep 4
Check 'the update waits for the app' (-not $setupRun.HasExited -and [bool](App | Where-Object Id -eq $first))
Stop-Process -Id $first
Check 'the update ends' ($setupRun.WaitForExit(60000) -and $setupRun.ExitCode -eq 0)
Check 'the new version starts' (Wait-Until { (Has-Window) -and (App).Id -ne $first } 60)

# Someone installs over a running app without a window: nothing changes.
Check 'it does not replace a running app' ((Run-It $setup @('/S')) -eq 2)
Stop-Process -Name owncord-native
Start-Sleep 2

# The same with the updater itself: an old version finds the signed offer,
# downloads it and hands over. Then the way back.
Write-Host "installed: $([math]::Round((Get-ItemProperty $entry).EstimatedSize / 1024, 1)) MB"
function Installed { (Get-ItemProperty $entry).DisplayVersion }
$old = (Get-ChildItem "$Practice\old" -Filter $its).FullName
Check 'an older installer runs over a newer app' ((Run-It $old @('/S')) -eq 0 -and (Installed) -eq '0.0.1')
Start-Process $exe
Check 'the older app opens' (Wait-Until { Has-Window } 60)
$first = (App).Id
& $Tool rehearse "$Practice\channel" --key (Get-Content "$Practice\key.txt") --from 0.0.1
Check 'the updater takes the offer' ($LASTEXITCODE -eq 0)
Start-Sleep 3
Check 'nothing changes while the app runs' ((Installed) -eq '0.0.1')
Stop-Process -Id $first
Check 'the update is there' (Wait-Until { (Installed) -eq $version } 60)
Check 'and started' (Wait-Until { (Has-Window) -and (App).Id -ne $first } 60)
Stop-Process -Name owncord-native
Start-Sleep 2

# Updates that go wrong. First without the room for the new version: the old
# one stays and starts again.
$disk = "$env:TEMP\oc-small.vhd"
$mounted = 'O:'
function Disk-Part([string]$Commands) {
    $Commands | diskpart | Out-Host
    if ($LASTEXITCODE -ne 0) { throw 'diskpart did not work' }
}
$megabytes = [int][math]::Ceiling((Get-Item $exe).Length / 1MB) + 40
Disk-Part @"
create vdisk file="$disk" maximum=$megabytes type=fixed
select vdisk file="$disk"
attach vdisk
create partition primary
format fs=ntfs quick
assign letter=$($mounted[0])
"@
$small = "$mounted\OwnCord"
Check 'it installs on a small disk' ((Run-It $setup @('/S', "/D=$small")) -eq 0)
$before = (Get-FileHash "$small\owncord-native.exe").Hash
# -Wait would wait for the app it starts too.
$setupRun = Start-Process $setup @('/UPDATE', '/S', '/R', "/D=$small") -PassThru
Check 'an update that does not fit fails' ($setupRun.WaitForExit(60000) -and $setupRun.ExitCode -eq 2)
Check 'the version that was there starts' (Wait-Until { (App).Path -eq "$small\owncord-native.exe" } 20)
Check 'and is unchanged' ((Get-FileHash "$small\owncord-native.exe").Hash -eq $before)
Check 'nothing half is left' (-not (Test-Path "$small\owncord-native.exe.new"))
Stop-Process -Name owncord-native
Start-Sleep 2
Start-Process "$small\uninstall.exe" @('/S')
Check 'it leaves the small disk' (Wait-Until { -not (Test-Path $small) } 60)
Disk-Part "select vdisk file=`"$disk`"`ndetach vdisk"
Remove-Item $disk

# The installer is stopped halfway, as when the PC goes off.
Check 'it installs again' ((Run-It $setup @('/S')) -eq 0)
$before = (Get-FileHash $exe).Hash
$setupRun = Start-Process $setup @('/UPDATE', '/S', '/R') -PassThru
Check 'the update has begun' (Wait-Until { Test-Path "$exe.new" } 30)
Stop-Process -Id $setupRun.Id
Start-Sleep 1
Check 'the version that was there is whole' ((Get-FileHash $exe).Hash -eq $before)
Check 'the next update works' ((Run-It $setup @('/UPDATE', '/S')) -eq 0 -and -not (Test-Path "$exe.new"))

# A second copy in a folder of its own stays known to Windows when the first
# one is removed.
$other = "$env:LOCALAPPDATA\Programs\OwnCord Other"
Check 'it installs in another folder' ((Run-It $setup @('/S', "/D=$other")) -eq 0 -and (Test-Path "$other\owncord-native.exe"))
$menuEntry = "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\OwnCord (Native).lnk"
$updates = "$env:LOCALAPPDATA\OwnCordNative\updates"
New-Item "$updates\OwnCordNative-setup.exe" -Force | Out-Null
Start-Process "$dir\uninstall.exe" @('/S')
Check 'the first copy goes away' (Wait-Until { -not (Test-Path $dir) } 60)
Start-Sleep 2
Check 'Windows still lists the second' ((Get-ItemProperty $entry).InstallLocation -eq $other)
Check 'the shortcut of the second is still there' (Test-Path $menuEntry)
Check 'no downloaded installer is left' (-not (Test-Path $updates))
$dir = $other
$exe = "$dir\owncord-native.exe"
Start-Process $exe
Check 'the second opens' (Wait-Until { Has-Window } 60)
Check 'and takes the links' (Wait-Until { (Get-ItemProperty "$scheme\shell\open\command" -ErrorAction SilentlyContinue).'(default)' -like "`"$exe`"*" } 20)
Stop-Process -Name owncord-native
Start-Sleep 2

if (-not (Test-Path $run)) { New-Item $run | Out-Null }
Set-ItemProperty $run OwnCordNative "`"$exe`" --minimized"
cmdkey /generic:test.com.owncord.native /user:someone /pass:nothing | Out-Null
cmdkey /generic:test.com.owncord.other /user:someone /pass:nothing | Out-Null
# The uninstaller goes on in a copy of itself.
Start-Process "$dir\uninstall.exe" @('/S', '/FORGET')
Check 'it goes away' (Wait-Until { -not (Test-Path $dir) -and -not (Test-Path $entry) } 60)
Start-Sleep 2
Check 'no shortcut is left' (-not (Test-Path $menuEntry))
Check 'no link handler is left' (-not (Test-Path $scheme))
Check 'no login entry is left' (-not (Get-Item $run).GetValue('OwnCordNative'))
Check 'no data is left' (-not (Test-Path "$env:APPDATA\OwnCordNative") -and -not (Test-Path "$env:LOCALAPPDATA\OwnCordNative"))
$kept = cmdkey /list | Out-String
Check 'no sign-in is left' (-not $kept.Contains('test.com.owncord.native'))
Check 'the sign-ins of others are' ($kept.Contains('test.com.owncord.other'))
cmdkey /delete:test.com.owncord.other | Out-Null
