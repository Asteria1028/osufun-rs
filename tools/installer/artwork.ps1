# Draw the setup wizard sidebar with the same palette and rhythm bars as the app.
using namespace System.Drawing
using namespace System.Drawing.Drawing2D
param([Parameter(Mandatory)][string]$OutputFile)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing.Common
$bmp = [Bitmap]::new(492,942,[Imaging.PixelFormat]::Format24bppRgb)
$g = [Graphics]::FromImage($bmp)
$bg = [LinearGradientBrush]::new([Rectangle]::new(0,0,164,314),
    [Color]::FromArgb(66,34,62), [Color]::FromArgb(26,24,47), [single]65)
$accent = [SolidBrush]::new([Color]::FromArgb(255,115,166))
$ring = [Pen]::new([Color]::FromArgb(34,255,155,205), [single]0.8)
$logoFont = [Font]::new('Segoe UI', 24, [FontStyle]::Bold, [GraphicsUnit]::Pixel)
try {
    $g.ScaleTransform(3,3)
    $g.SmoothingMode = [SmoothingMode]::AntiAlias
    $g.TextRenderingHint = [Text.TextRenderingHint]::AntiAliasGridFit
    $g.FillRectangle($bg,-1,-1,166,316)
    foreach ($radius in 50,68,88,111,136,164,194) {
        $g.DrawEllipse($ring, 82-$radius, 116-$radius, $radius*2, $radius*2)
    }
    $g.FillEllipse($accent,48,82,68,68)
    $g.DrawEllipse([Pens]::White,51,85,62,62)
    $pen = [Pen]::new([Color]::White, [single]5.5)
    $pen.StartCap = $pen.EndCap = [LineCap]::Round
    try {
        $heights = @(6,13,18,10)
        for ($i=0;$i -lt 4;$i++) {
            $g.DrawLine($pen,67+10*$i,116-$heights[$i],67+10*$i,116+$heights[$i])
        }
    } finally { $pen.Dispose() }
    $g.DrawString('osu!', $logoFont, [Brushes]::White, 35, 161)
    $g.DrawString('fun', $logoFont, $accent, 83, 161)
    $wave = [Pen]::new($accent, [single]2.5)
    $wave.StartCap = $wave.EndCap = [LineCap]::Round
    try {
        for ($i=0;$i -lt 34;$i++) {
            $h = [single](2 + 6 * (1 + [Math]::Sin($i*0.45)) + 5 * [Math]::Sin($i*1.1))
            $g.DrawLine($wave, 5*$i, 264-$h, 5*$i, 264+$h)
        }
    } finally { $wave.Dispose() }
    $bmp.Save($OutputFile,[Imaging.ImageFormat]::Bmp)
} finally {
    $ring.Dispose()
    $logoFont.Dispose()
    $accent.Dispose()
    $bg.Dispose()
    $g.Dispose()
    $bmp.Dispose()
}
