#Requires -Version 7.0
# Called by tools/package.ps1 after the x64 static CRT build.
param(
    [Parameter(Mandatory)][ValidatePattern('^\d+\.\d+\.\d+$')][string]$Version,
    [Parameter(Mandatory)][string]$Payload,
    [string]$NsisPath,
    [ValidatePattern('^[a-f0-9]{32}$')][string]$TestId
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath "$PSScriptRoot/../..").Path
$Payload = (Resolve-Path -LiteralPath $Payload).Path
$build = (New-Item -ItemType Directory -Path (Join-Path $root 'target/installer-build') -Force).FullName
$out = (New-Item -ItemType Directory -Path (Join-Path $root 'target/release') -Force).FullName

if (!$NsisPath) {
    $NsisPath = (Get-Command makensis.exe -ErrorAction SilentlyContinue).Source
    if (!$NsisPath) {
        $NsisPath = @(
            "$build\nsis-3.13\Bin\makensis.exe",
            "$env:ProgramFiles\NSIS\makensis.exe",
            "${env:ProgramFiles(x86)}\NSIS\makensis.exe"
        ) | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1
    }
}
if (!$NsisPath) { throw 'Install NSIS 3 or supply -NsisPath pointing to makensis.exe.' }
$compiler = (Resolve-Path -LiteralPath $NsisPath).Path
if ((& $compiler /VERSION) -notmatch '^v3\.') { throw 'Expected NSIS 3.x' }
$art = Join-Path $build 'wizard.bmp'
& "$PSScriptRoot/artwork.ps1" -OutputFile $art
$files = @("$Payload/osufun.exe","$Payload/THIRD-PARTY-NOTICES.txt",
    "$root/README.md","$root/LICENSE","$root/NOTICE.md","$root/LICENSE-LUCIDE","$root/osuFun-$Version-使用说明.txt")
$size = (Get-Item -LiteralPath $files | Measure-Object -Property Length -Sum).Sum
$kilobytes = [math]::Ceiling($size/1KB) + 512
$flags = @('/V2','/WX','/NOCONFIG','/INPUTCHARSET','UTF8',"/DVERSION=$Version",
    "/DROOT=$root","/DPAYLOAD=$Payload","/DART=$art","/DSIZE_KB=$kilobytes")
if ($TestId) {
    $out = (Resolve-Path -LiteralPath (Join-Path $build $TestId)).Path
    $flags += @("/DTEST_ID=$TestId","/DTEST_ROOT=$out")
}
$outputFile = Join-Path $out "osufun-$Version-windows-x64-setup.exe"
& $compiler @flags "/DOUTPUT=$outputFile" "$PSScriptRoot/osufun.nsi"
if ($LASTEXITCODE -ne 0 -or !(Test-Path -LiteralPath $outputFile -PathType Leaf)) {
    throw 'NSIS compilation failed'
}
$info = (Get-Item -LiteralPath $outputFile).VersionInfo
if ($info.ProductVersion -ne $Version) { throw 'Incorrect installer version' }
Write-Output $outputFile
Get-FileHash -LiteralPath $outputFile -Algorithm SHA256 | Select-Object -ExpandProperty Hash
