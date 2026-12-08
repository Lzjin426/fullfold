<#
.SYNOPSIS
端到端验证 Fullfold Windows 一键安装向导：
1. 默认选项静默安装到含空格与中文的临时目录，验证核心文件齐全且用户 PATH 未被默认修改，再完整卸载；
2. 勾选 addtopath 静默安装，验证用户 PATH 写入、CLI 可执行、（可选）GUI 可正常启动不崩溃，再完整卸载并确认文件与 PATH 彻底清除。
全程使用隔离临时目录，绝不触碰正式安装与真实资料库。
#>
param(
    [Parameter(Mandatory)]
    [string]$Installer,
    [string]$Output,
    [switch]$SkipGuiLaunch,
    [switch]$Force
)

$ErrorActionPreference = 'Stop'
$Installer = (Resolve-Path -LiteralPath $Installer).Path

$uninstallRegKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{16F176D4-D85F-42EF-990C-BC9937219A84}_is1'
if ((Test-Path -LiteralPath $uninstallRegKey) -and !$Force) {
    throw "Detected an existing formal Fullfold installation ($uninstallRegKey). Refusing to run installer self-test so it will not overwrite or remove the existing installation's uninstall registration. Pass -Force only in a disposable environment."
}
if (!$Output) {
    $Output = Join-Path ([IO.Path]::GetTempPath()) ("fullfold-installer-test-" + [guid]::NewGuid().ToString('N').Substring(0, 8))
}
New-Item -ItemType Directory -Force -Path $Output | Out-Null
$Output = (Resolve-Path -LiteralPath $Output).Path

function Test-UserPathContains {
    param([string]$Dir)
    $norm = $Dir.Trim().TrimEnd('\').ToUpperInvariant()
    $raw = [Environment]::GetEnvironmentVariable('Path', 'User')
    if (!$raw) { return $false }
    foreach ($seg in ($raw -split ';')) {
        if ($seg.Trim().TrimEnd('\').ToUpperInvariant() -eq $norm) { return $true }
    }
    return $false
}

function Invoke-SilentUninstall {
    param([string]$InstallDir)
    $unins = Join-Path $InstallDir 'unins000.exe'
    if (Test-Path -LiteralPath $unins) {
        Start-Process -FilePath $unins -Wait -ArgumentList @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART') | Out-Null
        $deadline = (Get-Date).AddSeconds(60)
        while (((Test-Path -LiteralPath (Join-Path $InstallDir 'Fullfold.exe')) -or (Test-UserPathContains $InstallDir)) -and (Get-Date) -lt $deadline) {
            Start-Sleep -Milliseconds 250
        }
    }
}

$cjk = -join ([char]0x81EA, [char]0x68C0, ' ', [char]0x5B89, [char]0x88C5)
$rand = [guid]::NewGuid().ToString('N').Substring(0, 8)
$dirDefault = Join-Path ([IO.Path]::GetTempPath()) "Fullfold $cjk default-$rand"
$dirPath = Join-Path ([IO.Path]::GetTempPath()) "Fullfold $cjk path-$rand"

$requiredFiles = @('Fullfold.exe', 'fullfold-cli.exe', 'vcruntime140.dll', 'vcruntime140_1.dll', 'LICENSE', 'unins000.exe')
$desktopShortcut = Join-Path ([Environment]::GetFolderPath('Desktop')) 'Fullfold.lnk'
$startMenuShortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'Fullfold.lnk'
$hadDesktopShortcut = Test-Path -LiteralPath $desktopShortcut
$hadStartMenuShortcut = Test-Path -LiteralPath $startMenuShortcut

Write-Output "=== Pass 1: Default tasks (addtopath unchecked, skip creating real shortcuts) ==="
try {
    $p1 = Start-Process -FilePath $Installer -Wait -PassThru -ArgumentList @(
        '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/NOICONS=1',
        '/MERGETASKS="!desktopicon"',
        "/DIR=`"$dirDefault`"",
        "/LOG=`"$Output\install-default.log`""
    )
    if ($p1.ExitCode -ne 0) { throw "Default install failed with exit code $($p1.ExitCode); see $Output\install-default.log" }
    foreach ($f in $requiredFiles) {
        if (!(Test-Path -LiteralPath (Join-Path $dirDefault $f))) {
            throw "Default install missing required file: $f"
        }
    }
    if (Test-UserPathContains $dirDefault) {
        throw "Default install unexpectedly added $dirDefault to user PATH (addtopath should be unchecked by default)"
    }
    if (!$hadDesktopShortcut -and (Test-Path -LiteralPath $desktopShortcut)) {
        throw "Pass 1 unexpectedly created desktop shortcut: $desktopShortcut"
    }
    if (!$hadStartMenuShortcut -and (Test-Path -LiteralPath $startMenuShortcut)) {
        throw "Pass 1 unexpectedly created Start Menu shortcut: $startMenuShortcut"
    }
    Write-Output "Pass 1 install verified: files present, user PATH untouched, real shortcuts untouched."
} finally {
    Invoke-SilentUninstall $dirDefault
    if (Test-Path -LiteralPath $dirDefault) {
        Remove-Item -LiteralPath $dirDefault -Recurse -Force -ErrorAction SilentlyContinue
    }
}
if (Test-Path -LiteralPath (Join-Path $dirDefault 'Fullfold.exe')) {
    throw "Pass 1 uninstall left Fullfold.exe behind"
}
Write-Output "Pass 1 uninstall verified clean."

Write-Output "=== Pass 2: With addtopath enabled + CLI & optional GUI launch ==="
$isolatedProfile = Join-Path $Output 'isolated-appdata'
try {
    $p2 = Start-Process -FilePath $Installer -Wait -PassThru -ArgumentList @(
        '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/NOICONS=1',
        '/TASKS=addtopath',
        "/DIR=`"$dirPath`"",
        "/LOG=`"$Output\install-addtopath.log`""
    )
    if ($p2.ExitCode -ne 0) { throw "addtopath install failed with exit code $($p2.ExitCode); see $Output\install-addtopath.log" }
    foreach ($f in $requiredFiles) {
        if (!(Test-Path -LiteralPath (Join-Path $dirPath $f))) {
            throw "addtopath install missing required file: $f"
        }
    }
    if (!(Test-UserPathContains $dirPath)) {
        throw "Installer did not add $dirPath to user PATH when /TASKS=addtopath was selected"
    }

    $cliVer = & (Join-Path $dirPath 'fullfold-cli.exe') --version
    if ($LASTEXITCODE -ne 0 -or "$cliVer" -notmatch '^fullfold-cli \d') {
        throw "fullfold-cli.exe --version unexpected output: '$cliVer' (exit=$LASTEXITCODE)"
    }
    Write-Output "CLI verified: $cliVer"

    if (!$SkipGuiLaunch) {
        New-Item -ItemType Directory -Force -Path (Join-Path $isolatedProfile 'roaming'), (Join-Path $isolatedProfile 'local') | Out-Null
        $psi = [System.Diagnostics.ProcessStartInfo]::new()
        $psi.FileName = Join-Path $dirPath 'Fullfold.exe'
        $psi.WorkingDirectory = $dirPath
        $psi.UseShellExecute = $false
        $psi.EnvironmentVariables['APPDATA'] = Join-Path $isolatedProfile 'roaming'
        $psi.EnvironmentVariables['LOCALAPPDATA'] = Join-Path $isolatedProfile 'local'
        $proc = [System.Diagnostics.Process]::Start($psi)
        try {
            Start-Sleep -Seconds 3
            if ($proc.HasExited) {
                throw "Fullfold.exe exited prematurely within 3s (exit code $($proc.ExitCode))"
            }
            Write-Output "GUI launch verified: Fullfold.exe stayed alive (PID $($proc.Id))."
        } finally {
            if (!$proc.HasExited) {
                $null = $proc.CloseMainWindow()
                if (!$proc.WaitForExit(3000)) {
                    $proc.Kill()
                    $proc.WaitForExit(5000) | Out-Null
                }
            }
        }
    } else {
        Write-Output "GUI launch skipped (-SkipGuiLaunch)."
    }
} finally {
    Invoke-SilentUninstall $dirPath
    if (Test-Path -LiteralPath $dirPath) {
        Remove-Item -LiteralPath $dirPath -Recurse -Force -ErrorAction SilentlyContinue
    }
    if (Test-Path -LiteralPath $isolatedProfile) {
        Remove-Item -LiteralPath $isolatedProfile -Recurse -Force -ErrorAction SilentlyContinue
    }
}
if (Test-Path -LiteralPath (Join-Path $dirPath 'Fullfold.exe')) {
    throw "Pass 2 uninstall left Fullfold.exe behind"
}
if (Test-UserPathContains $dirPath) {
    throw "Pass 2 uninstall left $dirPath in user PATH"
}
Write-Output "Pass 2 uninstall verified clean (files & user PATH removed). Logs in: $Output"
