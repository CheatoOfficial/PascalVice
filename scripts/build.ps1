<#
.SYNOPSIS
Builds PascalVice into dist\PascalVice, ready to play, and packs it as a zip.
.DESCRIPTION
Needs Rust (rustup fetches the right version by itself) and Visual Studio's C++ build tools with
the Windows SDK. AMD's and SDL's files are downloaded from their makers once, into runtimes\.
.PARAMETER Runtimes
A folder that has those files already.
.PARAMETER ProfileData
A merged LLVM profile of the engine. Without one the engine is a few percent slower.
#>
[CmdletBinding()]
param(
    [string]$Runtimes,
    [string]$ProfileData,
    # Skip engine\vodka-v2.exe, the x86-64-v2 engine vice.exe starts on a CPU without AVX2 (faster test builds).
    [switch]$NoAvx2Engine
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$root = Split-Path $PSScriptRoot
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "$root\target" }
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$env:USERPROFILE\.cargo" }
$version = [regex]::Match((Get-Content "$root\apps\vice\Cargo.toml" -Raw), '(?m)^version = "(.+)"').Groups[1].Value
$package = "$root\dist\PascalVice"
$engine = "$package\engine"

# --- Files of others: name in the package, SHA-256, where they come from -------------------------

$amd = 'https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/raw/7539ae8b6568ad29ed78a753404351daf3b5cca7/Kits/FidelityFX'
$sdl = 'https://github.com/libsdl-org/SDL/releases/download/release-3.4.20/SDL3-3.4.20-win32-x64.zip'
$xess = 'https://github.com/intel/xess/releases/download/v3.0.2/XeSS_SDK_3.0.2.zip'
# Python's own package without an installer, and the two libraries the translator for older CPUs needs.
$python = @(
    @('python-3.12.10-embed-amd64.zip', '4ACBED6DD1C744B0376E3B1CF57CE906F9DC9E95E68824584C8099A63025A3C3', 'https://www.python.org/ftp/python/3.12.10/python-3.12.10-embed-amd64.zip'),
    @('iced_x86-1.21.0-cp38-abi3-win_amd64.whl', '04E04A8CC49CA7D89448FB78E3BAB4AE364CF1FC888C996540A791C9999077C1', 'https://files.pythonhosted.org/packages/04/9e/ab21c70472b605bbcaca5a181cfda56b0750b061f4a946192888142ec37c/iced_x86-1.21.0-cp38-abi3-win_amd64.whl'),
    @('blake3-1.0.12-cp312-cp312-win_amd64.whl', '2601E1EA8994C3403DC0D249C08C02C1BDD28B1BA4F36CA61CE19AA64D203B7B', 'https://files.pythonhosted.org/packages/84/0f/0680ddecb9b8e7cb33a07430239ff430334e140992efc40c06192fd8741b/blake3-1.0.12-cp312-cp312-win_amd64.whl')
)
$files = @(
    @('SDL3.dll', '66844F10251CC1C10619ED5D8E4E3224F564900EE6D69BA87D63DE782ADDAE40', $sdl, 'SDL3.dll'),
    @('sdl3-license.txt', '1C040B8271B37E5076359F8FD54240E371114112924D2DF81EF87C7D6A1DFDFD', $sdl, 'LICENSE.txt'),
    @('fsr\amd_fidelityfx_loader_dx12.dll', 'E2191D3C0828BE45EB8AFFD4E3EC0378F2293ADC345B772A7170EDCF3B021ECB', "$amd/signedbin/amd_fidelityfx_loader_dx12.dll"),
    @('fsr\amd_fidelityfx_upscaler_dx12.dll', 'AAD4FCCCCB29084A655F9A4F9F613BD22C8C03FB4A0F8840148CC6543B4CCACE', "$amd/signedbin/amd_fidelityfx_upscaler_dx12.dll"),
    @('fsr\amd_fidelityfx_framegeneration_dx12.dll', 'E6843252F58B0341A0D80F6A20BC0D840643EE95BC48C22CAC08745344577BB6', "$amd/signedbin/amd_fidelityfx_framegeneration_dx12.dll"),
    @('fsr\LICENSE.md', '32357259B965D6A8001E9E508BA60EDA6034027C5923A7D226FFBAFF813C2BFB', "$amd/docs/license.md"),
    @('xess\libxess.dll', '251659DD84A3E84DE67C886A4186E01F3ECA49B00641906FE38BB6B807E5D5B7', $xess, 'bin\libxess.dll'),
    @('xess\libxess_fg.dll', 'EC5E0C65E075570C6EDE72618BB666D0BE0C2E10B2EA9762C0FE8CB8E375AB27', $xess, 'bin\libxess_fg.dll'),
    @('xess\libxell.dll', 'D2030DCD694FDA8F2EC7E044B13E6DB8F0B56D4BA9113A5EFAD334E3F3DED8C7', $xess, 'bin\libxell.dll'),
    @('xess\LICENSE.txt', '784BE42C39A4A4D03CF85D88E15E59D75828FCA773CE45B8DBFFFBD7EAF208DF', $xess, 'LICENSE.txt')
)

function Test-Sha256([string]$path, [string]$sha256) {
    (Test-Path -LiteralPath $path) -and (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -eq $sha256
}

function Get-Runtimes([string]$folder) {
    foreach ($file in $files + $python) {
        $name, $sha256, $url, $inZip = $file
        $path = "$folder\$name"
        if (Test-Sha256 $path $sha256) { continue }
        Write-Host "Downloading $name"
        New-Item -ItemType Directory -Force (Split-Path $path) | Out-Null
        if ($inZip) {
            $zip = "$folder\$(Split-Path $url -Leaf)"
            try {
                if (-not (Test-Path $zip)) { Invoke-WebRequest $url -OutFile $zip -UseBasicParsing }
                Expand-Archive $zip "$zip.files" -Force
            } catch {
                # Half a download would be in the way of the next try.
                Remove-Item $zip -ErrorAction SilentlyContinue
                throw
            }
            Copy-Item "$zip.files\$inZip" $path -Force
        } else {
            Invoke-WebRequest $url -OutFile $path -UseBasicParsing
        }
        if (-not (Test-Sha256 $path $sha256)) { throw "$name is not the file expected (SHA-256)" }
    }
}

# --- Build ---------------------------------------------------------------------------------------

function Invoke-Cargo([string]$name, [string[]]$flags) {
    # No folder names of this PC in the programs.
    $flags += "--remap-path-prefix=$root=src", "--remap-path-prefix=$cargoHome=cargo"
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1f
    try { cargo build --release --locked -p $name } finally { $env:CARGO_ENCODED_RUSTFLAGS = $null }
    if ($LASTEXITCODE) { throw "The build of $name failed." }
}

function Copy-To([string]$folder, [string[]]$from) {
    New-Item -ItemType Directory -Force $folder | Out-Null
    foreach ($path in $from) { Copy-Item $path $folder -Recurse -Force }
}

# The licences of the Rust libraries inside the two programs, each text once.
function Write-CrateLicences([string]$to) {
    $texts = [ordered]@{}
    # Without the workspace's own crates and those that only run during the build: their names have something in brackets.
    $crates = cargo tree --locked -p larp -p vice -e normal --prefix none -f '{p}|{l}|{r}' |
        ForEach-Object { $_ -replace ' \(\*\)$' } | Where-Object { $_ -and $_ -notmatch '^[^|]* \(' } | Sort-Object -Unique
    if ($LASTEXITCODE -or -not $crates) { throw 'cargo tree did not list the libraries.' }
    foreach ($crate in $crates) {
        $id, $licence, $source = $crate -split '\|'
        $name = "$($id -replace ' v', ' ') ($licence) $source"
        $folder = "$cargoHome\registry\src\*\$($id -replace ' v', '-')"
        $from = @(Get-ChildItem "$folder\*" -File | Where-Object Name -match '^(LICEN[CS]E|COPYING|NOTICE|UNLICENSE)') +
            @(Get-ChildItem "$folder\c_src\mimalloc\v3\LICENSE" -ErrorAction SilentlyContinue)
        $text = ($from | ForEach-Object { (Get-Content $_.FullName -Raw -Encoding UTF8).Trim() }) -join "`n`n"
        if (-not $text) {
            if ($id -notlike 'iced-x86 v*') { throw "$id has no licence file: add its text to third-party\notices.txt" }
            $text = 'The licence is in notices.txt.'
        }
        if (-not $texts.Contains($text)) { $texts[$text] = @() }
        $texts[$text] += $name
    }
    $parts = $texts.GetEnumerator() | ForEach-Object { ($_.Value -join "`n") + "`n`n" + $_.Key + "`n`n" + ('-' * 80) }
    [IO.File]::WriteAllText($to, ($parts -join "`n`n"))
}

Push-Location $root
try {
    if (-not $Runtimes) { $Runtimes = "$root\runtimes" }
    Get-Runtimes $Runtimes

    # Made again, so that no shader is packed whose source is gone.
    if (Test-Path "$root\target\shader-replace") { Remove-Item "$root\target\shader-replace" -Recurse -Force }
    $env:VODKA_BUILD_ID = "pascalvice-$version"
    $flags = @('-Ctarget-cpu=x86-64-v3')
    if ($ProfileData) { $flags += "-Cprofile-use=$(Resolve-Path $ProfileData)" }
    Invoke-Cargo larp $flags
    if (-not $NoAvx2Engine) {
        # The engine is built for x86-64-v3 (AVX2, FMA): on a CPU without them it stops at its
        # first such instruction. A second engine for x86-64-v2, in its own target folder.
        $v2 = @('-Ctarget-cpu=x86-64-v2')
        if ($ProfileData) { $v2 += "-Cprofile-use=$(Resolve-Path $ProfileData)" }
        $was = $env:CARGO_TARGET_DIR; $env:CARGO_TARGET_DIR = "$target-v2"
        try { Invoke-Cargo larp $v2 } finally { $env:CARGO_TARGET_DIR = $was }
        # A third engine for CPUs older than x86-64-v2 (Core 2 and the first AMD x86-64: SSE2 only).
        $v1 = @('-Ctarget-cpu=x86-64')
        if ($ProfileData) { $v1 += "-Cprofile-use=$(Resolve-Path $ProfileData)" }
        $was = $env:CARGO_TARGET_DIR; $env:CARGO_TARGET_DIR = "$target-v1"
        try { Invoke-Cargo larp $v1 } finally { $env:CARGO_TARGET_DIR = $was }
    }
    Invoke-Cargo vice @('-Ctarget-feature=+crt-static')

    # --- Pack ------------------------------------------------------------------------------------

    if (Test-Path $package) { Remove-Item $package -Recurse -Force }
    $mesh = "$root\third-party\meshemu"
    Copy-To $package "$target\release\PascalVice.exe", "$root\README.md", "$root\CHANGELOG.md", "$root\CREDITS.md", "$root\LICENSE", "$root\docs"
    Copy-To $package "$root\NOTICE.md", "$root\THIRD-PARTY-NOTICES.txt"
    # Translates the game's own code for CPUs without AVX2; the launcher runs it there, in its own Python.
    Copy-To "$package\tools\ivb" (Get-ChildItem "$root\tools\ivb" -File | ForEach-Object FullName)
    $own = "$package\tools\ivb\python"
    foreach ($file in $python) {
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        [IO.Compression.ZipFile]::ExtractToDirectory("$Runtimes\$($file[0])", $own)
    }
    # Only what the translator uses: no OpenSSL, no SQLite.
    foreach ($part in '_asyncio.pyd', '_bz2.pyd', '_decimal.pyd', '_elementtree.pyd', '_hashlib.pyd', '_lzma.pyd', '_msi.pyd', '_sqlite3.pyd',
        '_ssl.pyd', '_uuid.pyd', '_wmi.pyd', '_zoneinfo.pyd', 'libcrypto-3.dll', 'libssl-3.dll', 'sqlite3.dll', 'pyexpat.pyd', 'winsound.pyd',
        'unicodedata.pyd', 'pythonw.exe') { Remove-Item "$own\$part" }
    [IO.File]::WriteAllText("$own\python312._pth", "python312.zip`r`n.`r`n..`r`n")
    Copy-To $engine "$target\release\vodka.exe", "$mesh\bin\d3d12.dll", "$mesh\bin\meshemu", "$root\apps\larp\ambient-live.txt", "$Runtimes\SDL3.dll"
    if (-not $NoAvx2Engine) {
        Copy-Item "$target-v2\release\vodka.exe" "$engine\vodka-v2.exe" -Force -ErrorAction Stop
        Copy-Item "$target-v1\release\vodka.exe" "$engine\vodka-v1.exe" -Force -ErrorAction Stop
    }
    Copy-To "$engine\D3D12" "$root\third-party\agility\D3D12Core.dll"
    Copy-To "$engine\fsr" ($files | Where-Object { $_[0] -like 'fsr\*' } | ForEach-Object { "$Runtimes\$($_[0])" })
    Copy-To "$engine\xess" ($files | Where-Object { $_[0] -like 'xess\*' } | ForEach-Object { "$Runtimes\$($_[0])" })
    Copy-To "$engine\shader-replace" "$root\target\shader-replace\*"

    $licences = "$engine\licenses"
    Copy-To $licences "$Runtimes\sdl3-license.txt"
    foreach ($text in @{
            'agility.md' = 'third-party\agility\README.md'
            'archivo.txt' = 'crates\larp-overlay\assets\OFL.txt'
            'd3d12ma.txt' = 'crates\larp-gpu\d3d12ma\LICENSE.txt'
            'd3d12ma-notices.txt' = 'crates\larp-gpu\d3d12ma\NOTICES.txt'
            'libdeflate.txt' = 'third-party\libdeflate-1.27\COPYING'
            'meshemu.txt' = 'third-party\meshemu\LICENSE'
            'meshemu-notices.md' = 'third-party\meshemu\THIRD_PARTY_NOTICES.md'
            'nis.txt' = 'crates\larp-gpu\src\nis\LICENSE.txt'
            'notices.txt' = 'third-party\notices.txt'
            'opus.txt' = 'third-party\opus-1.5.2\COPYING'
            'ultrawide.txt' = 'crates\larp-ultrawide\LICENSE'
        }.GetEnumerator()) { Copy-Item "$root\$($text.Value)" "$licences\$($text.Key)" }
    Write-CrateLicences "$licences\rust-libraries.txt"

    $zip = "$root\dist\PascalVice-$version.zip"
    if (Test-Path $zip) { Remove-Item $zip }
    & "$env:SystemRoot\System32\tar.exe" -a -c -f $zip -C "$root\dist" PascalVice
    if ($LASTEXITCODE) { throw 'The zip could not be written.' }
    $sha256 = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLowerInvariant()
    [IO.File]::WriteAllText("$zip.sha256", "$sha256  $(Split-Path $zip -Leaf)`n")
    Write-Host "`n$zip  $([math]::Round((Get-Item $zip).Length / 1MB)) MB`nSHA-256 $sha256"
} finally {
    Pop-Location
}
