Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class IsletIcons {
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern uint PrivateExtractIcons(string file, int index, int width, int height, IntPtr[] icons, uint[] ids, uint count, uint flags);
    [DllImport("user32.dll")]
    public static extern bool DestroyIcon(IntPtr icon);
}
"@
$target = $env:ISLET_ICON_EXE
$packageName = ($target -split '_')[0]
$package = Get-AppxPackage -Name $packageName -ErrorAction SilentlyContinue | Select-Object -First 1
if (!$package -and ($target -like '*teams*')) { $package = Get-AppxPackage -Name MSTeams -ErrorAction SilentlyContinue | Select-Object -First 1 }
if ($package) {
    try {
        $manifest = [xml](Get-Content -LiteralPath (Join-Path $package.InstallLocation 'AppxManifest.xml'))
        $logo = @($manifest.Package.Applications.Application)[0].VisualElements.Square44x44Logo
        $logoPath = Join-Path $package.InstallLocation $logo
        $directory = Split-Path $logoPath
        $stem = [IO.Path]::GetFileNameWithoutExtension($logoPath)
        $asset = Get-ChildItem -LiteralPath $directory -Filter ($stem + '.targetsize-*_altform-unplated.png') |
            Sort-Object { if ($_.Name -match 'targetsize-(\d+)') { [int]$Matches[1] } else { 0 } } -Descending | Select-Object -First 1
        if ($asset) {
            [Convert]::ToBase64String([IO.File]::ReadAllBytes($asset.FullName))
            exit
        }
    } catch {}
}
$names = if ($target -like '*msteams*' -or $target -like '*ms-teams*' -or $target -eq 'teams.exe') { @('ms-teams','msteams','teams') } else { @([IO.Path]::GetFileNameWithoutExtension($target)) }
foreach ($process in (Get-Process -Name $names -ErrorAction SilentlyContinue)) {
    try {
        $handles = [IntPtr[]]::new(1)
        $ids = [uint32[]]::new(1)
        $source = $process.Path
        $archive = Join-Path (Split-Path $source) 'resources\app.asar'
        if (Test-Path -LiteralPath $archive) {
            $reader = $null
            try {
                $reader = [IO.BinaryReader]::new([IO.File]::OpenRead($archive))
                $prefix = $reader.ReadBytes(16)
                $header = [Text.Encoding]::UTF8.GetString($reader.ReadBytes([BitConverter]::ToInt32($prefix, 12))) | ConvertFrom-Json
                $entry = $header.files.build.files.icons.files.png.files.'512x512.png'
                if ($entry -and !$entry.unpacked) {
                    [void]$reader.BaseStream.Seek(8 + [BitConverter]::ToUInt32($prefix, 4) + [long]$entry.offset, [IO.SeekOrigin]::Begin)
                    [Convert]::ToBase64String($reader.ReadBytes([int]$entry.size))
                    exit
                }
            } catch {} finally { if ($reader) { $reader.Dispose() } }
        }
        $resource = Join-Path (Split-Path $source) 'resources\app.asar.unpacked\build\icons\win\icon.ico'
        if (Test-Path -LiteralPath $resource) { $source = $resource }
        $count = [IsletIcons]::PrivateExtractIcons($source, 0, 128, 128, $handles, $ids, 1, 0)
        if ($count -ne 1 -or $handles[0] -eq [IntPtr]::Zero) { continue }
        try {
            $icon = [Drawing.Icon]::FromHandle($handles[0])
            $bitmap = $icon.ToBitmap()
            $icon.Dispose()
        } finally { [void][IsletIcons]::DestroyIcon($handles[0]) }
        $stream = [IO.MemoryStream]::new()
        $bitmap.Save($stream, [Drawing.Imaging.ImageFormat]::Png)
        [Convert]::ToBase64String($stream.ToArray())
        $stream.Dispose(); $bitmap.Dispose()
        break
    } catch {}
}
