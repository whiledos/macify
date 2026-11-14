# Generates the placeholder app icon (app/src-tauri/icons/icon.ico): a rounded tile in the
# Macify accent colour with a dock capsule and an island capsule. Replace with real artwork later.
param([string]$Out = (Join-Path $PSScriptRoot '..\app\src-tauri\icons\icon.ico'))

Add-Type -AssemblyName System.Drawing

function New-RoundedRect([float]$x, [float]$y, [float]$w, [float]$h, [float]$r) {
    $p = New-Object System.Drawing.Drawing2D.GraphicsPath
    $d = $r * 2
    $p.AddArc($x, $y, $d, $d, 180, 90)
    $p.AddArc($x + $w - $d, $y, $d, $d, 270, 90)
    $p.AddArc($x + $w - $d, $y + $h - $d, $d, $d, 0, 90)
    $p.AddArc($x, $y + $h - $d, $d, $d, 90, 90)
    $p.CloseFigure()
    $p
}

function New-Frame([int]$size) {
    $bmp = New-Object System.Drawing.Bitmap $size, $size, ([System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = 'AntiAlias'
    $g.Clear([System.Drawing.Color]::Transparent)
    $s = [float]$size

    $tile = New-RoundedRect ($s * 0.04) ($s * 0.04) ($s * 0.92) ($s * 0.92) ($s * 0.21)
    $rect = New-Object System.Drawing.RectangleF 0, 0, $s, $s
    $fill = New-Object System.Drawing.Drawing2D.LinearGradientBrush $rect, ([System.Drawing.Color]::FromArgb(255, 0xA9, 0xC2, 0xD8)), ([System.Drawing.Color]::FromArgb(255, 0x5C, 0x7B, 0x98)), 90
    $g.FillPath($fill, $tile)

    $island = New-RoundedRect ($s * 0.33) ($s * 0.17) ($s * 0.34) ($s * 0.10) ($s * 0.05)
    $g.FillPath((New-Object System.Drawing.SolidBrush ([System.Drawing.Color]::FromArgb(230, 20, 28, 38))), $island)

    $dock = New-RoundedRect ($s * 0.18) ($s * 0.62) ($s * 0.64) ($s * 0.17) ($s * 0.085)
    $g.FillPath((New-Object System.Drawing.SolidBrush ([System.Drawing.Color]::FromArgb(205, 255, 255, 255))), $dock)
    foreach ($i in 0..2) {
        $dot = New-RoundedRect ($s * (0.27 + 0.18 * $i)) ($s * 0.665) ($s * 0.12) ($s * 0.12) ($s * 0.035)
        $g.FillPath((New-Object System.Drawing.SolidBrush ([System.Drawing.Color]::FromArgb(150, 0x5C, 0x7B, 0x98))), $dot)
    }
    $g.Dispose()
    $stream = New-Object System.IO.MemoryStream
    $bmp.Save($stream, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
    , $stream.ToArray()
}

$sizes = 16, 24, 32, 48, 64, 128, 256
$frames = foreach ($size in $sizes) { , (New-Frame $size) }

$ico = New-Object System.IO.MemoryStream
$w = New-Object System.IO.BinaryWriter $ico
$w.Write([uint16]0); $w.Write([uint16]1); $w.Write([uint16]$sizes.Count)
$offset = 6 + 16 * $sizes.Count
for ($i = 0; $i -lt $sizes.Count; $i++) {
    $dim = if ($sizes[$i] -ge 256) { 0 } else { $sizes[$i] }
    $w.Write([byte]$dim); $w.Write([byte]$dim); $w.Write([byte]0); $w.Write([byte]0)
    $w.Write([uint16]1); $w.Write([uint16]32)
    $w.Write([uint32]$frames[$i].Length); $w.Write([uint32]$offset)
    $offset += $frames[$i].Length
}
foreach ($f in $frames) { $w.Write($f) }
$w.Flush()
New-Item -ItemType Directory -Force (Split-Path $Out) | Out-Null
[System.IO.File]::WriteAllBytes($Out, $ico.ToArray())
"wrote $Out ($($ico.Length) bytes, $($sizes.Count) sizes)"
