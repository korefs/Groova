param(
    [Parameter(Mandatory = $true)] [string] $Executable,
    [Parameter(Mandatory = $true)] [string] $Version,
    [string] $Output = 'Groova-Store-x64.msix'
)

$ErrorActionPreference = 'Stop'
if ($Version -notmatch '^(\d+)\.(\d+)\.(\d+)$') { throw 'Version must be major.minor.patch.' }
$major = [int]$Matches[1] + 1
$minor = [int]$Matches[2]
$patch = [int]$Matches[3]
if ($major -gt 65535 -or $minor -gt 65535 -or $patch -gt 65535) { throw 'Version component exceeds MSIX limits.' }
$packageVersion = "$major.$minor.$patch.0"
$exePath = (Resolve-Path $Executable).Path
$outputPath = [System.IO.Path]::GetFullPath($Output)
$makeappx = Get-Command makeappx.exe -ErrorAction SilentlyContinue
if (-not $makeappx) {
    $sdkBin = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits/10/bin'
    $candidate = Get-ChildItem -Path $sdkBin -Filter makeappx.exe -Recurse -ErrorAction SilentlyContinue |
        Where-Object { $_.Directory.Name -eq 'x64' } |
        Sort-Object { $_.Directory.Parent.Name -as [version] } -Descending | Select-Object -First 1
    if (-not $candidate) { throw 'makeappx.exe not found. Install the Windows SDK or add it to PATH.' }
    $makeappxPath = $candidate.FullName
} else {
    $makeappxPath = $makeappx.Source
}
$root = Join-Path ([System.IO.Path]::GetTempPath()) ("groova-msix-" + [guid]::NewGuid())
try {
    New-Item -ItemType Directory -Path (Join-Path $root 'Assets') -Force | Out-Null
    Copy-Item $exePath (Join-Path $root 'Groova.exe')
    [System.IO.File]::WriteAllText((Join-Path $root 'store-msix.txt'), 'Updates are managed by Microsoft Store.')
    $manifest = Get-Content -Raw (Join-Path $PSScriptRoot 'AppxManifest.xml.in')
    $manifest = $manifest.Replace('@PACKAGE_VERSION@', $packageVersion)
    [System.IO.File]::WriteAllText((Join-Path $root 'AppxManifest.xml'), $manifest, [System.Text.UTF8Encoding]::new($false))
    Add-Type -AssemblyName System.Drawing
    $source = [System.Drawing.Image]::FromFile((Resolve-Path (Join-Path $PSScriptRoot '../../assets/icon/icon.png')).Path)
    try {
        foreach ($asset in @(@('StoreLogo.png', 50), @('Square150x150Logo.png', 150), @('Square44x44Logo.png', 44))) {
            $bitmap = [System.Drawing.Bitmap]::new([int]$asset[1], [int]$asset[1])
            $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
            try {
                $graphics.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
                $graphics.DrawImage($source, 0, 0, [int]$asset[1], [int]$asset[1])
                $bitmap.Save((Join-Path $root "Assets/$($asset[0])"), [System.Drawing.Imaging.ImageFormat]::Png)
            } finally { $graphics.Dispose(); $bitmap.Dispose() }
        }
    } finally { $source.Dispose() }
    & $makeappxPath pack /d $root /p $outputPath /o
    if ($LASTEXITCODE -ne 0) { throw "MakeAppx failed with exit code $LASTEXITCODE." }
    Write-Host "Created $outputPath (package version $packageVersion)."
} finally {
    if (Test-Path $root) { Remove-Item -Recurse -Force $root }
}
