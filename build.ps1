#!/usr/bin/env pwsh
[CmdletBinding()]
param(
    [Parameter()]
    [string]$Deploy
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

# Windows PowerShell 5.1 不定义 $IsWindows/$IsLinux，直接读取会在 StrictMode 下报错
$isWindowsVar = Get-Variable -Name IsWindows -ValueOnly -ErrorAction SilentlyContinue
$isWindowsHost = if ($null -eq $isWindowsVar) { $true } else { [bool]$isWindowsVar }
$isLinuxHost = (Get-Variable -Name IsLinux -ValueOnly -ErrorAction SilentlyContinue) -eq $true

function Get-RustHostTriple {
    $hostLine = (& rustc -vV) | Where-Object { $_ -like 'host:*' } | Select-Object -First 1
    if ($LASTEXITCODE -ne 0 -or [string]::IsNullOrWhiteSpace($hostLine)) {
        throw '无法通过 rustc -vV 获取宿主 target triple。'
    }
    return $hostLine.Substring(5).Trim()
}

function Resolve-DevForwardDll {
    param(
        [Parameter(Mandatory)][string]$EnvName,
        [Parameter(Mandatory)][string]$DllName,
        [Parameter(Mandatory)][string]$WineArch,
        [Parameter(Mandatory)][string]$WslSubDir
    )

    $existing = [Environment]::GetEnvironmentVariable($EnvName)
    if (-not [string]::IsNullOrWhiteSpace($existing)) {
        if (-not (Test-Path -LiteralPath $existing -PathType Leaf)) {
            throw "环境变量 $EnvName 指向的文件不存在：$existing"
        }
        return @{
            Path = $existing
            FromEnv = $true
        }
    }

    $candidates = [System.Collections.Generic.List[string]]::new()
    # WSL 环境可直接读取 Windows 系统 DLL
    $candidates.Add("/mnt/c/Windows/$WslSubDir/$DllName")

    $wineCmd = Get-Command wine -ErrorAction SilentlyContinue
    if ($null -ne $wineCmd) {
        $winePrefix = Split-Path (Split-Path $wineCmd.Source -Parent) -Parent
        $candidates.Add([System.IO.Path]::Combine($winePrefix, 'lib', 'wine', "$WineArch-windows", $DllName))
        if ($WineArch -eq 'i386') {
            $candidates.Add([System.IO.Path]::Combine($winePrefix, 'lib32', 'wine', 'i386-windows', $DllName))
        }
        else {
            $candidates.Add([System.IO.Path]::Combine($winePrefix, 'lib64', 'wine', "$WineArch-windows", $DllName))
        }
    }

    if ($WineArch -eq 'i386') {
        $candidates.Add("/usr/lib/wine/i386-windows/$DllName")
        $candidates.Add("/usr/lib32/wine/i386-windows/$DllName")
        $candidates.Add("/usr/lib/i386-linux-gnu/wine/i386-windows/$DllName")
        $candidates.Add("/usr/lib/x86_64-linux-gnu/wine/i386-windows/$DllName")
        $candidates.Add("/opt/wine-stable/lib/wine/i386-windows/$DllName")
        $candidates.Add("/opt/wine-staging/lib/wine/i386-windows/$DllName")
        $candidates.Add("/opt/wine-devel/lib/wine/i386-windows/$DllName")
    }
    else {
        $candidates.Add("/usr/lib/wine/x86_64-windows/$DllName")
        $candidates.Add("/usr/lib64/wine/x86_64-windows/$DllName")
        $candidates.Add("/usr/lib/x86_64-linux-gnu/wine/x86_64-windows/$DllName")
        $candidates.Add("/opt/wine-stable/lib64/wine/x86_64-windows/$DllName")
        $candidates.Add("/opt/wine-stable/lib/wine/x86_64-windows/$DllName")
        $candidates.Add("/opt/wine-staging/lib64/wine/x86_64-windows/$DllName")
        $candidates.Add("/opt/wine-staging/lib/wine/x86_64-windows/$DllName")
        $candidates.Add("/opt/wine-devel/lib64/wine/x86_64-windows/$DllName")
        $candidates.Add("/opt/wine-devel/lib/wine/x86_64-windows/$DllName")
    }

    foreach ($candidate in $candidates) {
        if (Test-Path -LiteralPath $candidate -PathType Leaf) {
            return @{
                Path = $candidate
                FromEnv = $false
            }
        }
    }

    throw "未找到 $DllName 转发参考 DLL。请安装 wine 或通过环境变量 $EnvName 指定对应架构的 Windows DLL 路径。"
}

$root = $PSScriptRoot
$target = Join-Path $root 'target'
$exampleName = 'AppleChu.example.toml'
$fullName = 'AppleChu.full.toml'
$artifacts = @(
    @{
        Name = 'winhttp.dll'
        Package = 'applechu'
        Triple = 'i686-pc-windows-msvc'
        DevDllEnv = 'APPLECHU_WINHTTP_DEV_DLL'
        WineArch = 'i386'
        WslSubDir = 'SysWOW64'
    },
    @{
        Name = 'winmm.dll'
        Package = 'applechu-amdaemon'
        Triple = 'x86_64-pc-windows-msvc'
        DevDllEnv = 'APPLECHU_WINMM_DEV_DLL'
        WineArch = 'x86_64'
        WslSubDir = 'System32'
    },
    @{
        Name = 'AppleChuConfig.exe'
        Package = 'applechu-config-gui'
        Triple = 'x86_64-pc-windows-msvc'
        DevDllEnv = $null
        WineArch = $null
        WslSubDir = $null
    }
)

$savedEnv = @{}
Push-Location $root
try {
    $xwinArchArg = $null
    if ($isLinuxHost) {
        if ($null -eq (Get-Command cargo-xwin -ErrorAction SilentlyContinue)) {
            throw 'Linux 交叉构建 MSVC 目标需要 cargo-xwin，请先安装（例如: cargo install --locked cargo-xwin）。'
        }
        if ($null -eq (Get-Command lld-link -ErrorAction SilentlyContinue)) {
            throw 'Linux 交叉构建 MSVC 目标需要 lld-link，请先安装 lld。'
        }

        # cargo-xwin 默认只展开 x86_64/aarch64，显式包含 x86 和 x86_64 以满足双架构构建
        if ([string]::IsNullOrWhiteSpace($env:XWIN_ARCH)) {
            $xwinArchArg = 'x86,x86_64'
        }
        else {
            $arches = @($env:XWIN_ARCH -split '[,\s]+' | Where-Object { -not [string]::IsNullOrWhiteSpace($_) })
            $arches += @('x86', 'x86_64')
            $xwinArchArg = ($arches | Select-Object -Unique) -join ','
        }

        foreach ($artifact in $artifacts) {
            if ([string]::IsNullOrWhiteSpace($artifact.DevDllEnv)) {
                continue
            }
            $resolved = Resolve-DevForwardDll -EnvName $artifact.DevDllEnv -DllName $artifact.Name -WineArch $artifact.WineArch -WslSubDir $artifact.WslSubDir
            if (-not $resolved.FromEnv) {
                $savedEnv[$artifact.DevDllEnv] = [Environment]::GetEnvironmentVariable($artifact.DevDllEnv)
                [Environment]::SetEnvironmentVariable($artifact.DevDllEnv, $resolved.Path)
            }
            Write-Host "使用转发参考 DLL ($($artifact.DevDllEnv)): $($resolved.Path)"
        }
    }
    elseif (-not $isWindowsHost) {
        throw '当前脚本仅支持在 Windows 或 Linux 上构建。'
    }

    # 统一本次构建的时间戳，确保 winhttp.dll、winmm.dll 与 AppleChuConfig.exe 指纹一致
    if ([string]::IsNullOrWhiteSpace($env:APPLECHU_BUILD_TIMESTAMP)) {
        $savedEnv['APPLECHU_BUILD_TIMESTAMP'] = [Environment]::GetEnvironmentVariable('APPLECHU_BUILD_TIMESTAMP')
        $buildTs = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds().ToString()
        [Environment]::SetEnvironmentVariable('APPLECHU_BUILD_TIMESTAMP', $buildTs)
        Write-Host "使用构建时间戳 (APPLECHU_BUILD_TIMESTAMP): $buildTs"
    }

    foreach ($artifact in $artifacts) {
        if ($artifact.Package -eq 'applechu-config-gui') {
            $embedWinhttp = Join-Path $target 'winhttp.dll'
            $embedWinmm = Join-Path $target 'winmm.dll'
            $savedEnv['APPLECHU_EMBED_WINHTTP_DLL'] = [Environment]::GetEnvironmentVariable('APPLECHU_EMBED_WINHTTP_DLL')
            $savedEnv['APPLECHU_EMBED_WINMM_DLL'] = [Environment]::GetEnvironmentVariable('APPLECHU_EMBED_WINMM_DLL')
            [Environment]::SetEnvironmentVariable('APPLECHU_EMBED_WINHTTP_DLL', $embedWinhttp)
            [Environment]::SetEnvironmentVariable('APPLECHU_EMBED_WINMM_DLL', $embedWinmm)
            Write-Host "将嵌入 DLL: $embedWinhttp, $embedWinmm"
        }

        Write-Host "正在构建 $($artifact.Name)..."
        if ($isLinuxHost) {
            & cargo xwin build --xwin-arch $xwinArchArg --release --package $artifact.Package --target $artifact.Triple
        }
        else {
            & cargo build --release --package $artifact.Package --target $artifact.Triple
        }
        if ($LASTEXITCODE -ne 0) {
            throw "$($artifact.Name) 构建失败，退出代码：$LASTEXITCODE"
        }

        $source = [System.IO.Path]::Combine($target, $artifact.Triple, 'release', $artifact.Name)
        $destination = Join-Path $target $artifact.Name
        Copy-Item -LiteralPath $source -Destination $destination -Force
        Write-Host "已复制到 $destination"
    }

    $hostTriple = Get-RustHostTriple
    & cargo run --package applechu-config --bin applechu-config-gen --target $hostTriple -- $target
    if ($LASTEXITCODE -ne 0) {
        throw "示例配置生成失败，退出代码：$LASTEXITCODE"
    }
    $exampleDestination = Join-Path $target $exampleName
    $fullDestination = Join-Path $target $fullName
    Write-Host "已生成 $exampleDestination"
    Write-Host "已生成 $fullDestination"

    if ($Deploy) {
        $deployDirectory = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Deploy)
        New-Item -ItemType Directory -Path $deployDirectory -Force | Out-Null

        foreach ($artifact in $artifacts) {
            $source = Join-Path $target $artifact.Name
            Copy-Item -LiteralPath $source -Destination $deployDirectory -Force
        }
        Copy-Item -LiteralPath $exampleDestination -Destination $deployDirectory -Force
        Copy-Item -LiteralPath $fullDestination -Destination $deployDirectory -Force

        Write-Host "已部署到 $deployDirectory"
    }
}
finally {
    foreach ($key in $savedEnv.Keys) {
        [Environment]::SetEnvironmentVariable($key, $savedEnv[$key])
    }
    Pop-Location
}
