param(
    [string]$InstallDir = ""
)
# 安装器的“运行依赖”步骤：把 ffmpeg/ffprobe 放到 <安装目录>\bin。
# - 已经能用就跳过（覆盖安装/自动更新不会重复下载）
# - 先走 npmmirror 的 ffmpeg-static b6.0 单文件（国内快，支持 xfade/字幕），
#   ffmpeg 和 ffprobe 并行下载
# - 失败再用 gyan.dev 的便携 zip（编码器更全，但国内可能慢）
# - 下载先落到 <安装目录>\bin\*.new.exe，跑得起来才原子替换，
#   失败不会留下半截文件，也不会破坏已有可用版本
# 注意：这里失败不阻塞安装，应用仍能启动；导出 MP4 时会提示缺 ffmpeg。

$ErrorActionPreference = "Continue"
# PowerShell 的进度条渲染会让 Invoke-WebRequest/下载慢好几倍，必须关掉。
$ProgressPreference = "SilentlyContinue"

if (-not $InstallDir) {
    $InstallDir = Split-Path -Parent $PSCommandPath
}
$bin = Join-Path $InstallDir "bin"
New-Item -ItemType Directory -Force -Path $bin | Out-Null
$logDir = Join-Path $env:LOCALAPPDATA "SDWorkflow\logs"
New-Item -ItemType Directory -Force -Path $logDir | Out-Null
$log = Join-Path $logDir "install-deps.log"

function Note([string]$message) {
    $line = "$(Get-Date -Format 'yyyy-MM-dd HH:mm:ss') $message"
    Add-Content -Path $log -Value $line -Encoding UTF8
    Write-Host $line
}

function Test-Tool([string]$path) {
    if (-not (Test-Path $path)) { return $false }
    try {
        & $path -version *> $null
        return ($LASTEXITCODE -eq 0)
    } catch {
        return $false
    }
}

function Format-Size([long]$bytes) {
    return "{0:N1} MB" -f ($bytes / 1MB)
}

# WebClient 的异步下载：调用后可以立刻去启动下一个，实现并行。
function Start-Download([string]$url, [string]$dest) {
    $wc = New-Object System.Net.WebClient
    $wc.Headers.Add("User-Agent", "SDWorkflow-installer")
    $task = $wc.DownloadFileTaskAsync($url, $dest)
    return New-Object PSObject -Property @{
        Client = $wc
        Task   = $task
        Url    = $url
        Dest   = $dest
    }
}

function Complete-Download($job, [int]$timeoutSec) {
    try {
        if (-not $job.Task.Wait($timeoutSec * 1000)) {
            $job.Client.CancelAsync()
            throw "下载超时（${timeoutSec}s）：$($job.Url)"
        }
    } finally {
        $job.Client.Dispose()
    }
}

function Download-File([string]$url, [string]$dest, [int]$timeoutSec) {
    $job = Start-Download $url $dest
    Complete-Download $job $timeoutSec
}

function Expand-Gz([string]$src, [string]$dest) {
    $input = [IO.File]::OpenRead($src)
    try {
        $gz = New-Object System.IO.Compression.GZipStream($input, [System.IO.Compression.CompressionMode]::Decompress)
        try {
            $output = [IO.File]::Create($dest)
            try { $gz.CopyTo($output) } finally { $output.Dispose() }
        } finally { $gz.Dispose() }
    } finally { $input.Dispose() }
}

# 新文件能跑才替换正式文件：半截下载/HTML 错误页永远不会就位。
function Promote-Tool([string]$newPath, [string]$finalPath, [string]$label) {
    if (Test-Tool $newPath) {
        Move-Item -Force $newPath $finalPath
        Note "$label 校验通过"
        return $true
    }
    Remove-Item -Force $newPath -ErrorAction SilentlyContinue
    Note "$label 校验失败（下载内容不完整或不是可执行文件）"
    return $false
}

$ffmpeg = Join-Path $bin "ffmpeg.exe"
$ffprobe = Join-Path $bin "ffprobe.exe"
$newFfmpeg = Join-Path $bin "ffmpeg.new.exe"
$newFfprobe = Join-Path $bin "ffprobe.new.exe"

$needFfmpeg = -not (Test-Tool $ffmpeg)
$needFfprobe = -not (Test-Tool $ffprobe)
if (-not $needFfmpeg -and -not $needFfprobe) {
    Note "ffmpeg/ffprobe 已安装，跳过"
    exit 0
}

$wanted = @()
if ($needFfmpeg) { $wanted += "ffmpeg" }
if ($needFfprobe) { $wanted += "ffprobe" }
Note ("需要安装: " + ($wanted -join ", "))

try {
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
} catch {
    Note "设置 TLS1.2 失败（继续尝试）：$($_.Exception.Message)"
}

$tmpDir = Join-Path $env:TEMP "sdw-deps"
Remove-Item -Recurse -Force $tmpDir -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path $tmpDir | Out-Null
Remove-Item -Force $newFfmpeg, $newFfprobe -ErrorAction SilentlyContinue

$version = $env:SDW_FFMPEG_STATIC_VERSION
if (-not $version) { $version = "b6.0" }
$base = "https://registry.npmmirror.com/-/binary/ffmpeg-static/$version"

# 两个文件同时开始下载；任何一个失败都只影响自己，另一个继续用。
Note "从 npmmirror 下载 ffmpeg-static $version（并行）"
$gzFfmpeg = Join-Path $tmpDir "ffmpeg-win32-x64.gz"
$gzFfprobe = Join-Path $tmpDir "ffprobe-win32-x64.gz"
$jobFfmpeg = $null
$jobFfprobe = $null
try {
    if ($needFfmpeg) { $jobFfmpeg = Start-Download "$base/ffmpeg-win32-x64.gz" $gzFfmpeg }
    if ($needFfprobe) { $jobFfprobe = Start-Download "$base/ffprobe-win32-x64.gz" $gzFfprobe }

    if ($jobFfmpeg) {
        try {
            Complete-Download $jobFfmpeg 600
            Note ("ffmpeg 下载完成（" + (Format-Size (Get-Item $gzFfmpeg).Length) + "）")
            Expand-Gz $gzFfmpeg $newFfmpeg
            [void](Promote-Tool $newFfmpeg $ffmpeg "ffmpeg")
        } catch {
            Note "ffmpeg 下载失败：$($_.Exception.GetBaseException().Message)"
        }
    }
    if ($jobFfprobe) {
        try {
            Complete-Download $jobFfprobe 600
            Note ("ffprobe 下载完成（" + (Format-Size (Get-Item $gzFfprobe).Length) + "）")
            Expand-Gz $gzFfprobe $newFfprobe
            [void](Promote-Tool $newFfprobe $ffprobe "ffprobe")
        } catch {
            Note "ffprobe 下载失败：$($_.Exception.GetBaseException().Message)"
        }
    }
} catch {
    Note "npmmirror 失败：$($_.Exception.GetBaseException().Message)"
}

$ffmpegOk = Test-Tool $ffmpeg
$ffprobeOk = Test-Tool $ffprobe

if (-not ($ffmpegOk -and $ffprobeOk)) {
    Note "改用 gyan.dev 便携包"
    $zip = Join-Path $tmpDir "ffmpeg-essentials.zip"
    $dir = Join-Path $tmpDir "extract"
    try {
        Download-File "https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip" $zip 900
        Note ("gyan.dev 下载完成（" + (Format-Size (Get-Item $zip).Length) + "）")
        Expand-Archive -Path $zip -DestinationPath $dir -Force
        if (-not $ffmpegOk) {
            $found = Get-ChildItem $dir -Recurse -Filter ffmpeg.exe | Select-Object -First 1
            if ($found) {
                Copy-Item $found.FullName $newFfmpeg -Force
                $ffmpegOk = Promote-Tool $newFfmpeg $ffmpeg "ffmpeg"
            }
        }
        if (-not $ffprobeOk) {
            $found = Get-ChildItem $dir -Recurse -Filter ffprobe.exe | Select-Object -First 1
            if ($found) {
                Copy-Item $found.FullName $newFfprobe -Force
                $ffprobeOk = Promote-Tool $newFfprobe $ffprobe "ffprobe"
            }
        }
    } catch {
        Note "gyan.dev 失败：$($_.Exception.GetBaseException().Message)"
    }
}

Remove-Item -Recurse -Force $tmpDir -ErrorAction SilentlyContinue
Remove-Item -Force $newFfmpeg, $newFfprobe -ErrorAction SilentlyContinue

$ffmpegOk = $ffmpegOk -and (Test-Tool $ffmpeg)
$ffprobeOk = $ffprobeOk -and (Test-Tool $ffprobe)
if ($ffmpegOk -and $ffprobeOk) {
    Note "ffmpeg/ffprobe 安装成功"
    exit 0
}

Note "ffmpeg/ffprobe 没有装好；应用仍可启动，导出 MP4 会提示缺少 ffmpeg"
exit 1
