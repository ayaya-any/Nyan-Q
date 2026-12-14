#requires -Version 5.1
<#
.SYNOPSIS
    Builds, tests and packages Nyan-Q (Rust + GPUI Kit) for Windows x64.

.EXAMPLE
    .\scripts\package.ps1

.EXAMPLE
    .\scripts\package.ps1 -Installer
#>
[CmdletBinding()]
param(
    [string]$TargetDir = "",
    [ValidatePattern('^[a-zA-Z0-9_-]+$')]
    [string]$OutputSubdirectory,
    [switch]$SkipTests,
    [switch]$SkipInstallerVerify,
    [switch]$Installer
)

$ErrorActionPreference = "Stop"

$Root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$DistRoot = Join-Path $Root "dist"
if ($OutputSubdirectory) {
    $DistRoot = Join-Path $DistRoot $OutputSubdirectory
}
$OutDir = Join-Path $DistRoot "Nyan-Q"

$cargoToml = Get-Content -LiteralPath (Join-Path $Root "Cargo.toml") -Raw
if ($cargoToml -notmatch '(?m)^version\s*=\s*"([0-9]+\.[0-9]+\.[0-9]+)"') {
    throw "Could not determine workspace version from Cargo.toml."
}
$Version = $Matches[1]
$ZipPath = Join-Path $DistRoot "Nyan-Q-$Version-win64.zip"

$cargo = Get-Command cargo.exe -ErrorAction SilentlyContinue
if (-not $cargo) {
    throw "cargo.exe not found. Install the Rust toolchain (MSVC x86_64)."
}

if ([string]::IsNullOrWhiteSpace($TargetDir)) {
    if ($env:CARGO_TARGET_DIR) {
        $TargetDir = $env:CARGO_TARGET_DIR
    } else {
        $TargetDir = Join-Path $Root "target"
    }
}
$TargetDir = [System.IO.Path]::GetFullPath($TargetDir)
$env:CARGO_TARGET_DIR = $TargetDir

& (Join-Path $PSScriptRoot "fetch-deps.ps1") -Installer:$Installer

function Build-NyanSetup {
    # Run in the source directory so Cargo picks up Nyan Setup's static CRT config.
    $setupTarget = Join-Path $TargetDir "nyan-setup"
    Push-Location (Join-Path $Root "tools\nyan-setup\source\nyan-setup")
    try {
        if (-not $SkipTests) {
            & cargo test --locked --target-dir $setupTarget nyanq_registration_tests -- --test-threads=1
            if ($LASTEXITCODE -ne 0) { throw "Nyan-Q installer registration tests failed." }
        }
        & cargo build --locked --release --target-dir $setupTarget
        if ($LASTEXITCODE -ne 0) { throw "Failed to build Nyan Setup." }
    } finally {
        Pop-Location
    }
}

Push-Location $Root
try {
    if (-not $SkipTests) {
        Write-Host ""
        Write-Host "== Nyan-Q / format ==" -ForegroundColor Cyan
        & cargo fmt --all -- --check
        if ($LASTEXITCODE -ne 0) { throw "Cargo formatting check failed." }

        Write-Host ""
        Write-Host "== Nyan-Q / clippy ==" -ForegroundColor Cyan
        & cargo clippy --workspace --all-targets --locked -- -D warnings
        if ($LASTEXITCODE -ne 0) { throw "Cargo Clippy failed." }

        Write-Host ""
        Write-Host "== Nyan-Q / test ==" -ForegroundColor Cyan
        & cargo test --workspace --locked
        if ($LASTEXITCODE -ne 0) { throw "Cargo workspace tests failed." }
    }

    Write-Host ""
    Write-Host "== Nyan-Q / build (release) ==" -ForegroundColor Cyan
    & cargo build --release --workspace --locked
    if ($LASTEXITCODE -ne 0) { throw "Cargo release build failed." }
}
finally {
    Pop-Location
}

$ReleaseDir = Join-Path $TargetDir "release"
$BuildApp = Join-Path $ReleaseDir "Nyan-Q.exe"
$BuildService = Join-Path $ReleaseDir "nyanq-service.exe"
$BuildMigrate = Join-Path $ReleaseDir "nyanq-migrate.exe"
if (-not (Test-Path -LiteralPath $BuildApp)) { throw "Build output not found: $BuildApp" }
if (-not (Test-Path -LiteralPath $BuildService)) { throw "Build output not found: $BuildService" }
if (-not (Test-Path -LiteralPath $BuildMigrate)) { throw "Build output not found: $BuildMigrate" }

Write-Host ""
Write-Host "== Nyan-Q / package ==" -ForegroundColor Cyan
if (-not $OutDir.StartsWith($DistRoot + [System.IO.Path]::DirectorySeparatorChar,
        [System.StringComparison]::OrdinalIgnoreCase)) {
    throw "Refusing to clean an unexpected path: $OutDir"
}
if (Test-Path -LiteralPath $OutDir) { Remove-Item -LiteralPath $OutDir -Recurse -Force }
New-Item -ItemType Directory -Path $OutDir -Force | Out-Null

Copy-Item -LiteralPath $BuildApp -Destination (Join-Path $OutDir "Nyan-Q.exe") -Force
Copy-Item -LiteralPath $BuildService -Destination (Join-Path $OutDir "nyanq-service.exe") -Force
Copy-Item -LiteralPath $BuildMigrate -Destination (Join-Path $OutDir "nyanq-migrate.exe") -Force
Copy-Item -LiteralPath (Join-Path $Root "third_party\mihomo\mihomo.exe") -Destination $OutDir -Force
Copy-Item -LiteralPath (Join-Path $Root "third_party\mihomo\wintun.dll") -Destination $OutDir -Force
Copy-Item -LiteralPath (Join-Path $Root "README.md") -Destination $OutDir -Force
Copy-Item -LiteralPath (Join-Path $Root "THIRD_PARTY_NOTICES.md") -Destination $OutDir -Force
Copy-Item -LiteralPath (Join-Path $Root "LICENSE") -Destination $OutDir -Force
Copy-Item -LiteralPath (Join-Path $Root "licenses") -Destination $OutDir -Recurse -Force
if (Test-Path -LiteralPath (Join-Path $Root "docs")) {
    Copy-Item -LiteralPath (Join-Path $Root "docs") -Destination $OutDir -Recurse -Force
}
if (Test-Path -LiteralPath (Join-Path $Root "examples")) {
    Copy-Item -LiteralPath (Join-Path $Root "examples") -Destination $OutDir -Recurse -Force
}

Write-Host "Running packaged headless smoke-test..." -ForegroundColor DarkGray
$smokeProcess = Start-Process -FilePath (Join-Path $OutDir "Nyan-Q.exe") `
    -ArgumentList @("--smoke-test") `
    -WorkingDirectory $OutDir `
    -NoNewWindow -Wait -PassThru
if ($smokeProcess.ExitCode -ne 0) {
    throw "Packaged executable failed --smoke-test (exit $($smokeProcess.ExitCode))."
}

if (Test-Path -LiteralPath $ZipPath) { Remove-Item -LiteralPath $ZipPath -Force }
Compress-Archive -Path $OutDir -DestinationPath $ZipPath -CompressionLevel Optimal

$sizeMb = [math]::Round((Get-Item -LiteralPath $ZipPath).Length / 1MB, 1)
Write-Host ""
Write-Host "Package ready:" -ForegroundColor Green
Write-Host "  $OutDir"
Write-Host "  $ZipPath ($sizeMb MB)"

if ($Installer) {
    Write-Host ""
    Write-Host "== Nyan-Q / installer ==" -ForegroundColor Cyan
    Build-NyanSetup
    $NyanSetup = Join-Path $TargetDir "nyan-setup\release\nyan-setup.exe"
    $VCRedist = Join-Path $Root "third_party\vcredist\vc_redist.x64.exe"
    if (-not (Test-Path -LiteralPath $VCRedist)) {
        throw "VC++ redistributable not found: $VCRedist"
    }

    $SetupPath = Join-Path $DistRoot "Nyan-Q-$Version-win64-setup.exe"
    $SetupPayload = Join-Path $DistRoot "Nyan-Q-setup-payload"
    $SetupConfig = Join-Path $DistRoot "Nyan-Q-$Version-package.json"
    $Icon = Join-Path $Root "resources\icons\app.ico"
    if (-not $SetupPayload.StartsWith($DistRoot + [System.IO.Path]::DirectorySeparatorChar,
            [System.StringComparison]::OrdinalIgnoreCase)) {
        throw "Refusing to clean an unexpected path: $SetupPayload"
    }
    foreach ($path in @($SetupPayload, $SetupPath, $SetupConfig)) {
        if (Test-Path -LiteralPath $path) {
            Remove-Item -LiteralPath $path -Recurse -Force
        }
    }

    Copy-Item -LiteralPath $OutDir -Destination $SetupPayload -Recurse -Force
    $runtimeDocs = Join-Path $SetupPayload "docs"
    if (Test-Path -LiteralPath $runtimeDocs) {
        Remove-Item -LiteralPath $runtimeDocs -Recurse -Force
    }
    Get-ChildItem -LiteralPath $SetupPayload -Recurse -File |
        Where-Object { $_.Name -like '*.log' -or $_.Name -like '*.pdb' } |
        Remove-Item -Force -ErrorAction SilentlyContinue

    $licenseText = Get-Content -LiteralPath (Join-Path $Root "LICENSE") -Raw
    $package = [ordered]@{
        app_id = "com.nyan-q.app"
        app_name = "Nyan-Q"
        app_version = $Version
        publisher = "Nyan-Q contributors"
        main_exe = "Nyan-Q.exe"
        default_install_dir = "%LOCALAPPDATA%\Programs\Nyan-Q"
        source_dir = $SetupPayload
        output_exe = $SetupPath
        installer_icon = $Icon
        compression_level = 7
        create_desktop_shortcut = $false
        create_start_menu_shortcut = $true
        register_uninstaller = $true
        auto_launch_after_install = $true
        process_conflict_policy = "prompt_user"
        services = @("NyanQHelperService")
        license_text = $licenseText
        prerequisites = @(
            [ordered]@{
                name = "Microsoft VC++ 2015-2022 运行库 (x64)"
                enabled = $true
                condition = [ordered]@{
                    kind = "file"
                    path = "%SystemRoot%\System32\vcruntime140.dll"
                    operator = "greater_or_equal"
                    expected_version = "14.44.35211.0"
                }
                action = [ordered]@{
                    kind = "run_bundled_exe"
                    source_file = $VCRedist
                    bundled_rel_path = ""
                    args = "/install /quiet /norestart"
                    elevate = $true
                    wait = $true
                    success_exit_codes = @(0, 1638, 3010)
                }
            },
            [ordered]@{
                name = "迁移 Nyan-Q 0.2.x 配置与数据"
                enabled = $true
                condition = [ordered]@{
                    kind = "file"
                    path = "%LOCALAPPDATA%\Nyan-Q\migration-0.3.0.complete"
                    operator = "exists"
                    expected_version = ""
                }
                action = [ordered]@{
                    kind = "run_command"
                    program = "%INSTALL_DIR%\nyanq-migrate.exe"
                    args = "--quiet"
                    elevate = $false
                    wait = $true
                    success_exit_codes = @(0)
                }
            }
        )
    }
    $package | ConvertTo-Json -Depth 10 |
        Set-Content -LiteralPath $SetupConfig -Encoding UTF8

    $arguments = @(
        "pack",
        "--config", "`"$SetupConfig`"",
        "--source", "`"$SetupPayload`"",
        "--output", "`"$SetupPath`"",
        "--icon", "`"$Icon`""
    )
    $packProcess = Start-Process -FilePath $NyanSetup -ArgumentList $arguments `
        -WindowStyle Hidden -Wait -PassThru
    if ($packProcess.ExitCode -ne 0 -or -not (Test-Path -LiteralPath $SetupPath)) {
        throw "Nyan Setup packaging failed (exit $($packProcess.ExitCode))."
    }

    if ($SkipInstallerVerify) {
        Write-Host "Skipping installer self-extract verification." -ForegroundColor Yellow
    }
    else {
        $verifyDir = Join-Path $env:TEMP ("nyan-q-installer-verify-" + [guid]::NewGuid().ToString("N"))
        try {
            $verifyProcess = Start-Process -FilePath $SetupPath `
                -ArgumentList @("--extract-to", "`"$verifyDir`"") `
                -WindowStyle Hidden -Wait -PassThru
            if ($verifyProcess.ExitCode -ne 0 -or
                -not (Test-Path (Join-Path $verifyDir "Nyan-Q.exe")) -or
                -not (Test-Path (Join-Path $verifyDir "nyanq-migrate.exe"))) {
                throw "Nyan Setup self-extract verification failed (exit $($verifyProcess.ExitCode))."
            }
        }
        finally {
            if (Test-Path -LiteralPath $verifyDir) {
                Remove-Item -LiteralPath $verifyDir -Recurse -Force
            }
        }
    }
    if (Test-Path -LiteralPath $SetupPayload) {
        Remove-Item -LiteralPath $SetupPayload -Recurse -Force
    }
    if (Test-Path -LiteralPath $SetupConfig) {
        Remove-Item -LiteralPath $SetupConfig -Force
    }

    $setupSizeMb = [math]::Round((Get-Item -LiteralPath $SetupPath).Length / 1MB, 1)
    Write-Host "  $SetupPath ($setupSizeMb MB)" -ForegroundColor Green
}
