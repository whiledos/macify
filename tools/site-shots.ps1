# Screenshots of Macify's windows for the website (site/assets/shots), taken from the UI mock (launch config "ui",
# port 4173) with headless Edge on a transparent background at 2x. Run while the mock server is up.
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot -Parent)
$edge = @("${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe", "$env:ProgramFiles\Microsoft\Edge\Application\msedge.exe") |
    Where-Object { Test-Path $_ } | Select-Object -First 1
$out = Join-Path (Get-Location) 'site\assets\shots'
New-Item -ItemType Directory -Force $out | Out-Null
$profile = Join-Path (Get-Location) 'target\edge-shots'
$shots = @(
    @{ name = 'finder';   url = 'finder/index.html?shot';           size = '1180,740' },
    @{ name = 'settings'; url = 'settings/index.html?shot#dock';    size = '980,720' },
    @{ name = 'sound';    url = 'sound/index.html?shot&warm';       size = '340,330' },
    @{ name = 'spotlight'; url = 'spotlight/index.html?shot&warm';  size = '760,520' }
)
foreach ($shot in $shots) {
    $file = Join-Path $out "$($shot.name).png"
    # Edge writes harmless warnings to stderr: run it as its own process and wait
    $arguments = @('--headless=new', '--disable-gpu', '--hide-scrollbars', "--user-data-dir=`"$profile`"", '--force-device-scale-factor=2',
        '--default-background-color=00000000', '--virtual-time-budget=4000', "--window-size=$($shot.size)",
        "--screenshot=`"$file`"", "http://localhost:4173/$($shot.url)")
    Start-Process -FilePath $edge -ArgumentList $arguments -Wait -WindowStyle Hidden
    Start-Sleep -Milliseconds 300
    Get-Item $file | Select-Object Name, Length
}
