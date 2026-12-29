# Convert the supplied square RGBA master to the GPUI header and Windows icon group.
# All sizes come directly from the same source, including fractional desktop scales.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$assets = Join-Path $PSScriptRoot '..\assets'
$source = [Drawing.Bitmap]::new((Join-Path $assets 'JACK.png'))
$sizes = 16,20,24,28,32,36,40,44,48,56,60,64,72,80,96,128,256
$frames = [ordered]@{}
try {
    if ($source.Width -ne $source.Height -or $source.Width -lt 256) {
        throw 'Expected a square PNG at least 256 pixels wide'
    }
    foreach ($size in $sizes) {
        $bitmap = [Drawing.Bitmap]::new($size, $size, [Drawing.Imaging.PixelFormat]::Format32bppArgb)
        $surface = [Drawing.Graphics]::FromImage($bitmap)
        $stream = [IO.MemoryStream]::new()
        try {
            $surface.CompositingMode = [Drawing.Drawing2D.CompositingMode]::SourceCopy
            $surface.InterpolationMode = [Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
            $surface.PixelOffsetMode = [Drawing.Drawing2D.PixelOffsetMode]::HighQuality
            $surface.DrawImage($source, [Drawing.Rectangle]::new(0,0,$size,$size),
                0,0,$source.Width,$source.Height,[Drawing.GraphicsUnit]::Pixel)
            $bitmap.Save($stream, [Drawing.Imaging.ImageFormat]::Png)
            $frames.Add("$size", $stream.ToArray())
        } finally {
            $stream.Dispose()
            $surface.Dispose()
            $bitmap.Dispose()
        }
    }
} finally {
    $source.Dispose()
}

$output = [IO.MemoryStream]::new()
$writer = [IO.BinaryWriter]::new($output)
try {
    $writer.Write([uint16]0)
    $writer.Write([uint16]1)
    $writer.Write([uint16]$sizes.Count)
    $offset = 6 + 16 * $sizes.Count
    foreach ($size in $sizes) {
        $side = [byte]($size % 256)
        $writer.Write([byte[]]@($side,$side,0,0))
        $writer.Write([uint16]1)
        $writer.Write([uint16]32)
        $writer.Write([uint32]$frames["$size"].Length)
        $writer.Write([uint32]$offset)
        $offset += $frames["$size"].Length
    }
    foreach ($frame in $frames.Values) { $writer.Write([byte[]]$frame) }
    [IO.File]::WriteAllBytes((Join-Path $assets 'icon.ico'), $output.ToArray())
    [IO.File]::WriteAllBytes((Join-Path $assets 'logo.png'), $frames['256'])
} finally {
    $writer.Dispose()
    $output.Dispose()
}
