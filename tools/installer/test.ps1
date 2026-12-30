#Requires -Version 7.0
# Exercise the same NSIS logic in a disposable directory and a unique HKCU
# test key. Never point a silent test at the production setup or shell folders.
param([string]$NsisPath)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath "$PSScriptRoot/../..").Path
$build = (Resolve-Path -LiteralPath "$root/target/installer-build").Path
$payload = (Resolve-Path -LiteralPath "$root/target/x86_64-pc-windows-msvc/release").Path
$version = (Select-String -LiteralPath "$root/Cargo.toml" -Pattern '^version = "(\d+\.\d+\.\d+)"$').Matches[0].Groups[1].Value
$id = [guid]::NewGuid().ToString('N')
$test = Join-Path $build $id
$key = "HKCU:\Software\osuFunSetupTest-$id"
if ((Test-Path -LiteralPath $test) -or (Test-Path -LiteralPath $key)) { throw 'Test location already exists' }
$installed = Join-Path $test 'Application'
$program = Join-Path $installed 'osufun.exe'
$uninstall = Join-Path $installed 'Uninstall.exe'
$setup = Join-Path $test "osufun-$version-windows-x64-setup.exe"
$desktop = Join-Path $test 'Desktop\osu!fun.lnk'
$menu = Join-Path $test 'Start\osu!fun.lnk'
$personal = Join-Path $installed 'my download.osz'
$foreign = Join-Path $test '已存在的文件夹'
$marker = Join-Path $foreign 'keep.txt'
$info = "$key\Uninstall"
$run = "$key\Run"
function Invoke-SetupTestCase([string]$File, [int]$Expected, [string]$Arguments='/S') {
    if ($File -notin @($setup, $uninstall) -or !(Test-Path -LiteralPath $File -PathType Leaf)) {
        throw 'Missing test executable'
    }
    $p = Start-Process -FilePath $File -ArgumentList $Arguments -WorkingDirectory $test -PassThru -Wait -WindowStyle Hidden
    if ($p.ExitCode -ne $Expected) { throw "Unexpected exit $($p.ExitCode), expected $Expected for $Arguments" }
}
function Assert-InstalledFiles {
    $entry = Get-ItemProperty -LiteralPath $info
    if ($entry.InstallLocation -ne $installed -or $entry.DisplayVersion -ne $version -or
        $entry.UninstallString -ne ('"' + $uninstall + '"')) { throw 'Incorrect uninstall record' }
    foreach ($name in 'osufun.exe','THIRD-PARTY-NOTICES.txt') {
        if ((Get-FileHash -LiteralPath "$installed/$name").Hash -ne (Get-FileHash -LiteralPath "$payload/$name").Hash) {
            throw "Payload mismatch for $name"
        }
    }
    foreach ($name in 'LICENSE','NOTICE.md','LICENSE-LUCIDE','README.md') {
        if ((Get-FileHash -LiteralPath "$installed/$name").Hash -ne (Get-FileHash -LiteralPath "$root/$name").Hash) {
            throw "Documentation mismatch for $name"
        }
    }
    foreach ($file in $uninstall,"$installed/使用说明.txt","$installed/LICENSE-NSIS.txt") {
        if (!(Test-Path -LiteralPath $file -PathType Leaf)) { throw "Missing $file" }
    }
    $shell = New-Object -ComObject WScript.Shell
    foreach ($link in $desktop, $menu) {
        if (!(Test-Path -LiteralPath $link) -or $shell.CreateShortcut($link).TargetPath -ne $program) {
            throw "Shortcut mismatch for $link"
        }
    }
}

try {
    New-Item -Path "$test/Start","$test/Desktop",$foreign -ItemType Directory -Force | Out-Null
    [IO.File]::WriteAllText($marker,'untouched')
    & "$PSScriptRoot/build.ps1" -Payload $payload -Version $version -NsisPath $NsisPath -TestId $id
    Invoke-SetupTestCase $setup 3 "/S /D=$foreign"
    if ((Get-ChildItem -LiteralPath $foreign -Force).Count -ne 1 -or [IO.File]::ReadAllText($marker) -ne 'untouched') {
        throw 'Installer touched another folder'
    }
    Write-Output 'PASS nonempty directory refused'
    Invoke-SetupTestCase $setup 0
    Assert-InstalledFiles
    Write-Output 'PASS fresh install, uninstaller registration, shortcuts and payload integrity'
    [IO.File]::WriteAllText($personal,'user file')
    Set-ItemProperty -LiteralPath $info -Name DisplayVersion -Value '999.0.0'
    Invoke-SetupTestCase $setup 5
    if ((Get-ItemProperty -LiteralPath $info).DisplayVersion -ne '999.0.0') { throw 'Downgrade was not blocked' }
    Set-ItemProperty -LiteralPath $info -Name DisplayVersion -Value '0.6.0'
    $lock = [IO.File]::Open($program, 'Open', 'Read', 'None')
    try { Invoke-SetupTestCase $setup 2 } finally { $lock.Dispose() }
    Write-Output 'PASS downgrade and busy executable refused'
    [IO.File]::WriteAllText("$installed/README.md",'old readme')
    [IO.File]::WriteAllText("$installed/LICENSE",'old license')
    Remove-Item -LiteralPath "$installed/NOTICE.md"
    Invoke-SetupTestCase $setup 0
    Assert-InstalledFiles
    Invoke-SetupTestCase $setup 0
    Assert-InstalledFiles
    Write-Output 'PASS upgrade and same-version reinstall'
    New-Item -Path $run -Force | Out-Null
    Set-ItemProperty -LiteralPath $run -Name osuFun -Value '"other copy"'
    Invoke-SetupTestCase $uninstall 0
    if ((Test-Path -LiteralPath $info) -or (Test-Path -LiteralPath $desktop) -or (Test-Path -LiteralPath $menu) -or
        (Get-ChildItem -LiteralPath $installed -Force).Count -ne 1 -or [IO.File]::ReadAllText($personal) -ne 'user file' -or
        (Get-ItemProperty -LiteralPath $run).osuFun -ne '"other copy"') { throw 'Unexpected uninstall result' }
    Write-Output 'PASS uninstaller removed only owned files and preserved unrelated login preference'
    Remove-Item -LiteralPath $personal
    Invoke-SetupTestCase $setup 0
    Set-ItemProperty -LiteralPath $run -Name osuFun -Value ('"' + $program + '"')
    Invoke-SetupTestCase $uninstall 0
    if ((Test-Path -LiteralPath $installed) -or (Get-ItemProperty -LiteralPath $run).osuFun) { throw 'Uninstall left stale entries' }
    Write-Output 'PASS clean uninstall and removal of own login preference'
} finally {
    foreach ($rk in @($info,$run,$key)) {
        if ($rk.StartsWith("HKCU:\Software\osuFunSetupTest-$id") -and (Test-Path -LiteralPath $rk)) {
            Remove-Item -LiteralPath $rk -ErrorAction Continue
        }
    }
    if (Test-Path -LiteralPath $test) {
        $verified = (Resolve-Path -LiteralPath $test).Path
        if ($verified -ne (Join-Path $build $id) -or $id -notmatch '^[0-9a-f]{32}$' -or
            (Get-Item -LiteralPath $verified).Attributes.HasFlag([IO.FileAttributes]::ReparsePoint)) {
            throw 'Unexpected cleanup path'
        }
        Remove-Item -LiteralPath $verified -Recurse -Force
    }
}
