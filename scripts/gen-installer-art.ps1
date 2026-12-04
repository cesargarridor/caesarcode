# Genera las imágenes del instalador (NSIS y WiX) con el icono de CaesarCode. Uso: powershell -File scripts/gen-installer-art.ps1
Add-Type -AssemblyName System.Drawing
$root = Split-Path -Parent $PSScriptRoot
$icon = [System.Drawing.Image]::FromFile((Join-Path $root 'src-tauri/icons/icon.png'))
$out = Join-Path $root 'src-tauri/installer'
$dark = [System.Drawing.ColorTranslator]::FromHtml('#1a0a10')
$mid = [System.Drawing.ColorTranslator]::FromHtml('#3a0f1c')
$gold = [System.Drawing.ColorTranslator]::FromHtml('#f5c542')

function New-Art($w, $h, $name, $iconSize, $iconX, $iconY, $title, $tx, $ty, $tsize) {
  $bmp = New-Object System.Drawing.Bitmap $w, $h, ([System.Drawing.Imaging.PixelFormat]::Format24bppRgb)
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.SmoothingMode = 'AntiAlias'; $g.InterpolationMode = 'NearestNeighbor'; $g.TextRenderingHint = 'AntiAlias'
  $rect = New-Object System.Drawing.Rectangle 0, 0, $w, $h
  $br = New-Object System.Drawing.Drawing2D.LinearGradientBrush $rect, $mid, $dark, 90
  $g.FillRectangle($br, $rect)
  $line = New-Object System.Drawing.Pen $gold, 2
  if ($w -gt $h) { $g.DrawLine($line, 0, $h - 1, $w, $h - 1) } else { $g.DrawLine($line, $w - 1, 0, $w - 1, $h) }
  $r = [int]($iconSize * 0.16)
  $d = 2 * $r
  $path = New-Object System.Drawing.Drawing2D.GraphicsPath
  $path.AddArc($iconX, $iconY, $d, $d, 180, 90)
  $path.AddArc($iconX + $iconSize - $d, $iconY, $d, $d, 270, 90)
  $path.AddArc($iconX + $iconSize - $d, $iconY + $iconSize - $d, $d, $d, 0, 90)
  $path.AddArc($iconX, $iconY + $iconSize - $d, $d, $d, 90, 90)
  $path.CloseFigure()
  $g.SetClip($path)
  $g.DrawImage($icon, $iconX, $iconY, $iconSize, $iconSize)
  $g.ResetClip()
  if ($title) {
    $font = New-Object System.Drawing.Font 'Segoe UI Semibold', $tsize, ([System.Drawing.FontStyle]::Regular), ([System.Drawing.GraphicsUnit]::Pixel)
    $g.DrawString($title, $font, (New-Object System.Drawing.SolidBrush $gold), $tx, $ty)
  }
  $g.Dispose()
  $bmp.Save((Join-Path $out $name), [System.Drawing.Imaging.ImageFormat]::Bmp)
  $bmp.Dispose()
}
# NSIS: cabecera 150x57 y barra lateral 164x314
New-Art 150 57 'nsis-header.bmp' 45 98 6 $null 0 0 0
New-Art 164 314 'nsis-sidebar.bmp' 120 22 40 'CaesarCode' 14 175 22
# WiX: banner 493x58 y diálogo 493x312
New-Art 493 58 'wix-banner.bmp' 46 440 6 'CaesarCode' 16 14 24
New-Art 493 312 'wix-dialog.bmp' 140 14 80 'CaesarCode' 14 232 24
$icon.Dispose()
