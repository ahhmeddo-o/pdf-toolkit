param(
    [Parameter(Mandatory = $true)]
    [string]$WixDir,
    [string]$AppExe = "dist\PDF-Toolkit-1.0.0\pdf-toolkit.exe",
    [string]$PdfiumDll = "dist\PDF-Toolkit-1.0.0\pdfium\pdfium.dll",
    [string]$Output = "dist\PDF-Toolkit-1.0.0-windows-x64.msi"
)

$ErrorActionPreference = "Stop"
$repo = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
Set-Location $repo

$candle = Join-Path $WixDir "candle.exe"
$light = Join-Path $WixDir "light.exe"
$uiExtension = Join-Path $WixDir "WixUIExtension.dll"
foreach ($tool in @($candle, $light, $uiExtension)) {
    if (-not (Test-Path $tool)) {
        throw "WiX tool not found: $tool"
    }
}

$objDir = Join-Path $env:TEMP "opencode\wix-obj"
New-Item -ItemType Directory -Force -Path $objDir | Out-Null
$wixObj = Join-Path $objDir "pdf-toolkit.wixobj"
$outPath = Join-Path $repo $Output
New-Item -ItemType Directory -Force -Path (Split-Path -Parent $outPath) | Out-Null
if (Test-Path $outPath) {
    Remove-Item $outPath -Force
}

& $candle -nologo -arch x64 `
    "-dAppExe=$AppExe" `
    "-dPdfiumDll=$PdfiumDll" `
    "-dReadme=packaging\README-windows.txt" `
    "-dLicense=LICENSE" `
    "-dThirdParty=THIRD_PARTY_LICENSES" `
    "-dIcon=icons\icon.ico" `
    "-dLicenseRtf=packaging\windows\LICENSE.rtf" `
    -o $wixObj `
    packaging\windows\pdf-toolkit.wxs
if ($LASTEXITCODE -ne 0) {
    throw "candle failed with exit code $LASTEXITCODE"
}

& $light -nologo -sice:ICE91 -ext $uiExtension -cultures:en-us -out $outPath $wixObj
if ($LASTEXITCODE -ne 0) {
    throw "light failed with exit code $LASTEXITCODE"
}

Get-Item $outPath | Select-Object FullName, Length
