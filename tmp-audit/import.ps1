$ErrorActionPreference = 'Stop'
Invoke-WebRequest https://github.com/J3vb/OwnCord/releases/download/v3.1.1/OwnCord_3.1.1_x64-setup.exe -OutFile old.exe
(Start-Process ./old.exe '/S' -PassThru -Wait).ExitCode
$data = "$env:APPDATA\com.owncord.client"
New-Item $data -ItemType Directory -Force | Out-Null
Copy-Item tmp-audit/settings.json, tmp-audit/certs.json $data
$exe = Get-ChildItem $env:LOCALAPPDATA, "$env:LOCALAPPDATA\Programs" -Recurse -Depth 2 -Filter 'owncord*.exe' -ErrorAction SilentlyContinue | Select-Object -First 1
Write-Host "old client: $($exe.FullName)"
$env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = '--remote-debugging-port=9222'
Start-Process $exe.FullName
Start-Sleep 25
node tmp-audit/seed.mjs
if ($LASTEXITCODE) { throw 'seed' }
Start-Sleep 3
function State { Get-ChildItem $data, "$env:LOCALAPPDATA\com.owncord.client\EBWebView\Default\Local Storage" -Recurse -File -ErrorAction SilentlyContinue | ForEach-Object { "$($_.Name) $($_.Length)" } }
Write-Host '=== while it runs'; State
./target/debug/examples/imp.exe
Write-Host "exit $LASTEXITCODE"
Get-Process | Where-Object Name -like 'owncord*' | ForEach-Object { $_.CloseMainWindow() | Out-Null }
Start-Sleep 5
Get-Process | Where-Object Name -like 'owncord*' | Stop-Process -Force
Start-Sleep 5
Write-Host '=== after it quit'
$before = State
./target/debug/examples/imp.exe
Write-Host "exit $LASTEXITCODE"
Write-Host "unchanged: $(-not (Compare-Object $before (State)))"
