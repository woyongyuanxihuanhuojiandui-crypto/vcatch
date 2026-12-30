param(
    [string]$BinDir = "",
    [string]$PluginsDir = "",
    [string]$DistDir = "",
    [switch]$SkipBuild
)

$ErrorActionPreference = "Stop"

$Root = Split-Path -Parent $PSScriptRoot
$CrateDir = Join-Path $Root "rust-core"
if (-not $PluginsDir) {
    $PluginsDir = Join-Path $Root "yt-dlp-plugins"
}
if (-not $DistDir) {
    $DistDir = Join-Path $Root "dist"
}

if (-not $SkipBuild) {
    & (Join-Path $PSScriptRoot "build-wasm.ps1")
    Push-Location $CrateDir
    try {
        cargo build --release
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build --release failed with exit code $LASTEXITCODE"
        }
    } finally {
        Pop-Location
    }
}

$ReleaseExe = Join-Path $CrateDir "target\release\vcatch-host.exe"
if (-not (Test-Path $ReleaseExe)) {
    throw "Release binary not found: $ReleaseExe"
}

New-Item -ItemType Directory -Force -Path $DistDir | Out-Null
$LiteExe = Join-Path $DistDir "vcatch-host-lite.exe"
Copy-Item -Force $ReleaseExe $LiteExe

function Resolve-ToolPath([string]$Name, [string]$SearchDir) {
    if ($SearchDir) {
        $cand = Join-Path $SearchDir $Name
        if (Test-Path $cand) {
            $item = Get-Item $cand
            if ($item.Target) {
                $target = @($item.Target)[0]
                if (Test-Path $target) { return (Resolve-Path $target).Path }
            }
            return $item.FullName
        }
    }
    $cmd = Get-Command $Name -ErrorAction SilentlyContinue
    if (-not $cmd) {
        return $null
    }
    $item = Get-Item $cmd.Source
    if ($item.Target) {
        $target = @($item.Target)[0]
        if (Test-Path $target) { return (Resolve-Path $target).Path }
    }
    return $item.FullName
}

$Required = @("yt-dlp.exe", "ffmpeg.exe", "ffprobe.exe")
$StageDir = Join-Path ([System.IO.Path]::GetTempPath()) ("vcatch-pack-bin-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $StageDir | Out-Null
try {
    $DllSearchDirs = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
    if ($BinDir -and (Test-Path $BinDir)) {
        [void]$DllSearchDirs.Add((Resolve-Path $BinDir).Path)
    }
    foreach ($tool in $Required) {
        $resolved = Resolve-ToolPath $tool $BinDir
        if (-not $resolved) {
            throw "Could not locate $tool. Pass -BinDir <path> or add it to PATH."
        }
        Copy-Item -Force $resolved (Join-Path $StageDir $tool)
        if ($tool -in @("ffmpeg.exe", "ffprobe.exe")) {
            [void]$DllSearchDirs.Add((Split-Path -Parent $resolved))
        }
        $sizeMB = [Math]::Round((Get-Item (Join-Path $StageDir $tool)).Length / 1MB, 2)
        Write-Host "Staged $tool ($sizeMB MB) from $resolved"
    }
    foreach ($dir in $DllSearchDirs) {
        Get-ChildItem -Path $dir -Filter "*.dll" -File -ErrorAction SilentlyContinue | Sort-Object Name | ForEach-Object {
            $dstDll = Join-Path $StageDir $_.Name
            $srcPath = $_.FullName
            if ($_.Target) {
                $t = @($_.Target)[0]
                if (Test-Path $t) { $srcPath = (Resolve-Path $t).Path }
            }
            Copy-Item -Force $srcPath $dstDll
            $sizeMB = [Math]::Round((Get-Item $dstDll).Length / 1MB, 2)
            Write-Host "Staged $($_.Name) ($sizeMB MB) from $srcPath"
        }
    }

    $OutExe = Join-Path $DistDir "安装 vcatch yt-dlp 桥接组件.exe"
    $packArgs = @("--pack", "--output", $OutExe, "--bin-dir", $StageDir)
    if (Test-Path $PluginsDir) {
        $packArgs += @("--plugins-dir", $PluginsDir)
    }
    $out = & $LiteExe @packArgs
    if ($LASTEXITCODE -ne 0) {
        throw "vcatch-host.exe --pack failed with exit code $LASTEXITCODE"
    }
    Write-Host $out
    Write-Host ("Lite host: " + $LiteExe + " (" + (Get-Item $LiteExe).Length + " bytes)")
    Write-Host ("Offline installer: " + $OutExe + " (" + (Get-Item $OutExe).Length + " bytes)")
} finally {
    if (Test-Path $StageDir) {
        Remove-Item -Recurse -Force $StageDir -ErrorAction SilentlyContinue
    }
}
