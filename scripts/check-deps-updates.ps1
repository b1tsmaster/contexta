<#
.SYNOPSIS
    检查 Contexta 依赖清单 (modelscope/configuration.json) 中 llama.cpp、runtimes 和模型是否有更新版本，
    并校验 ModelScope 托管仓库 (b1tsmaster/contexta) 的文件同步状态。

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts/check-deps-updates.ps1
    powershell -ExecutionPolicy Bypass -File scripts/check-deps-updates.ps1 -RemoteManifest
    powershell -ExecutionPolicy Bypass -File scripts/check-deps-updates.ps1 -Json
    powershell -ExecutionPolicy Bypass -File scripts/check-deps-updates.ps1 -FailOnOutdated
#>

[CmdletBinding()]
param(
    [string]$ManifestPath = "",
    [switch]$RemoteManifest,
    [switch]$SkipMirrorCheck,
    [switch]$Json,
    [switch]$FailOnOutdated
)

$ErrorActionPreference = "Stop"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8

if ([string]::IsNullOrWhiteSpace($ManifestPath)) {
    $ManifestPath = Join-Path (Split-Path -Parent $PSScriptRoot) "modelscope\configuration.json"
}

$DefaultRemoteManifestUrl = "https://modelscope.cn/models/b1tsmaster/contexta/resolve/master/configuration.json"

function Get-GitHubHeaders {
    $headers = @{
        "User-Agent" = "contexta-deps-checker/1.0"
        "Accept"     = "application/vnd.github+json"
    }
    $token = if ($env:GITHUB_TOKEN) { $env:GITHUB_TOKEN } elseif ($env:GH_TOKEN) { $env:GH_TOKEN } else { $null }
    if ($token) {
        $headers["Authorization"] = "Bearer $token"
    }
    return $headers
}

function Parse-LlamaBuildNumber([string]$tag) {
    if ($tag -match '^b?(\d+)$') {
        return [int]$Matches[1]
    }
    return -1
}

function Resolve-TargetFilename([string]$filename, [string]$oldTag, [string]$newTag) {
    if (-not [string]::IsNullOrWhiteSpace($oldTag) -and $filename.Contains($oldTag)) {
        return $filename.Replace($oldTag, $newTag)
    }
    return $filename
}

function Parse-ModelScopeUrl([string]$url) {
    if ($url -match '^https?://(?:www\.)?modelscope\.cn/models/([^/]+/[^/]+)/resolve/([^/]+)/(.+)$') {
        return [PSCustomObject]@{
            Repo     = $Matches[1]
            Revision = $Matches[2]
            Path     = $Matches[3]
        }
    }
    return $null
}

# 1. Load manifest
if ($RemoteManifest) {
    $manifestSource = $DefaultRemoteManifestUrl
    $manifest = Invoke-RestMethod -Uri $DefaultRemoteManifestUrl -TimeoutSec 15
} else {
    if (-not (Test-Path $ManifestPath)) {
        throw "未找到清单文件: $ManifestPath（可使用 -RemoteManifest 直接检查远端）"
    }
    $manifestSource = $ManifestPath
    $manifest = Get-Content -Raw -Encoding UTF8 -Path $ManifestPath | ConvertFrom-Json
}

$llamaItems = @($manifest.llama)
$runtimeItems = @($manifest.runtimes)
$modelItems = @($manifest.models)

# 2. Check llama.cpp & runtimes against GitHub Releases
$ghHeaders = Get-GitHubHeaders
$releases = Invoke-RestMethod -Uri "https://api.github.com/repos/ggml-org/llama.cpp/releases?per_page=15" -Headers $ghHeaders -TimeoutSec 20

$currentLlamaTag = ($llamaItems | Select-Object -First 1).version
$currentBuild = Parse-LlamaBuildNumber $currentLlamaTag
$latestAnyTag = ($releases | Select-Object -First 1).tag_name

$llamaRuntimeTotal = $llamaItems.Count + $runtimeItems.Count
$bestCompleteRelease = $null
$bestMatchedCount = 0
$skippedIncomplete = @()

foreach ($rel in $releases) {
    $tag = $rel.tag_name
    $assetMap = @{}
    foreach ($a in $rel.assets) {
        $assetMap[$a.name] = $a
    }

    $matched = 0
    foreach ($item in $llamaItems) {
        $targetName = Resolve-TargetFilename $item.filename $item.version $tag
        if ($assetMap.ContainsKey($targetName)) { $matched++ }
    }
    foreach ($rt in $runtimeItems) {
        $oldTag = if ($rt.llamaTag) { $rt.llamaTag } else { $currentLlamaTag }
        $targetName = Resolve-TargetFilename $rt.filename $oldTag $tag
        if ($assetMap.ContainsKey($targetName)) { $matched++ }
    }

    if ($matched -eq $llamaRuntimeTotal) {
        $bestCompleteRelease = $rel
        $bestMatchedCount = $matched
        break
    } else {
        $relBuild = Parse-LlamaBuildNumber $tag
        if ($relBuild -gt $currentBuild) {
            $skippedIncomplete += [PSCustomObject]@{
                tag     = $tag
                matched = $matched
                total   = $llamaRuntimeTotal
            }
        }
    }
}

$llamaUpdates = @()
$llamaHasUpdate = $false
$targetLlamaTag = $currentLlamaTag

if ($bestCompleteRelease) {
    $targetLlamaTag = $bestCompleteRelease.tag_name
    $targetBuild = Parse-LlamaBuildNumber $targetLlamaTag
    $llamaHasUpdate = ($targetBuild -gt $currentBuild) -or ($targetLlamaTag -ne $currentLlamaTag -and $targetBuild -eq -1)

    $assetMap = @{}
    foreach ($a in $bestCompleteRelease.assets) {
        $assetMap[$a.name] = $a
    }

    foreach ($item in $llamaItems) {
        $newName = Resolve-TargetFilename $item.filename $item.version $targetLlamaTag
        $asset = $assetMap[$newName]
        $llamaUpdates += [PSCustomObject]@{
            kind           = "llama"
            id             = $item.id
            currentVersion = $item.version
            latestVersion  = $targetLlamaTag
            currentFile    = $item.filename
            latestFile     = $newName
            currentSize    = [int64]$item.size
            latestSize     = [int64]$asset.size
            hasUpdate      = ($item.version -ne $targetLlamaTag) -or ([int64]$item.size -ne [int64]$asset.size)
            upstreamUrl    = $asset.browser_download_url
        }
    }

    foreach ($rt in $runtimeItems) {
        $oldTag = if ($rt.llamaTag) { $rt.llamaTag } else { $currentLlamaTag }
        $newName = Resolve-TargetFilename $rt.filename $oldTag $targetLlamaTag
        $asset = $assetMap[$newName]
        $llamaUpdates += [PSCustomObject]@{
            kind           = "runtime"
            id             = $rt.id
            currentVersion = "$($rt.version) ($oldTag)"
            latestVersion  = "$($rt.version) ($targetLlamaTag)"
            currentFile    = $rt.filename
            latestFile     = $newName
            currentSize    = [int64]$rt.size
            latestSize     = [int64]$asset.size
            hasUpdate      = ($oldTag -ne $targetLlamaTag) -or ([int64]$rt.size -ne [int64]$asset.size)
            upstreamUrl    = $asset.browser_download_url
        }
    }
}

# 3. Check models against upstream ModelScope repos
$modelRepoCache = @{}
$modelChecks = @()
$modelHasUpdate = $false

foreach ($m in $modelItems) {
    $upstreamInfo = if ($m.upstreamUrl) { Parse-ModelScopeUrl $m.upstreamUrl } else { $null }
    if (-not $upstreamInfo) {
        $modelChecks += [PSCustomObject]@{
            id          = $m.id
            filename    = $m.filename
            status      = "no_upstream"
            hasUpdate   = $false
            currentSize = [int64]$m.size
            latestSize  = $null
            shaMatch    = $null
            upstreamUrl = $m.upstreamUrl
        }
        continue
    }

    $cacheKey = "$($upstreamInfo.Repo)@$($upstreamInfo.Revision)"
    if (-not $modelRepoCache.ContainsKey($cacheKey)) {
        $apiUrl = "https://modelscope.cn/api/v1/models/$($upstreamInfo.Repo)/repo/files?Revision=$($upstreamInfo.Revision)&Recursive=True"
        $resp = Invoke-RestMethod -Uri $apiUrl -TimeoutSec 15
        $map = @{}
        foreach ($f in $resp.Data.Files) {
            $map[$f.Path] = $f
        }
        $modelRepoCache[$cacheKey] = $map
    }

    $repoFiles = $modelRepoCache[$cacheKey]
    if ($repoFiles.ContainsKey($upstreamInfo.Path)) {
        $rf = $repoFiles[$upstreamInfo.Path]
        $sizeMatch = ([int64]$rf.Size -eq [int64]$m.size)
        $shaMatch = if ($m.sha256) { ($rf.Sha256 -eq $m.sha256) } else { $true }
        $changed = (-not $sizeMatch) -or (-not $shaMatch)
        if ($changed) { $modelHasUpdate = $true }
        $modelChecks += [PSCustomObject]@{
            id            = $m.id
            filename      = $m.filename
            upstreamRepo  = $upstreamInfo.Repo
            status        = if ($changed) { "updated" } else { "up_to_date" }
            hasUpdate     = $changed
            currentSize   = [int64]$m.size
            latestSize    = [int64]$rf.Size
            currentSha256 = $m.sha256
            latestSha256  = $rf.Sha256
            shaMatch      = $shaMatch
            upstreamUrl   = $m.upstreamUrl
        }
    } else {
        $modelHasUpdate = $true
        $modelChecks += [PSCustomObject]@{
            id          = $m.id
            filename    = $m.filename
            status      = "missing_upstream"
            hasUpdate   = $true
            currentSize = [int64]$m.size
            latestSize  = $null
            shaMatch    = $false
            upstreamUrl = $m.upstreamUrl
        }
    }
}

# 4. Check ModelScope mirror repo (b1tsmaster/contexta) sync
$mirrorChecks = @()
$mirrorOutOfSync = $false

if (-not $SkipMirrorCheck -and $manifest.source -and $manifest.source.repo) {
    $mirrorRepo = $manifest.source.repo
    $mirrorRev = if ($manifest.source.revision) { $manifest.source.revision } else { "master" }
    $mirrorApi = "https://modelscope.cn/api/v1/models/$mirrorRepo/repo/files?Revision=$mirrorRev&Recursive=True"
    $mirrorResp = Invoke-RestMethod -Uri $mirrorApi -TimeoutSec 15
    $mirrorMap = @{}
    foreach ($f in $mirrorResp.Data.Files) {
        $mirrorMap[$f.Name] = $f
    }

    $allManifestFiles = @($llamaItems) + @($runtimeItems) + @($modelItems)
    foreach ($item in $allManifestFiles) {
        if ($mirrorMap.ContainsKey($item.filename)) {
            $mf = $mirrorMap[$item.filename]
            $sizeOk = ([int64]$mf.Size -eq [int64]$item.size)
            $shaOk = if ($item.sha256) { ($mf.Sha256 -eq $item.sha256) } else { $true }
            if (-not $sizeOk -or -not $shaOk) { $mirrorOutOfSync = $true }
            $mirrorChecks += [PSCustomObject]@{
                filename = $item.filename
                exists   = $true
                sizeOk   = $sizeOk
                shaOk    = $shaOk
            }
        } else {
            $mirrorOutOfSync = $true
            $mirrorChecks += [PSCustomObject]@{
                filename = $item.filename
                exists   = $false
                sizeOk   = $false
                shaOk    = $false
            }
        }
    }
}

$summary = [PSCustomObject]@{
    checkedAt          = (Get-Date).ToString("yyyy-MM-ddTHH:mm:ssK")
    manifestSource     = $manifestSource
    llama              = [PSCustomObject]@{
        currentTag          = $currentLlamaTag
        latestCompleteTag   = $targetLlamaTag
        latestGitHubTag     = $latestAnyTag
        hasUpdate           = $llamaHasUpdate
        matchedAssets       = $bestMatchedCount
        expectedAssets      = $llamaRuntimeTotal
        skippedIncomplete   = $skippedIncomplete
        items               = $llamaUpdates
    }
    models             = [PSCustomObject]@{
        hasUpdate = $modelHasUpdate
        items     = $modelChecks
    }
    mirror             = [PSCustomObject]@{
        checked   = (-not $SkipMirrorCheck)
        repo      = if ($manifest.source) { $manifest.source.repo } else { $null }
        outOfSync = $mirrorOutOfSync
        total     = $mirrorChecks.Count
        missing   = @($mirrorChecks | Where-Object { -not $_.exists }).Count
        mismatch  = @($mirrorChecks | Where-Object { $_.exists -and (-not $_.sizeOk -or -not $_.shaOk) }).Count
    }
    anyUpdateAvailable = ($llamaHasUpdate -or $modelHasUpdate -or $mirrorOutOfSync)
}

if ($Json) {
    $summary | ConvertTo-Json -Depth 6
} else {
    Write-Host "=== Contexta 依赖更新检查 ===" -ForegroundColor Cyan
    Write-Host "清单来源: $manifestSource"
    Write-Host ""

    Write-Host "[1/3] llama.cpp 与运行时 (ggml-org/llama.cpp)" -ForegroundColor Yellow
    Write-Host "  清单当前版本: $currentLlamaTag"
    Write-Host "  上游最新完整版: $targetLlamaTag (GitHub 最新 Tag: $latestAnyTag)"
    if ($skippedIncomplete.Count -gt 0) {
        $skipText = ($skippedIncomplete | ForEach-Object { "$($_.tag) ($($_.matched)/$($_.total))" }) -join ", "
        Write-Host "  已跳过未完整发布版本: $skipText" -ForegroundColor DarkGray
    }
    if ($llamaHasUpdate) {
        Write-Host "  -> 发现新版本可升级: $currentLlamaTag -> $targetLlamaTag (已匹配 $($summary.llama.matchedAssets)/$($summary.llama.expectedAssets) 项)" -ForegroundColor Green
        foreach ($u in ($llamaUpdates | Where-Object { $_.hasUpdate })) {
            $mb = [math]::Round($u.latestSize / 1MB, 1)
            Write-Host ("     [{0}] {1}: {2} -> {3} | {4} ({5} MB)" -f $u.kind, $u.id, $u.currentVersion, $u.latestVersion, $u.latestFile, $mb)
        }
    } else {
        Write-Host "  -> 已是最新完整版本 ($currentLlamaTag)" -ForegroundColor Green
    }

    Write-Host ""
    Write-Host "[2/3] 模型文件 (ModelScope 上游)" -ForegroundColor Yellow
    foreach ($mc in $modelChecks) {
        $mb = if ($mc.latestSize) { [math]::Round($mc.latestSize / 1MB, 1) } else { [math]::Round($mc.currentSize / 1MB, 1) }
        Write-Host ("  [{0}] {1} ({2}, {3} MB, shaMatch={4}) <- {5}" -f $mc.status, $mc.filename, $mc.id, $mb, $mc.shaMatch, $mc.upstreamRepo)
    }

    if (-not $SkipMirrorCheck) {
        Write-Host "[3/3] ModelScope 镜像仓库同步校验 ($($summary.mirror.repo))" -ForegroundColor Yellow
        if (-not $mirrorOutOfSync) {
            Write-Host "  -> 全部 $($summary.mirror.total) 个文件已同步且大小/哈希一致" -ForegroundColor Green
        } else {
            Write-Host "  -> 发现不同步项: 缺失 $($summary.mirror.missing) 个，校验不匹配 $($summary.mirror.mismatch) 个" -ForegroundColor Red
            $mirrorChecks | Where-Object { -not $_.exists -or -not $_.sizeOk -or -not $_.shaOk } | Format-Table -AutoSize
        }
    }
}

if ($FailOnOutdated -and $summary.anyUpdateAvailable) {
    exit 2
}
