#Requires -Version 7.0
# Build the portable ZIP or a per-user installer from an explicit file list.
param([switch]$Installer, [switch]$AlsoZip, [string]$NsisPath)
$ErrorActionPreference = 'Stop'
Push-Location -LiteralPath (Split-Path -Parent $PSScriptRoot)
$originalFlags = $env:CARGO_ENCODED_RUSTFLAGS
try {
    # Apply remaps to dependencies too. Cargo's encoded form preserves spaces
    # in the user's home and checkout paths.
    $buildFlags = @()
    if ($originalFlags) { $buildFlags += $originalFlags.Split([char]31) }
    elseif ($env:RUSTFLAGS) { $buildFlags += $env:RUSTFLAGS.Split(' ', [StringSplitOptions]::RemoveEmptyEntries) }
    foreach ($prefix in @($env:USERPROFILE, $env:CARGO_HOME, $env:RUSTUP_HOME, $PWD.Path)) {
        if (!$prefix) { continue }
        $buildFlags += "--remap-path-prefix=$prefix=/build"
        $buildFlags += "--remap-path-prefix=$($prefix.Replace('\','/'))=/build"
    }
    $platform = 'x86_64-pc-windows-msvc'
    $targetArgs = @()
    $buildDir = 'target/release'
    if ($Installer) {
        # Restrict the static CRT to the target. Proc macros run on the host.
        $buildFlags += '-Ctarget-feature=+crt-static'
        $targetArgs = @('--target', $platform)
        $buildDir = "target/$platform/release"
    }
    $env:CARGO_ENCODED_RUSTFLAGS = $buildFlags -join [char]31
    cargo build --locked --release @targetArgs
    if ($LASTEXITCODE -ne 0) { throw 'Release build failed' }
    $meta = cargo metadata --locked --format-version 1 --filter-platform $platform | ConvertFrom-Json -AsHashtable
    if ($LASTEXITCODE -ne 0) { throw 'Cargo metadata failed' }
    $packages = @{}
    foreach ($pkg in $meta.packages) {
        $packages["$($pkg.name) v$($pkg.version)"] = $pkg
        if ($pkg.id -eq $meta.resolve.root) {
            if ($pkg.license_file -ne 'LICENSE' -or $pkg.license) { throw 'Expected license-file = "LICENSE"' }
            $version = $pkg.version
        }
    }
    $common = @{}
    foreach ($pkg in $meta.packages) { $common[$pkg.name] = Split-Path -LiteralPath $pkg.manifest_path }
    $tree = cargo tree --locked --target $platform --edges normal --prefix none --format '{p}'
    if ($LASTEXITCODE -ne 0) { throw 'Cannot list dependencies' }
    $dependencies = $tree | ForEach-Object { $_ -replace ' \(\*\)$','' -replace ' \(proc-macro\)$','' } | Sort-Object -Unique
    $text = [Text.StringBuilder]::new()
    $licenses = [Collections.Generic.Dictionary[string,int]]::new([StringComparer]::Ordinal)
    [void]$text.AppendLine("osu!fun $version — Windows x64")
    [void]$text.AppendLine('Project terms: LICENSE. Third-party components retain their own terms. See NOTICE.md and LICENSE-LUCIDE.')
    [void]$text.AppendLine('For each package, including MPL-2.0 components, the versioned link provides its corresponding source archive.')
    [void]$text.AppendLine('Numbers reference shared notices at the end. Package metadata and source archives provide additional notices.')
    $count = 0
    foreach ($line in $dependencies) {
        if ($line.StartsWith('osufun v')) { continue }
        $pkg = $packages[$line]
        if (!$pkg -or !$pkg.source.StartsWith('registry+')) { throw "Unexpected dependency $line" }
        $folder = Split-Path -LiteralPath $pkg.manifest_path
        $files = @([IO.Directory]::EnumerateFiles($folder) | Where-Object {
            [IO.Path]::GetFileName($_) -match '^(LICENSE|LICENCE|COPYING|NOTICE|COPYRIGHT|UNLICENSE)(?:[. _-]|$)'
        } | Sort-Object)
        $contents = foreach ($file in $files) { [IO.File]::ReadAllText($file).Trim() }
        if (!$contents) {
            # The pinned crate may lack the upstream workspace's license file.
            $extra = Join-Path $PSScriptRoot "ci/licenses/$($pkg.name)-$($pkg.version).txt"
            if (Test-Path -LiteralPath $extra -PathType Leaf) {
                $contents = [IO.File]::ReadAllText($extra).Trim()
            } elseif ($pkg.license -in 'Apache-2.0','MIT OR Apache-2.0','MIT/Apache-2.0') {
                $dir = $common['anyhow']
                $contents = [IO.File]::ReadAllText((Join-Path $dir 'LICENSE-APACHE')).Trim()
            } elseif ($pkg.license -eq 'MPL-2.0') {
                $dir = $common['option-ext']
                $contents = [IO.File]::ReadAllText((Join-Path $dir 'LICENSE.txt')).Trim()
            } elseif ($pkg.name -in 'rust-i18n-support','rust-i18n-macro') {
                $dir = $common['rust-i18n']
                $contents = [IO.File]::ReadAllText((Join-Path $dir 'LICENSE')).Trim()
            } else { throw "Check license for $line" }
        }
        if (!$contents) { throw "No license contents for $line" }
        $numbers = foreach ($body in $contents) {
            if (!$licenses.ContainsKey($body)) { $licenses[$body] = $licenses.Count + 1 }
            $licenses[$body]
        }
        [void]$text.AppendLine()
        [void]$text.AppendLine("$line    $($pkg.license)    [$($numbers -join ', ')]")
        [void]$text.AppendLine("https://crates.io/api/v1/crates/$($pkg.name)/$($pkg.version)/download")
        if (!$files) {
            $names = ($pkg.authors -join ', ') -replace '\s*<[^>]*>',''
            [void]$text.AppendLine("Upstream    $($pkg.repository)    $names")
        }
        $count++
    }
    foreach ($entry in ($licenses.GetEnumerator() | Sort-Object Value)) {
        [void]$text.AppendLine()
        [void]$text.AppendLine("============== [$($entry.Value)] ==============")
        [void]$text.AppendLine($entry.Key)
    }
    foreach ($font in @('Quicksand-OFL.txt', 'Ubuntu-UFL.txt')) {
        [void]$text.AppendLine()
        [void]$text.AppendLine([IO.File]::ReadAllText((Join-Path $PWD "assets/fonts/$font")))
    }
    $release = (Resolve-Path -LiteralPath $buildDir).Path
    $notices = Join-Path $release 'THIRD-PARTY-NOTICES.txt'
    [IO.File]::WriteAllText($notices,$text.ToString(),[Text.UTF8Encoding]::new($true))
    $bundle = Join-Path $release "osufun-$version-windows-x64.zip"
    $exe = Join-Path $release 'osufun.exe'
    if ($Installer) {
        & "$PSScriptRoot/installer/build.ps1" -Version $version -Payload $release -NsisPath $NsisPath
        if (!$AlsoZip) { return }
        # CI ships the same static-CRT executable in both Windows packages.
        $bundle = Join-Path $PWD.Path "target/release/osufun-$version-windows-x64.zip"
    }
    $include = @($exe, 'README.md', "osuFun-$version-使用说明.txt", 'LICENSE', 'NOTICE.md', 'LICENSE-LUCIDE', $notices)
    Compress-Archive -LiteralPath $include -DestinationPath $bundle -CompressionLevel Optimal -Force
    $zip = [IO.Compression.ZipFile]::OpenRead($bundle)
    try {
        if ($zip.Entries.Count -ne $include.Count) { throw 'Unexpected ZIP contents' }
        foreach ($file in $include) {
            $stream = $zip.GetEntry([IO.Path]::GetFileName($file)).Open()
            try {
                if ((Get-FileHash -InputStream $stream).Hash -ne (Get-FileHash -LiteralPath $file).Hash) {
                    throw "ZIP verification failed for $file"
                }
            } finally { $stream.Dispose() }
        }
    } finally { $zip.Dispose() }
    Write-Output "Verified $($include.Count) files and collected notices for $count crates."
    Write-Output $bundle
    Get-FileHash -LiteralPath $bundle -Algorithm SHA256 | Select-Object -ExpandProperty Hash
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $originalFlags
    Pop-Location
}
