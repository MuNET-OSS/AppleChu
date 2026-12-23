#!/usr/bin/env pwsh
# 腾讯云 COS 更新源发布脚本：上传 AppleChuConfig-<version>.exe、更新 applechu.json 并清理旧 CI 包。
# 密钥通过环境变量 QCLOUD_SECRET_ID / QCLOUD_SECRET_KEY 传入，禁止硬编码。

[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$ExePath,
    [Parameter(Mandatory)][string]$Version,
    [Parameter(Mandatory)][ValidateSet('release', 'ci')][string]$Channel,
    [Parameter()][long]$PublishedAt = 0,
    [Parameter()][int]$KeepCiCount = 5
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

if ([string]::IsNullOrWhiteSpace($env:QCLOUD_SECRET_ID) -or [string]::IsNullOrWhiteSpace($env:QCLOUD_SECRET_KEY)) {
    throw '缺少环境变量 QCLOUD_SECRET_ID 或 QCLOUD_SECRET_KEY。'
}
if (-not (Test-Path -LiteralPath $ExePath -PathType Leaf)) {
    throw "未找到待上传的安装包：$ExePath"
}
if ($PublishedAt -le 0) {
    $PublishedAt = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
}

$SecretId = $env:QCLOUD_SECRET_ID.Trim()
$SecretKey = $env:QCLOUD_SECRET_KEY.Trim()
$ResourceBucket = if ($env:COS_RESOURCE_BUCKET) { $env:COS_RESOURCE_BUCKET.Trim() } else { 'munet-resources-1251600285' }
$ResourceRegion = if ($env:COS_RESOURCE_REGION) { $env:COS_RESOURCE_REGION.Trim() } else { 'ap-nanjing' }
# CI 在海外 runner 执行，上传/管理资源桶默认走全球加速域名；公开下载地址仍使用区域域名以控制国内下行成本
$ResourceUploadRegion = if ($env:COS_RESOURCE_UPLOAD_REGION) { $env:COS_RESOURCE_UPLOAD_REGION.Trim() } else { 'accelerate' }
$ConfigBucket = if ($env:COS_CONFIG_BUCKET) { $env:COS_CONFIG_BUCKET.Trim() } else { 'munet-version-config-1251600285' }
$ConfigRegion = if ($env:COS_CONFIG_REGION) { $env:COS_CONFIG_REGION.Trim() } else { 'ap-shanghai' }
$ResourcePrefix = if ($env:COS_RESOURCE_PREFIX) { '/' + $env:COS_RESOURCE_PREFIX.Trim('/') } else { '/AppleChu' }
$ConfigFile = if ($env:COS_CONFIG_FILE) { '/' + $env:COS_CONFIG_FILE.TrimStart('/') } else { '/applechu.json' }

$CiObjectRegex = '^AppleChu/AppleChuConfig-v\d+\.\d+\.\d+-\d+-g[0-9a-f]+\.exe$'
if ($ResourcePrefix -ne '/AppleChu') {
    $escapedPrefix = [regex]::Escape($ResourcePrefix.TrimStart('/'))
    $CiObjectRegex = "^$escapedPrefix/AppleChuConfig-v\d+\.\d+\.\d+-\d+-g[0-9a-f]+\.exe$"
}

function Invoke-WithRetry {
    param(
        [Parameter(Mandatory)][scriptblock]$Action,
        [Parameter(Mandatory)][string]$Description,
        [int]$MaxAttempts = 5
    )

    $delay = 2
    for ($attempt = 1; $attempt -le $MaxAttempts; $attempt++) {
        try {
            return & $Action
        }
        catch {
            if ($attempt -ge $MaxAttempts) {
                throw "$Description 失败（已重试 $MaxAttempts 次）：$_"
            }
            Write-Warning "$Description 第 $attempt 次失败，${delay}s 后重试：$_"
            Start-Sleep -Seconds $delay
            $delay = [Math]::Min($delay * 2, 30)
        }
    }
}

function Get-UrlEncoded {
    param([Parameter(Mandatory)][AllowEmptyString()][string]$Value)
    return [System.Uri]::EscapeDataString($Value)
}

function Get-Sha1Hex {
    param([Parameter(Mandatory)][byte[]]$Bytes)
    $sha1 = [System.Security.Cryptography.SHA1]::Create()
    try {
        $hash = $sha1.ComputeHash($Bytes)
        return ([System.BitConverter]::ToString($hash)).Replace('-', '').ToLowerInvariant()
    }
    finally {
        $sha1.Dispose()
    }
}

function Get-HmacSha1Hex {
    param(
        [Parameter(Mandatory)][string]$Key,
        [Parameter(Mandatory)][string]$Data
    )
    $hmac = [System.Security.Cryptography.HMACSHA1]::new([System.Text.Encoding]::UTF8.GetBytes($Key))
    try {
        $hash = $hmac.ComputeHash([System.Text.Encoding]::UTF8.GetBytes($Data))
        return ([System.BitConverter]::ToString($hash)).Replace('-', '').ToLowerInvariant()
    }
    finally {
        $hmac.Dispose()
    }
}

function Get-CosAuthorization {
    param(
        [Parameter(Mandatory)][string]$Method,
        [Parameter(Mandatory)][string]$Path,
        [hashtable]$QueryParams = @{},
        [int]$ExpirationSeconds = 600
    )

    $now = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
    $start = $now - 60
    $end = $now + $ExpirationSeconds
    $keyTime = "$start;$end"
    $signKey = Get-HmacSha1Hex -Key $SecretKey -Data $keyTime

    # 按腾讯云 COS 规范：query 参数键名小写并按字典序排列，键值均做 RFC 3986 编码
    $paramList = [System.Collections.Generic.List[string]]::new()
    $paramPairs = [System.Collections.Generic.List[string]]::new()
    if ($QueryParams.Count -gt 0) {
        $sorted = $QueryParams.GetEnumerator() | Sort-Object { $_.Key.ToLowerInvariant() }
        foreach ($item in $sorted) {
            $k = Get-UrlEncoded -Value $item.Key.ToLowerInvariant()
            $v = Get-UrlEncoded -Value ([string]$item.Value)
            $paramList.Add($k)
            $paramPairs.Add("$k=$v")
        }
    }
    $urlParamList = $paramList -join ';'
    $httpParameters = $paramPairs -join '&'

    $httpString = "$($Method.ToLowerInvariant())`n$Path`n$httpParameters`n`n"
    $httpStringHash = Get-Sha1Hex -Bytes ([System.Text.Encoding]::UTF8.GetBytes($httpString))
    $stringToSign = "sha1`n$keyTime`n$httpStringHash`n"
    $signature = Get-HmacSha1Hex -Key $signKey -Data $stringToSign

    return "q-sign-algorithm=sha1&q-ak=$SecretId&q-sign-time=$keyTime&q-key-time=$keyTime&q-header-list=&q-url-param-list=$urlParamList&q-signature=$signature"
}

function Get-HttpStatusCode {
    param([Parameter(Mandatory)]$ErrorRecord)
    $resp = $ErrorRecord.Exception.PSObject.Properties['Response']
    if ($null -ne $resp -and $null -ne $resp.Value) {
        $codeProp = $resp.Value.PSObject.Properties['StatusCode']
        if ($null -ne $codeProp -and $null -ne $codeProp.Value) {
            return [int]$codeProp.Value
        }
    }
    return 0
}

function Build-CosUri {
    param(
        [Parameter(Mandatory)][string]$Bucket,
        [Parameter(Mandatory)][string]$Region,
        [Parameter(Mandatory)][string]$Path,
        [hashtable]$QueryParams = @{}
    )
    $hostName = "$Bucket.cos.$Region.myqcloud.com"
    $uri = "https://$hostName$Path"
    if ($QueryParams.Count -gt 0) {
        $qs = ($QueryParams.GetEnumerator() | ForEach-Object {
            "$(Get-UrlEncoded -Value ([string]$_.Key))=$(Get-UrlEncoded -Value ([string]$_.Value))"
        }) -join '&'
        $uri = "$uri`?$qs"
    }
    return $uri
}

$exeItem = Get-Item -LiteralPath $ExePath
$size = [long]$exeItem.Length
$sha256 = (Get-FileHash -LiteralPath $ExePath -Algorithm SHA256).Hash.ToLowerInvariant()
$exeName = "AppleChuConfig-$Version.exe"
$remoteExePath = "$ResourcePrefix/$exeName"
$remoteExeKey = $remoteExePath.TrimStart('/')
$downloadUrl = "https://$ResourceBucket.cos.$ResourceRegion.myqcloud.com$remoteExePath"

Write-Host "准备发布 AppleChu $Version ($Channel)"
Write-Host "  文件大小：$size 字节"
Write-Host "  SHA256  ：$sha256"
Write-Host "  目标地址：$downloadUrl"
Write-Host "  上传端点：https://$ResourceBucket.cos.$ResourceUploadRegion.myqcloud.com$remoteExePath"

# 1. 上传带版本号的 exe
Invoke-WithRetry -Description "上传 $remoteExePath" -Action {
    $uri = Build-CosUri -Bucket $ResourceBucket -Region $ResourceUploadRegion -Path $remoteExePath
    $auth = Get-CosAuthorization -Method 'PUT' -Path $remoteExePath
    $null = Invoke-RestMethod -Uri $uri -Method Put -InFile $ExePath -ContentType 'application/octet-stream' -Headers @{
        'Authorization' = $auth
        'Cache-Control' = 'public, max-age=31536000, immutable'
    } -SkipHeaderValidation -TimeoutSec 600
}
Write-Host "已上传安装包：$downloadUrl"

# 2. 读取现有 applechu.json（404 视为首次初始化）
$feedMap = [ordered]@{}
$existingJson = Invoke-WithRetry -Description "读取 $ConfigFile" -Action {
    $uri = Build-CosUri -Bucket $ConfigBucket -Region $ConfigRegion -Path $ConfigFile
    $auth = Get-CosAuthorization -Method 'GET' -Path $ConfigFile
    try {
        return Invoke-RestMethod -Uri $uri -Method Get -Headers @{
            'Authorization' = $auth
        } -SkipHeaderValidation -TimeoutSec 30
    }
    catch {
        if ((Get-HttpStatusCode -ErrorRecord $_) -eq 404) {
            return $null
        }
        throw
    }
}

function Parse-AppleChuVersion {
    param([Parameter(Mandatory)][string]$Raw)
    $trimmed = $Raw.Trim()
    $m = [regex]::Match($trimmed, '^[vV]?(\d+)\.(\d+)(?:\.(\d+))?(?:-(\d+)-g[0-9a-fA-F]+)?$')
    if (-not $m.Success) {
        return $null
    }
    $patch = if ($m.Groups[3].Success) { [long]$m.Groups[3].Value } else { 0L }
    $commits = if ($m.Groups[4].Success) { [long]$m.Groups[4].Value } else { 0L }
    return [pscustomobject]@{
        Major = [long]$m.Groups[1].Value
        Minor = [long]$m.Groups[2].Value
        Patch = $patch
        Commits = $commits
    }
}

function Compare-AppleChuVersion {
    param(
        [Parameter(Mandatory)][string]$Left,
        [Parameter(Mandatory)][string]$Right,
        [Parameter(Mandatory)][ValidateSet('release', 'ci')][string]$Mode
    )
    $l = Parse-AppleChuVersion -Raw $Left
    $r = Parse-AppleChuVersion -Raw $Right
    if ($null -eq $l -or $null -eq $r) {
        return 0
    }
    foreach ($field in @('Major', 'Minor', 'Patch')) {
        if ($l.$field -ne $r.$field) {
            return [Math]::Sign($l.$field - $r.$field)
        }
    }
    if ($Mode -eq 'ci' -and $l.Commits -ne $r.Commits) {
        return [Math]::Sign($l.Commits - $r.Commits)
    }
    return 0
}

if ($null -ne $existingJson) {
    $parsed = if ($existingJson -is [string]) {
        $existingJson | ConvertFrom-Json
    }
    else {
        $existingJson
    }
    if ($null -ne $parsed) {
        foreach ($prop in $parsed.PSObject.Properties) {
            $feedMap[$prop.Name] = $prop.Value
        }
    }
}

# 防止较慢的旧构建在发布排队结束后覆盖更新清单中的新版本
$shouldWriteFeed = $true
if ($feedMap.Contains($Channel) -and $null -ne $feedMap[$Channel]) {
    $existingEntry = $feedMap[$Channel]
    $existingVer = if ($null -ne $existingEntry.PSObject.Properties['version']) { [string]$existingEntry.version } else { '' }
    $existingTs = if ($null -ne $existingEntry.PSObject.Properties['publishedAt']) { [long]$existingEntry.publishedAt } else { 0L }
    if (-not [string]::IsNullOrWhiteSpace($existingVer)) {
        $cmp = Compare-AppleChuVersion -Left $Version -Right $existingVer -Mode $Channel
        if ($cmp -lt 0) {
            Write-Host "跳过清单更新：现有 $Channel 版本 $existingVer 新于本次 $Version"
            $shouldWriteFeed = $false
        }
        elseif ($cmp -eq 0 -and $Channel -eq 'ci' -and $existingTs -gt $PublishedAt) {
            Write-Host "跳过清单更新：现有 $Channel 时间戳 $existingTs 新于本次 $PublishedAt"
            $shouldWriteFeed = $false
        }
    }
}

if ($shouldWriteFeed) {
    $feedMap[$Channel] = [ordered]@{
        version = $Version
        sha256 = $sha256
        size = $size
        url = $downloadUrl
        publishedAt = $PublishedAt
    }

    $feedJson = ($feedMap | ConvertTo-Json -Depth 10)
    $tempFeed = [System.IO.Path]::GetTempFileName()
    try {
        [System.IO.File]::WriteAllText($tempFeed, $feedJson, [System.Text.UTF8Encoding]::new($false))
        # 3. 写回更新后的 applechu.json
        Invoke-WithRetry -Description "上传 $ConfigFile" -Action {
            $uri = Build-CosUri -Bucket $ConfigBucket -Region $ConfigRegion -Path $ConfigFile
            $auth = Get-CosAuthorization -Method 'PUT' -Path $ConfigFile
            $null = Invoke-RestMethod -Uri $uri -Method Put -InFile $tempFeed -ContentType 'application/json; charset=utf-8' -Headers @{
                'Authorization' = $auth
                'Cache-Control' = 'no-cache'
            } -SkipHeaderValidation -TimeoutSec 30
        }
    }
    finally {
        Remove-Item -LiteralPath $tempFeed -ErrorAction SilentlyContinue
    }
    Write-Host "已更新清单：$ConfigFile ($Channel -> $Version)"
}

# 4. 仅在 CI 渠道实际更新清单时清理旧 CI 包（严格限定正则，永不删除正式版 exe）
if ($shouldWriteFeed -and $Channel -eq 'ci' -and $KeepCiCount -gt 0) {
    try {
        $listPrefix = $ResourcePrefix.TrimStart('/') + '/'
        $query = @{
            'list-type' = '2'
            'prefix' = $listPrefix
        }
        $listXmlText = Invoke-WithRetry -Description "列举 $listPrefix 对象" -Action {
            $uri = Build-CosUri -Bucket $ResourceBucket -Region $ResourceUploadRegion -Path '/' -QueryParams $query
            $auth = Get-CosAuthorization -Method 'GET' -Path '/' -QueryParams $query
            return Invoke-RestMethod -Uri $uri -Method Get -Headers @{
                'Authorization' = $auth
            } -SkipHeaderValidation -TimeoutSec 30
        }
        [xml]$doc = $listXmlText
        $contentNodes = $doc.SelectNodes('//*[local-name()="Contents"]')
        $contents = [System.Collections.Generic.List[object]]::new()
        if ($null -ne $contentNodes) {
            foreach ($node in $contentNodes) {
                $keyNode = $node.SelectSingleNode('*[local-name()="Key"]')
                $modNode = $node.SelectSingleNode('*[local-name()="LastModified"]')
                if ($null -eq $keyNode -or $null -eq $modNode) {
                    continue
                }
                $contents.Add([pscustomobject]@{
                    Key = [string]$keyNode.InnerText
                    LastModified = [string]$modNode.InnerText
                })
            }
        }
        $ciObjects = @(
            $contents | Where-Object {
                $_.Key -match $CiObjectRegex -and $_.Key -ne $remoteExeKey
            } | Sort-Object { [DateTimeOffset]::Parse($_.LastModified) } -Descending
        )
        $keepOthers = [Math]::Max($KeepCiCount - 1, 0)
        if ($ciObjects.Count -gt $keepOthers) {
            $staleObjects = @($ciObjects[$keepOthers..($ciObjects.Count - 1)])
            foreach ($obj in $staleObjects) {
                $delPath = '/' + [string]$obj.Key
                try {
                    Invoke-WithRetry -MaxAttempts 3 -Description "删除旧 CI 包 $delPath" -Action {
                        $delUri = Build-CosUri -Bucket $ResourceBucket -Region $ResourceUploadRegion -Path $delPath
                        $delAuth = Get-CosAuthorization -Method 'DELETE' -Path $delPath
                        $null = Invoke-RestMethod -Uri $delUri -Method Delete -Headers @{
                            'Authorization' = $delAuth
                        } -SkipHeaderValidation -TimeoutSec 30
                    }
                    Write-Host "已清理旧 CI 包：$delPath"
                }
                catch {
                    Write-Warning "清理旧 CI 包失败（忽略）：$_"
                }
            }
        }
    }
    catch {
        Write-Warning "清理旧 CI 包阶段失败（不影响本次发布）：$_"
    }
}

# 5. 自检公开 feed URL（best-effort）
if ($shouldWriteFeed) {
    $publicFeedUrl = "https://$ConfigBucket.cos.$ConfigRegion.myqcloud.com$ConfigFile"
    $verified = $false
    for ($i = 1; $i -le 3; $i++) {
        try {
            $resp = Invoke-RestMethod -Uri "$publicFeedUrl`?t=$([DateTimeOffset]::UtcNow.ToUnixTimeSeconds())-$i" -Method Get -TimeoutSec 15
            $servedVer = $resp.$Channel.version
            if ($servedVer -eq $Version) {
                $verified = $true
                break
            }
        }
        catch {
            # 忽略瞬时缓存/网络抖动
        }
        Start-Sleep -Seconds 2
    }
    if ($verified) {
        Write-Host "公开清单校验通过：$publicFeedUrl ($Channel -> $Version)"
    }
    else {
        Write-Warning "公开清单暂未反映 $Channel -> $Version（可能存在短暂缓存延迟）"
    }
}
