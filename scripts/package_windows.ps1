<#
.SYNOPSIS
构建并打包 Fullfold Windows x64 分发产物（一键安装向导 .exe + 绿色便携压缩包 .zip）。

.EXAMPLE
pwsh -File scripts/package_windows.ps1 -Tag vx.y.z -Profile dist -ExpectedCommit <40-char SHA>
pwsh -File scripts/package_windows.ps1 -Tag vx.y.z -Profile release -ExpectedCommit <40-char SHA>
pwsh -File scripts/package_windows.ps1 -Trial -Profile dist
# 正式桌面发布禁止 -SkipBuild，且必须显式传 -ExpectedCommit（与候选完整 SHA 一致）；
# -Trial 仍保留独立开发试用路径。
#>
param(
    [string]$Tag,
    [ValidateSet('dist', 'release', 'debug')]
    [string]$Profile = 'dist',
    [switch]$SkipBuild,
    [string]$OutDir,
    [string]$Iscc,
    [string]$ExpectedCommit,
    [switch]$Trial
)

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent

if ($Trial -and $SkipBuild) {
    throw '-Trial requires a fresh Dev build and cannot be combined with -SkipBuild.'
}
if (!$Trial) {
    # 正式发包保持正式版身份，不受调用者环境变量影响。
    $env:FULLFOLD_DEV_EDITION = '0'
}

function Resolve-CargoVersion {
    param([string]$CargoToml)
    $match = Select-String -Path $CargoToml -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
    if (!$match) { throw "Cannot read workspace version from $CargoToml" }
    return $match.Matches[0].Groups[1].Value
}

function Resolve-Iscc {
    param([string]$Explicit)
    if ($Explicit) {
        if (!(Test-Path -LiteralPath $Explicit)) { throw "Inno Setup compiler not found at: $Explicit" }
        return (Resolve-Path -LiteralPath $Explicit).Path
    }
    $cmd = Get-Command iscc.exe -CommandType Application -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    $candidates = @(
        "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
        "$env:ProgramFiles\Inno Setup 6\ISCC.exe",
        "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
    )
    foreach ($p in $candidates) {
        if ($p -and (Test-Path -LiteralPath $p)) { return $p }
    }
    throw "Inno Setup 6 (ISCC.exe) not found. Install Inno Setup 6 or pass -Iscc <path>."
}

function Resolve-VcRedistDir {
    if ($env:VCToolsRedistDir -and (Test-Path -LiteralPath $env:VCToolsRedistDir)) {
        return $env:VCToolsRedistDir
    }
    $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
    if (Test-Path -LiteralPath $vswhere) {
        $vs = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
        if ($vs) {
            $redistRoot = Join-Path $vs 'VC\Redist\MSVC'
            if (Test-Path -LiteralPath $redistRoot) {
                $verDir = Get-ChildItem -LiteralPath $redistRoot -Directory |
                    Where-Object {
                        $_.Name -match '^\d+(\.\d+)+$' -and
                        (Get-ChildItem -Path (Join-Path $_.FullName 'x64\Microsoft.VC*.CRT\vcruntime140.dll') -File -ErrorAction SilentlyContinue | Select-Object -First 1)
                    } |
                    Sort-Object { [version]$_.Name } -Descending |
                    Select-Object -First 1
                if ($verDir) { return $verDir.FullName }
            }
        }
    }
    throw "Cannot locate Visual C++ redistributable directory (VCToolsRedistDir). Run inside a Visual Studio Developer Shell or install MSVC Build Tools."
}

$cargoVersion = Resolve-CargoVersion (Join-Path $root 'Cargo.toml')
if (!$Tag) {
    $Tag = "v$cargoVersion"
}
$appVersion = $Tag -replace '^[vV]', ''
if (!$Trial -and $appVersion -ne $cargoVersion) {
    throw "Wrong release version: tag $Tag != Cargo.toml workspace version $cargoVersion"
}
if (!$Trial) {
    if ($SkipBuild) {
        throw 'Formal Windows release packaging cannot use -SkipBuild (cannot prove existing binaries come from the candidate commit); rebuild instead.'
    }
    if (!$ExpectedCommit) {
        throw 'Formal Windows release packaging requires -ExpectedCommit <40-char candidate SHA>.'
    }
}
if ($ExpectedCommit) {
    if ($ExpectedCommit -notmatch '^[0-9a-f]{40}$') {
        throw "Invalid -ExpectedCommit (want 40-char lowercase SHA): $ExpectedCommit"
    }
    $actualCommit = (& git -C $root rev-parse HEAD 2>$null)
    if ($LASTEXITCODE -ne 0 -or !$actualCommit) { $actualCommit = '' } else { $actualCommit = $actualCommit.Trim() }
    if ($actualCommit -ne $ExpectedCommit) {
        throw "Wrong source commit: HEAD $actualCommit != expected $ExpectedCommit"
    }
    $dirtyTracked = @(& git -C $root status --porcelain --untracked-files=no 2>$null)
    if ($LASTEXITCODE -ne 0) { throw 'Cannot verify clean tracked workspace for release package build' }
    if ($dirtyTracked.Count -gt 0) {
        throw ("Dirty tracked workspace for release package build:`n" + ($dirtyTracked -join "`n"))
    }
}
$packageName = 'Fullfold'
$checksumsName = 'SHA256SUMS.txt'
if ($Trial) {
    if ($Tag -notmatch '^v?\d+\.\d+\.\d+([.-][0-9A-Za-z.-]+)?$') {
        throw 'Invalid trial package version.'
    }
    $packageName = 'Fullfold Dev'
    $checksumsName = 'SHA256SUMS-trial.txt'
}
$artifactPrefix = $packageName.Replace(' ', '-')
$installedExeName = "${packageName}.exe"
if (!$OutDir) {
    $OutDir = if ($Trial) { Join-Path $root "dist\trial\$Tag" } else { Join-Path $root "dist\$Tag" }
}
$isccPath = Resolve-Iscc $Iscc
$redistDir = Resolve-VcRedistDir

$crtDlls = @('vcruntime140.dll', 'vcruntime140_1.dll')
$crtPaths = @()
foreach ($dll in $crtDlls) {
    $found = Get-ChildItem -Path (Join-Path $redistDir "x64\Microsoft.VC*.CRT\$dll") -File -ErrorAction SilentlyContinue | Select-Object -First 1
    if (!$found) {
        throw "Required runtime DLL '$dll' not found under $redistDir"
    }
    $crtPaths += $found.FullName
}

$stageRoot = Join-Path ([IO.Path]::GetTempPath()) ("fullfold-win-pkg-" + [guid]::NewGuid().ToString('N'))
$stageDir = Join-Path $stageRoot $packageName
$binDir = Join-Path $root "target\$Profile"
$previousEdition = $env:FULLFOLD_DEV_EDITION
$previousTrial = $env:FULLFOLD_WINDOWS_TRIAL

Push-Location $root
try {
    if ($Trial) {
        $env:FULLFOLD_DEV_EDITION = '1'
        $env:FULLFOLD_WINDOWS_TRIAL = '1'
        $targetRoot = Join-Path $root 'target\windows-trial'
        $trialTarget = 'x86_64-pc-windows-msvc'
        $cargoProfile = if ($Profile -eq 'debug') { 'dev' } else { $Profile }
        $binDir = Join-Path $targetRoot "$trialTarget\$Profile"
        Write-Output "Building Fullfold Dev trial (profile=$Profile, target=$trialTarget)..."
        & cargo build --profile $cargoProfile --locked --target $trialTarget --target-dir $targetRoot -p fullfold-app
        if ($LASTEXITCODE -ne 0) { throw "Trial cargo build failed with exit code $LASTEXITCODE" }
    } elseif (!$SkipBuild) {
        Write-Output "Building fullfold-app & fullfold-cli (profile=$Profile)..."
        if ($Profile -eq 'release') {
            & cargo build --release --locked -p fullfold-app -p fullfold-cli
        } elseif ($Profile -eq 'debug') {
            & cargo build --locked -p fullfold-app -p fullfold-cli
        } else {
            & cargo build --profile $Profile --locked -p fullfold-app -p fullfold-cli
        }
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed with exit code $LASTEXITCODE" }
    }

    $appExe = Join-Path $binDir 'fullfold.exe'
    $cliExe = Join-Path $binDir 'fullfold-cli.exe'
    if (!(Test-Path -LiteralPath $appExe)) { throw "Missing built app binary: $appExe" }
    if (!$Trial -and !(Test-Path -LiteralPath $cliExe)) { throw "Missing built CLI binary: $cliExe" }

    New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
    $OutDir = (Resolve-Path -LiteralPath $OutDir).Path
    New-Item -ItemType Directory -Force -Path $stageDir | Out-Null

    Copy-Item -LiteralPath $appExe -Destination (Join-Path $stageDir $installedExeName) -Force
    # CLI 默认查找正式版设置，桌面试用包只带桌面程序。
    if (!$Trial) {
        Copy-Item -LiteralPath $cliExe -Destination (Join-Path $stageDir 'fullfold-cli.exe') -Force
    }
    foreach ($dllPath in $crtPaths) {
        Copy-Item -LiteralPath $dllPath -Destination $stageDir -Force
    }
    Copy-Item -LiteralPath (Join-Path $root 'LICENSE') -Destination (Join-Path $stageDir 'LICENSE') -Force
    $thirdParty = Join-Path $root 'THIRD_PARTY.md'
    if (Test-Path -LiteralPath $thirdParty) {
        Copy-Item -LiteralPath $thirdParty -Destination (Join-Path $stageDir 'THIRD_PARTY.md') -Force
    }

    # 1) 绿色便携压缩包（保留给免安装用户与老版本更新兼容）
    $zipName = "$artifactPrefix-$Tag-windows-x64.zip"
    $zipPath = Join-Path $OutDir $zipName
    if (Test-Path -LiteralPath $zipPath) { Remove-Item -LiteralPath $zipPath -Force }
    Compress-Archive -Path $stageDir -DestinationPath $zipPath -CompressionLevel Optimal

    # 2) 一键安装向导（Inno Setup 6）
    $issFile = Join-Path $root 'packaging\windows\fullfold.iss'
    $setupName = "$artifactPrefix-$Tag-windows-x64-setup.exe"
    $setupPath = Join-Path $OutDir $setupName
    if (Test-Path -LiteralPath $setupPath) { Remove-Item -LiteralPath $setupPath -Force }

    Write-Output "Compiling Windows installer with $isccPath..."
    $isccArgs = @("/DAppVersion=$appVersion", "/DAppTag=$Tag", "/DAppSource=$stageDir", "/O$OutDir")
    if ($Trial) { $isccArgs += '/DFullfoldTrial=1' }
    & $isccPath @isccArgs $issFile
    if ($LASTEXITCODE -ne 0) { throw "Inno Setup compilation failed with exit code $LASTEXITCODE" }

    if (!(Test-Path -LiteralPath $setupPath)) { throw "Expected installer was not produced: $setupPath" }
    if (!(Test-Path -LiteralPath $zipPath)) { throw "Expected portable zip was not produced: $zipPath" }

    # 3) 生成该平台 SHA256SUMS.txt 片段，供本机直发前的三端合并校验（release_merge.py）使用。
    $checksumNames = @($setupName, $zipName) | Sort-Object
    $checksumLines = foreach ($name in $checksumNames) {
        $artifact = Join-Path $OutDir $name
        $digest = (Get-FileHash -LiteralPath $artifact -Algorithm SHA256).Hash.ToLowerInvariant()
        "$digest  $name"
    }
    $checksumPath = Join-Path $OutDir $checksumsName
    [IO.File]::WriteAllText(
        $checksumPath,
        (($checksumLines -join "`n") + "`n"),
        [Text.UTF8Encoding]::new($false)
    )

    $setupMB = [Math]::Round((Get-Item -LiteralPath $setupPath).Length / 1MB, 2)
    $zipMB = [Math]::Round((Get-Item -LiteralPath $zipPath).Length / 1MB, 2)
    Write-Output "Windows installer ready: $setupPath ($setupMB MB)"
    Write-Output "Windows portable zip ready: $zipPath ($zipMB MB)"
    Write-Output "Windows SHA256SUMS ready: $checksumPath"
} finally {
    if ($Trial) {
        $env:FULLFOLD_DEV_EDITION = $previousEdition
        $env:FULLFOLD_WINDOWS_TRIAL = $previousTrial
    }
    Pop-Location
    if (Test-Path -LiteralPath $stageRoot) {
        Remove-Item -LiteralPath $stageRoot -Recurse -Force -ErrorAction SilentlyContinue
    }
}
