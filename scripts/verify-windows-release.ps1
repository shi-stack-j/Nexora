<#
.SYNOPSIS
  Verifies VeilCopilot Windows x64 release artifacts, runtime DLLs, metadata,
  stages normalized installer names into dist-release/, and generates SHA256SUMS.txt.
#>
param(
    [string]$TargetTriple = "",
    [string]$OutputDir = "dist-release",
    [string]$ExpectedProductName = "VeilCopilot",
    [string]$ExpectedVersion = "",
    [switch]$RequireMsi,
    [int64]$MinInstallerBytes = 1048576
)

$ErrorActionPreference = "Stop"

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$tauriConfPath = Join-Path $repoRoot "src-tauri\tauri.conf.json"
if (-not $ExpectedVersion) {
    $tauriConf = Get-Content -LiteralPath $tauriConfPath -Raw | ConvertFrom-Json
    $ExpectedVersion = [string]$tauriConf.version
}
if (-not $ExpectedVersion) {
    throw "Could not determine ExpectedVersion from $tauriConfPath."
}

$targetRoot = Join-Path $repoRoot "src-tauri\target"
if ($TargetTriple) {
    $releaseDir = Join-Path $targetRoot "$TargetTriple\release"
} else {
    $releaseDir = Join-Path $targetRoot "release"
}

$bundleDir = Join-Path $releaseDir "bundle"
$nsisDir = Join-Path $bundleDir "nsis"
$msiDir = Join-Path $bundleDir "msi"
$outPath = Join-Path $repoRoot $OutputDir

Write-Host "Checking release directory: $releaseDir"
Write-Host "Expected identity: $ExpectedProductName v$ExpectedVersion (RequireMsi=$($RequireMsi.IsPresent))"

# 1. Verify bundled release executable exists and matches product/version metadata
$exeCandidates = @(
    @(
        (Join-Path $releaseDir "ai-desktop-copilot.exe"),
        (Join-Path $releaseDir "VeilCopilot.exe")
    ) | Where-Object { Test-Path -LiteralPath $_ }
)

if ($exeCandidates.Count -eq 0) {
    throw "No release executable found in $releaseDir (expected ai-desktop-copilot.exe or VeilCopilot.exe)."
}
$exeFile = Get-Item -LiteralPath $exeCandidates[0]
$exeInfo = $exeFile.VersionInfo
if ($exeInfo.ProductName -ne $ExpectedProductName) {
    throw "Executable ProductName mismatch: expected '$ExpectedProductName', got '$($exeInfo.ProductName)'."
}
if ($exeInfo.ProductVersion -ne $ExpectedVersion) {
    throw "Executable ProductVersion mismatch: expected '$ExpectedVersion', got '$($exeInfo.ProductVersion)'."
}
Write-Host ("  [OK] Executable: {0} ({1:N2} MB, {2} {3})" -f $exeFile.Name, ($exeFile.Length / 1MB), $exeInfo.ProductName, $exeInfo.ProductVersion)

# 2. Verify all four required Sherpa-ONNX / ONNX Runtime DLLs beside the executable
$requiredDlls = @(
    "sherpa-onnx-c-api.dll",
    "sherpa-onnx-cxx-api.dll",
    "onnxruntime.dll",
    "onnxruntime_providers_shared.dll"
)
foreach ($dll in $requiredDlls) {
    $dllPath = Join-Path $releaseDir $dll
    if (-not (Test-Path -LiteralPath $dllPath)) {
        throw "Missing required runtime DLL in release directory: $dllPath"
    }
    $dllItem = Get-Item -LiteralPath $dllPath
    if ($dllItem.Length -le 0) {
        throw "Required runtime DLL is empty: $dllPath"
    }
    Write-Host ("  [OK] DLL: {0} ({1:N2} MB)" -f $dllItem.Name, ($dllItem.Length / 1MB))
}

# Verify generated NSIS script packages all four DLLs beside the executable (when present)
$nsiScript = Join-Path $releaseDir "nsis\x64\installer.nsi"
if (Test-Path -LiteralPath $nsiScript) {
    $nsiContent = Get-Content -LiteralPath $nsiScript -Raw
    foreach ($dll in $requiredDlls) {
        if ($nsiContent -notmatch [regex]::Escape("/oname=$dll")) {
            throw "Generated NSIS script does not package required runtime DLL '$dll': $nsiScript"
        }
    }
    Write-Host "  [OK] NSIS script packages all 4 required runtime DLLs into `$INSTDIR"
}

# 3. Require the canonical NSIS installer for this product/version
$expectedNsisName = "${ExpectedProductName}_${ExpectedVersion}_x64-setup.exe"
$expectedNsisPath = Join-Path $nsisDir $expectedNsisName
if (-not (Test-Path -LiteralPath $expectedNsisPath)) {
    throw "Required NSIS installer not found: $expectedNsisPath"
}
$primaryNsis = Get-Item -LiteralPath $expectedNsisPath
if ($primaryNsis.Length -lt $MinInstallerBytes) {
    throw "NSIS installer $($primaryNsis.Name) is unexpectedly small ($($primaryNsis.Length) bytes)."
}
$nsisInfo = $primaryNsis.VersionInfo
if ($nsisInfo.ProductName -ne $ExpectedProductName) {
    throw "NSIS ProductName mismatch: expected '$ExpectedProductName', got '$($nsisInfo.ProductName)'."
}
if ($nsisInfo.ProductVersion -ne $ExpectedVersion) {
    throw "NSIS ProductVersion mismatch: expected '$ExpectedVersion', got '$($nsisInfo.ProductVersion)'."
}

# Optional MSI check (deferred for non-numeric beta versions; enforced when -RequireMsi is passed)
$msiInstallers = @()
if (Test-Path -LiteralPath $msiDir) {
    $msiInstallers = @(Get-ChildItem -Path $msiDir -Filter "*.msi" -File)
}
if ($RequireMsi -and $msiInstallers.Count -eq 0) {
    throw "No WiX *.msi installer found in $msiDir (required by -RequireMsi)."
}

# 4. Stage artifacts into dist-release/
if (Test-Path -LiteralPath $outPath) {
    Remove-Item -Path $outPath -Recurse -Force
}
New-Item -ItemType Directory -Path $outPath -Force | Out-Null

$stagedFiles = @()

$canonicalNsis = Join-Path $outPath "${ExpectedProductName}_x64-setup.exe"
Copy-Item -Path $primaryNsis.FullName -Destination $canonicalNsis -Force
$stagedFiles += Get-Item -LiteralPath $canonicalNsis
Write-Host ("  [OK] NSIS: {0} -> {1}_x64-setup.exe ({2:N2} MB, {3} {4})" -f $primaryNsis.Name, $ExpectedProductName, ($primaryNsis.Length / 1MB), $nsisInfo.ProductName, $nsisInfo.ProductVersion)

if ($msiInstallers.Count -gt 0) {
    $primaryMsi = $msiInstallers | Sort-Object LastWriteTime -Descending | Select-Object -First 1
    if ($primaryMsi.Length -lt $MinInstallerBytes) {
        throw "MSI installer $($primaryMsi.Name) is unexpectedly small ($($primaryMsi.Length) bytes)."
    }
    $msiDest = Join-Path $outPath $primaryMsi.Name
    Copy-Item -Path $primaryMsi.FullName -Destination $msiDest -Force
    $stagedFiles += Get-Item -LiteralPath $msiDest
    Write-Host ("  [OK] MSI:  {0} ({1:N2} MB)" -f $primaryMsi.Name, ($primaryMsi.Length / 1MB))
} else {
    Write-Host "  [SKIP] MSI: Not present (optional for beta; pass -RequireMsi for stable releases)."
}

# 5. Generate SHA256SUMS.txt and self-verify
$checksumLines = @()
foreach ($file in ($stagedFiles | Sort-Object Name)) {
    $hash = (Get-FileHash -Path $file.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    $checksumLines += "$hash  $($file.Name)"
}
$sumsPath = Join-Path $outPath "SHA256SUMS.txt"
Set-Content -Path $sumsPath -Value $checksumLines -Encoding ascii

Write-Host "`nSHA256SUMS.txt:"
foreach ($line in $checksumLines) {
    Write-Host "  $line"
    $parts = $line -split "\s+", 2
    $expected = $parts[0]
    $name = $parts[1]
    $actual = (Get-FileHash -Path (Join-Path $outPath $name) -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($actual -ne $expected) {
        throw "SHA-256 verification failed for $name"
    }
}

Write-Host "`n[PASS] All Windows release artifacts verified in $outPath"
