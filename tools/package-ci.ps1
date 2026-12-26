#requires -Version 7.2
param([string]$MakeNsis = "${env:ProgramFiles(x86)}\NSIS\makensis.exe")
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$root = Split-Path -Parent $PSScriptRoot
$release = "$root/target/release"
$dist = "$root/dist"

if ((Get-Content -Raw "$root/Cargo.toml") -notmatch '(?m)^version = "(\d+\.\d+\.\d+)"') {
    throw 'Missing workspace version'
}
$version = $Matches[1]

# The client validates this digest again before unpacking the runtime.
$bundled = Get-Content -Raw "$root/crates/ssh/src/x11/bundled.rs"
if ($bundled -notmatch 'const HASH: &str = "([a-f0-9]{64})";' -or
    (Get-FileHash "$release/X11.tar").Hash -ne $Matches[1]) {
    throw 'X11.tar does not match the SHA-256 expected by the client'
}

$stage = (New-Item -ItemType Directory -Path "$root/target/stage-$([guid]::NewGuid())").FullName
New-Item -ItemType Directory -Path $dist -Force | Out-Null
$zip = "$dist/VeyShell-$version-portable-x64-unsigned.zip"
$setup = "$dist/VeyShell-$version-setup-x64-unsigned.exe"

try {
    Copy-Item -LiteralPath "$release/veyra.exe" -Destination "$stage/Veyra.exe"
    Copy-Item -LiteralPath "$root/LICENSE" -Destination "$stage/LICENSE.txt"
    Copy-Item -LiteralPath @(
        "$release/veyra-mcp.exe"
        "$release/X11.tar"
        "$root/tools/X11-NOTICES.txt"
        "$root/design/assets/FlagIcons-LICENSE.txt"
        "$root/design/assets/Manrope-LICENSE.txt"
        "$root/design/assets/MaterialSymbols-LICENSE.txt"
        "$root/design/assets/NerdFonts-LICENSE.txt"
    ) -Destination $stage

    & python "$PSScriptRoot/rust_notices.py" "$stage/Rust-NOTICES.txt"
    if ($LASTEXITCODE -ne 0) { throw 'Could not collect Rust dependency notices' }

    $guides = @(
        "$root/README.md"
        "$root/presets/Prompt.sh"
        "$root/tools/veyra-ffmpeg.sh"
        "$root/tools/veyra-watch.py"
    )
    Copy-Item -LiteralPath $guides -Destination $stage
    Compress-Archive -LiteralPath (Get-ChildItem -LiteralPath $stage -File).FullName -DestinationPath $zip -Force

    $manifest = @('Delete "$INSTDIR\LICENSE.txt"', 'Delete "$INSTDIR\Rust-NOTICES.txt"')
    foreach ($file in $guides) {
        $manifest += 'Delete "$INSTDIR\Guide\' + (Split-Path -Leaf $file) + '"'
    }
    Set-Content -LiteralPath "$stage/uninstall-files.nsh" -Value $manifest -Encoding utf8
    & $MakeNsis /V2 /INPUTCHARSET UTF8 "/DVERSION=$version" "/DSTAGE=$stage" "/DOUTPUT=$setup" "$PSScriptRoot/setup.nsi"
    if ($LASTEXITCODE -ne 0) { throw "NSIS exited with $LASTEXITCODE" }

    $checksums = foreach ($file in $zip, $setup, "$release/X11-sources.zip") {
        (Get-FileHash -LiteralPath $file).Hash.ToLowerInvariant() + '  ' + (Split-Path -Leaf $file)
    }
    Set-Content -LiteralPath "$dist/SHA256SUMS.txt" -Value $checksums -Encoding ascii
} finally {
    $stagePath = (Resolve-Path -LiteralPath $stage).Path
    if ((Split-Path -Parent $stagePath) -ne (Resolve-Path -LiteralPath "$root/target").Path) {
        throw 'Unexpected staging path'
    }
    Remove-Item -LiteralPath $stagePath -Recurse -Force
}
