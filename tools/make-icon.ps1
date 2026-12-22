# Generates the app icon (app/icons/icon.ico) and the README picture (docs/icon.png): a squircle in blue and
# violet with a lowercase "m" made of two arches of glass. Original artwork, drawn with System.Drawing only.
param(
    [string]$Out = (Join-Path $PSScriptRoot '..\app\icons\icon.ico'),
    [string]$Picture = (Join-Path $PSScriptRoot '..\docs\logo.png')
)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing

function New-Color([int]$a, [int]$r, [int]$g, [int]$b) { [System.Drawing.Color]::FromArgb($a, $r, $g, $b) }
function New-Point([float]$x, [float]$y) { New-Object System.Drawing.PointF $x, $y }

function New-Gradient($from, $to, [object[]]$colors, [float[]]$at) {
    $brush = New-Object System.Drawing.Drawing2D.LinearGradientBrush $from, $to, $colors[0], $colors[-1]
    $blend = New-Object System.Drawing.Drawing2D.ColorBlend
    $blend.Colors = [System.Drawing.Color[]]$colors
    $blend.Positions = $at
    $brush.InterpolationColors = $blend
    $brush.WrapMode = 'TileFlipXY'
    $brush
}

# A superellipse: corners that run into the sides without a visible join.
function New-Squircle([float]$cx, [float]$cy, [float]$half) {
    $points = foreach ($i in 0..719) {
        $t = $i * [math]::PI / 360
        $c = [math]::Cos($t); $s = [math]::Sin($t)
        New-Point ($cx + $half * [math]::Sign($c) * [math]::Pow([math]::Abs($c), 0.4)) `
                  ($cy + $half * [math]::Sign($s) * [math]::Pow([math]::Abs($s), 0.4))
    }
    $path = New-Object System.Drawing.Drawing2D.GraphicsPath
    $path.AddPolygon([System.Drawing.PointF[]]$points)
    , $path
}

# One arch of the "m" (in the 1024 grid): up the left leg, over, down the right one, as a filled outline.
function New-Arch([float]$left, [float]$right, [float]$top, [float]$bottom, [float]$width) {
    $r = ($right - $left) / 2
    $path = New-Object System.Drawing.Drawing2D.GraphicsPath
    $path.AddLine($left, $bottom, $left, ($top + $r))
    $path.AddArc($left, $top, ($r * 2), ($r * 2), 180, 180)
    $path.AddLine($right, ($top + $r), $right, $bottom)
    $pen = New-Object System.Drawing.Pen ([System.Drawing.Color]::Black), $width
    $pen.StartCap = 'Round'; $pen.EndCap = 'Round'; $pen.LineJoin = 'Round'
    $path.Widen($pen)
    $path.FillMode = 'Winding'
    $pen.Dispose()
    , $path
}

function New-Art([int]$canvas, [int]$size) {
    $bmp = New-Object System.Drawing.Bitmap $canvas, $canvas, ([System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = 'AntiAlias'
    $g.PixelOffsetMode = 'HighQuality'
    $g.Clear([System.Drawing.Color]::Transparent)
    $g.ScaleTransform(($canvas / 1024.0), ($canvas / 1024.0))
    # small sizes: a heavier letter and none of the fine detail, which would only turn into mud
    $small = $size -le 32

    $half = if ($small) { 504 } else { 476 }
    $tile = New-Squircle 512 512 $half
    $base = New-Gradient (New-Point 120 40) (New-Point 904 984) `
        @((New-Color 255 92 214 255), (New-Color 255 55 112 250), (New-Color 255 88 44 212)) @(0.0, 0.48, 1.0)
    $g.FillPath($base, $tile)
    $g.SetClip($tile)

    if (-not $small) {
        # two slow waves of light along the bottom
        foreach ($wave in @(@(690, 36), @(800, 30))) {
            $y = $wave[0]
            $path = New-Object System.Drawing.Drawing2D.GraphicsPath
            $path.AddBezier(0, ($y + 60), 300, ($y - 120), 620, ($y + 150), 1024, ($y - 90))
            $path.AddLine(1024, 1024, 0, 1024)
            $path.CloseFigure()
            $g.FillPath((New-Object System.Drawing.SolidBrush (New-Color $wave[1] 190 225 255)), $path)
        }
        $sheen = New-Gradient (New-Point 0 36) (New-Point 0 520) @((New-Color 95 255 255 255), (New-Color 0 255 255 255)) @(0.0, 1.0)
        $g.FillRectangle($sheen, 0, 36, 1024, 483)
    }

    if ($small) {
        $arches = @((New-Arch 232 512 250 758 150), (New-Arch 512 792 250 758 150))
    } else {
        $arches = @((New-Arch 270 512 312 718 120), (New-Arch 512 754 312 718 120))
    }

    if (-not $small) {
        # a soft shadow: the letter again, lower, in ever wider and fainter strokes
        $state = $g.Save()
        $g.TranslateTransform(0, 24)
        foreach ($spread in 56, 42, 30, 18, 8) {
            $pen = New-Object System.Drawing.Pen (New-Color 11 18 10 90), $spread
            $pen.LineJoin = 'Round'
            foreach ($arch in $arches) { $g.DrawPath($pen, $arch) }
            $pen.Dispose()
        }
        foreach ($arch in $arches) { $g.FillPath((New-Object System.Drawing.SolidBrush (New-Color 30 18 10 90)), $arch) }
        $g.Restore($state)
    }

    foreach ($arch in $arches) {
        $top = if ($small) { 255 } else { 244 }
        $bottom = if ($small) { 235 } else { 180 }
        $glass = New-Gradient (New-Point 0 240) (New-Point 0 790) `
            @((New-Color $top 255 255 255), (New-Color $bottom 214 230 255)) @(0.0, 1.0)
        $g.FillPath($glass, $arch)
        if (-not $small) {
            $edge = New-Gradient (New-Point 240 240) (New-Point 784 790) `
                @((New-Color 255 255 255 255), (New-Color 70 255 255 255), (New-Color 230 190 215 255)) @(0.0, 0.5, 1.0)
            $pen = New-Object System.Drawing.Pen $edge, 7
            $pen.LineJoin = 'Round'
            $g.DrawPath($pen, $arch)
            $pen.Dispose()
        }
    }

    $g.ResetClip()
    if (-not $small) {
        $rim = New-Gradient (New-Point 200 40) (New-Point 824 984) `
            @((New-Color 190 255 255 255), (New-Color 30 255 255 255), (New-Color 110 255 255 255)) @(0.0, 0.5, 1.0)
        $pen = New-Object System.Drawing.Pen $rim, 9
        $g.DrawPath($pen, (New-Squircle 512 512 ($half - 4.5)))
        $pen.Dispose()
    }
    $g.Dispose()
    , $bmp
}

# One frame as PNG bytes, drawn large and scaled down so that edges stay clean.
function New-Frame([int]$size) {
    $art = New-Art ([math]::Max(512, $size * 4)) $size
    $bmp = New-Object System.Drawing.Bitmap $size, $size, ([System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.InterpolationMode = 'HighQualityBicubic'
    $g.PixelOffsetMode = 'HighQuality'
    $g.CompositingQuality = 'HighQuality'
    $wrap = New-Object System.Drawing.Imaging.ImageAttributes
    $wrap.SetWrapMode('TileFlipXY')
    $area = New-Object System.Drawing.Rectangle 0, 0, $size, $size
    $g.DrawImage($art, $area, 0, 0, $art.Width, $art.Height, [System.Drawing.GraphicsUnit]::Pixel, $wrap)
    $g.Dispose(); $art.Dispose(); $wrap.Dispose()
    $stream = New-Object System.IO.MemoryStream
    $bmp.Save($stream, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
    , $stream.ToArray()
}

$sizes = 16, 20, 24, 32, 40, 48, 64, 128, 256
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
foreach ($f in $frames) { $w.Write([byte[]]$f) }
$w.Flush()
New-Item -ItemType Directory -Force (Split-Path $Out), (Split-Path $Picture) | Out-Null
[System.IO.File]::WriteAllBytes($Out, $ico.ToArray())
[System.IO.File]::WriteAllBytes($Picture, (New-Frame 512))
"wrote $Out ($($ico.Length) bytes, $($sizes.Count) sizes) and $Picture"
