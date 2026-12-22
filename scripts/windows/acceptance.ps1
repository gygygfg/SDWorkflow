<#
.SYNOPSIS
Windows 真机验收：装安装包 -> 验证快捷方式/原生 SDWorkflow.exe 默认入口 -> 启动 sdwd.exe --service -> 验证 HTTP、Rune 原生界面与系统功能 -> 清理。

.DESCRIPTION
只用于验收，不改变产品行为：
  * 用 SDW_HOME 指向临时目录，不动真实用户数据；
  * 界面验收调用 scripts\windows\ux-gui-test.ps1 的 Rune 原生窗口用例；
  * -Artifacts 指定产物目录（可以是 \\host.lan\Data 这样的 UNC），
    -ResultPath 指定 ebk 用的 RESULT_*.json；
  * 默认静默安装到 %LOCALAPPDATA%\Programs\SDWorkflow，跑完（除非 -SkipUninstall）自动卸载。

.EXAMPLE
powershell -ExecutionPolicy Bypass -File scripts\windows\acceptance.ps1
powershell -ExecutionPolicy Bypass -File scripts\windows\acceptance.ps1 -SkipInstall -Setup dist\windows\SDWorkflow-2.0.0-alpha.1+sdworkflow.<哈希>-setup.exe
#>

[CmdletBinding()]
param(
    [string]$Setup = "",
    [string]$InstallDir = "",
    [int]$Port = 8801,
    [string]$DataHome = "",
    [string]$Artifacts = "",
    [string]$ResultPath = "",
    [string]$TlsHost = "$env:SDW_TLS_HOST",
    [int]$TimeoutSec = 120,
    [switch]$SkipInstall,
    [switch]$SkipUninstall,
    [switch]$SkipUiTest,
    [switch]$KeepHome
)

$ErrorActionPreference = "Stop"
if (-not $TlsHost) { $TlsHost = "sdw.example.com" }
# 子进程（sdwd update）输出 UTF-8；不设置会让中文错误提示变成乱码。
try { [Console]::OutputEncoding = [System.Text.Encoding]::UTF8 } catch { }

$Repo = ""
try { $Repo = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path } catch { }
if ($InstallDir -eq "") {
    $InstallDir = Join-Path $env:LOCALAPPDATA "Programs\SDWorkflow"
}
# 默认入口：Rune 原生桌面端 SDWorkflow.exe；$Exe 是后台服务 / CLI sdwd.exe。
$DefaultExe = Join-Path $InstallDir "SDWorkflow.exe"
$Exe = Join-Path $InstallDir "sdwd.exe"
$Frpc = Join-Path $InstallDir "frpc.exe"
if ($Artifacts -eq "") {
    if ($Repo -ne "") { $Artifacts = Join-Path $Repo "dist\acceptance" }
    else { $Artifacts = Join-Path $env:TEMP "sdw-acceptance" }
}
try {
    if (-not (Test-Path $Artifacts)) {
        # New-Item 不接受 UNC 根路径；Directory::CreateDirectory 可以。
        [IO.Directory]::CreateDirectory($Artifacts) | Out-Null
    }
} catch { }

$testCert = Join-Path $Artifacts "test-codesign.cer"
if (-not (Test-Path $testCert)) { $testCert = Join-Path "C:\OEM" "test-codesign.cer" }
$verifySignatures = Test-Path $testCert


# 探针字节（0x5A）还在文件末尾 = 安装器没替换 exe。
function Test-ProbeByte([string]$Path) {
    if (-not (Test-Path $Path)) { return $true }
    $fs = [IO.File]::OpenRead($Path)
    try {
        [void]$fs.Seek(-1, [IO.SeekOrigin]::End)
        return ($fs.ReadByte() -eq 0x5A)
    } finally {
        $fs.Close()
    }
}

$script:LogPath = Join-Path $Artifacts "windows-acceptance.log"
$script:StdoutLog = Join-Path $env:TEMP "sdw-acceptance-stdout.log"
$script:StderrLog = Join-Path $env:TEMP "sdw-acceptance-stderr.log"
function Write-Step([string]$Text) {
    $line = "[{0}] {1}" -f (Get-Date -Format "HH:mm:ss"), $Text
    Write-Host $line
    try {
        [IO.File]::AppendAllText(
            $script:LogPath,
            $line + "`r`n",
            (New-Object System.Text.UTF8Encoding($false))
        )
    } catch { }
}
function Write-Ok([string]$Text) { Write-Step "  ok  $Text" }

function Copy-AcceptanceLogs {
    foreach ($file in @($script:StdoutLog, $script:StderrLog)) {
        if (Test-Path $file) {
            try {
                Copy-Item -Path $file -Destination (Join-Path $Artifacts (Split-Path $file -Leaf)) -Force -ErrorAction Stop
            } catch { }
        }
    }
    if ($HomeDir -and (Test-Path (Join-Path $HomeDir "logs"))) {
        $dest = Join-Path $Artifacts "logs"
        New-Item -ItemType Directory -Force -Path $dest | Out-Null
        Copy-Item -Path (Join-Path $HomeDir "logs\*") -Destination $dest -Force -ErrorAction SilentlyContinue
    }
}

function Save-Result([bool]$Passed, [string]$Message) {
    if ($ResultPath -eq "") { return }
    $status = "fail"
    if ($Passed) { $status = "pass" }
    $payload = [ordered]@{
        status = $status
        at     = (Get-Date).ToString("o")
        host   = $env:COMPUTERNAME
        user   = $env:USERNAME
    }
    if ($Message -ne "") {
        # 失败原因转 base64：ebk 的结果匹配器按纯文本找 pass/ok/0，原始错误里的数字会误判。
        $payload["error_b64"] = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($Message))
    }
    try {
        $json = $payload | ConvertTo-Json -Compress
        [IO.File]::WriteAllText($ResultPath, $json, (New-Object System.Text.UTF8Encoding($false)))
    } catch {
        Write-Step "写 RESULT 失败: $_"
    }
}


# 本机回环偶发 .NET keep-alive 连接被服务端关闭（请求未到服务端）；对临时连接错误重试。
function Invoke-SdwHttp {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)][string]$Uri,
        [string]$Method,
        [string]$ContentType,
        $Body,
        [string]$InFile,
        [string]$OutFile,
        [switch]$UseBasicParsing,
        $WebSession,
        [int]$TimeoutSec,
        [switch]$Rest
    )
    $params = @{ Uri = $Uri }
    if ($PSBoundParameters.ContainsKey("Method")) { $params["Method"] = $Method }
    if ($PSBoundParameters.ContainsKey("ContentType")) { $params["ContentType"] = $ContentType }
    if ($PSBoundParameters.ContainsKey("Body")) { $params["Body"] = $Body }
    if ($PSBoundParameters.ContainsKey("InFile")) { $params["InFile"] = $InFile }
    if ($OutFile -and $OutFile -ne "") { $params["OutFile"] = $OutFile }
    if ($UseBasicParsing) { $params["UseBasicParsing"] = $true }
    if ($null -ne $WebSession) { $params["WebSession"] = $WebSession }
    if ($PSBoundParameters.ContainsKey("TimeoutSec")) { $params["TimeoutSec"] = $TimeoutSec }
    $cmdName = "Invoke-WebRequest"
    if ($Rest) { $cmdName = "Invoke-RestMethod" }
    $cmd = Get-Command -Name $cmdName -CommandType Cmdlet
    for ($attempt = 0; $attempt -lt 4; $attempt++) {
        try {
            return (& $cmd @params)
        }
        catch {
            $msg = [string]$_.Exception.Message
            if ($attempt -lt 3 -and $msg -match '基础连接已经关闭|服务器关闭了|underlying connection was closed|connection was closed|unexpectedly closed') {
                Start-Sleep -Milliseconds (200 * ($attempt + 1))
                continue
            }
            throw
        }
    }
}

$script:StartedProcess = $null
$script:SavedEnv = @{}
foreach ($name in @("SDW_HOME", "SDW_ADDR", "SDW_TOKEN", "SDW_LOG_REQUESTS")) {
    $script:SavedEnv[$name] = [Environment]::GetEnvironmentVariable($name, "Process")
}

function Wait-HttpOk([string]$Url, [int]$Seconds) {
    $deadline = (Get-Date).AddSeconds($Seconds)
    while ((Get-Date) -lt $deadline) {
        try {
            $response = Invoke-SdwHttp -Uri $Url -UseBasicParsing -TimeoutSec 3
            if ($response.StatusCode -eq 200) { return $response }
        }
        catch { }
        Start-Sleep -Milliseconds 500
    }
    return $null
}

function Try-HttpsGet([string]$Curl, [string]$Url, [int]$Attempts = 15) {
    # TLS 监听刚起来时偶发 curl (35) Recv failure；重试而不是让整轮验收失败。
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        for ($i = 0; $i -lt $Attempts; $i++) {
            $output = & $Curl -fsS --resolve "${TlsHost}:8444:127.0.0.1" $Url 2>$null
            if ($LASTEXITCODE -eq 0) { return (($output -join "`n")) }
            Start-Sleep -Milliseconds 400
        }
        return $null
    } finally {
        $ErrorActionPreference = $previous
    }
}

function Wait-Until([scriptblock]$Condition, [int]$Seconds, [string]$Label) {
    $deadline = (Get-Date).AddSeconds($Seconds)
    while ((Get-Date) -lt $deadline) {
        try {
            if (& $Condition) { return $true }
        } catch { }
        Start-Sleep -Milliseconds 300
    }
    Write-Step "等待超时: $Label"
    return $false
}

    Add-Type -AssemblyName System.Windows.Forms
    if (-not ("SdwWin32" -as [type])) {
        Add-Type @"
using System;
using System.Runtime.InteropServices;
public class SdwWin32 {
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int X, int Y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint dwFlags, uint dx, uint dy, uint dwData, int dwExtraInfo);
    [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr hWnd, ref POINT lpPoint);
    [DllImport("user32.dll", CharSet = CharSet.Auto)] public static extern IntPtr FindWindow(string lpClassName, string lpWindowName);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(POINT p);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr hWnd, IntPtr hWndInsertAfter, int X, int Y, int cx, int cy, uint uFlags);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr hWnd, uint Msg, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll", CharSet = CharSet.Auto)] public static extern IntPtr FindWindowEx(IntPtr hWndParent, IntPtr hWndChildAfter, string lpszClass, string lpszWindow);
    [DllImport("user32.dll", CharSet = CharSet.Auto)] public static extern IntPtr SendMessage(IntPtr hWnd, uint Msg, IntPtr wParam, string lParam);
    [DllImport("user32.dll")] public static extern IntPtr SendMessage(IntPtr hWnd, uint Msg, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll", EntryPoint = "GetClassLongPtrW")] public static extern IntPtr GetClassLongPtr(IntPtr hWnd, int nIndex);
    [DllImport("user32.dll", CharSet = CharSet.Auto)] public static extern int GetClassName(IntPtr hWnd, System.Text.StringBuilder lpClassName, int nMaxCount);
    [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X; public int Y; }
}
"@
    }

function Save-Desktop([string]$Name) {
    try {
        Add-Type -AssemblyName System.Windows.Forms
        Add-Type -AssemblyName System.Drawing
        $bounds = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
        $bmp = New-Object System.Drawing.Bitmap -ArgumentList @($bounds.Width, $bounds.Height)
        $graphics = [System.Drawing.Graphics]::FromImage($bmp)
        $graphics.CopyFromScreen($bounds.Location, [System.Drawing.Point]::Empty, $bounds.Size)
        $path = Join-Path $Artifacts $Name
        $bmp.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
        $graphics.Dispose()
        $bmp.Dispose()
        Write-Ok "桌面截图: $path"
    } catch {
        Write-Step "桌面截图失败（交互会话不可用？）: $_"
    }
}

function Get-SdwProcessInfo {
    @(Get-CimInstance Win32_Process -Filter "Name='SDWorkflow.exe' OR Name='sdwd.exe'" -ErrorAction SilentlyContinue |
            ForEach-Object { [pscustomobject]@{ Id = $_.ProcessId; Name = [string]$_.Name; CommandLine = [string]$_.CommandLine } })
}

function Stop-AcceptanceProcess {
    if ($script:StartedProcess -and -not $script:StartedProcess.HasExited) {
        $procName = "process"
        try { $procName = [IO.Path]::GetFileName($script:StartedProcess.Path) } catch { }
        Write-Step "停止 $procName (PID $($script:StartedProcess.Id))"
        try { Stop-Process -Id $script:StartedProcess.Id -Force -ErrorAction Stop } catch { }
    }
    # 前后端分离后，后台服务不会随界面进程一起消失：先通过控制窗口让它退出，
    # 等不到再强制清掉，否则它会占着 exe，覆盖安装/卸载会失败。
    $serviceCtl = [SdwWin32]::FindWindow("SDWorkflowServiceCtl", "SDWorkflowServiceCtl")
    if ($serviceCtl -ne [IntPtr]::Zero) {
        [void][SdwWin32]::PostMessage($serviceCtl, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero)
    }
    $deadline = (Get-Date).AddSeconds(5)
    while ((Get-Date) -lt $deadline) {
        if (@(Get-SdwProcessInfo).Count -eq 0) { return }
        Start-Sleep -Milliseconds 200
    }
    foreach ($proc in @(Get-Process -Name SDWorkflow, sdwd -ErrorAction SilentlyContinue)) {
        try { Stop-Process -Id $proc.Id -Force -ErrorAction Stop } catch { }
    }
    for ($i = 0; $i -lt 25; $i++) {
        if (@(Get-SdwProcessInfo).Count -eq 0) { break }
        Start-Sleep -Milliseconds 200
    }
}

function Restore-Env {
    foreach ($name in $script:SavedEnv.Keys) {
        [Environment]::SetEnvironmentVariable($name, $script:SavedEnv[$name], "Process")
    }
}

function Fail([string]$Text) {
    Write-Step "ACCEPTANCE FAIL: $Text"
    Stop-AcceptanceProcess
    Copy-AcceptanceLogs
    if (-not $KeepHome -and $HomeDir -and (Test-Path $HomeDir)) {
        Remove-Item -Recurse -Force $HomeDir -ErrorAction SilentlyContinue
    }
    Restore-Env
    Save-Result $false $Text
    exit 1
}

# 兜底：任何未捕获异常都写日志并落 RESULT，避免只剩一个空文件。
trap {
    $detail = ($_ | Out-String).Trim()
    Write-Step "UNCAUGHT: $detail"
    Stop-AcceptanceProcess
    Copy-AcceptanceLogs
    Restore-Env
    Save-Result $false ("uncaught: " + $_.Exception.Message)
    exit 1
}

Write-Step "脚本目录: $PSScriptRoot"
if ($Repo -ne "") { Write-Step "仓库: $Repo" }
Write-Step "安装目录: $InstallDir"
Write-Step "日志: $script:LogPath"
$me = Get-Process -Id $PID
Write-Step ("whoami={0} user={1} session={2} scriptSession={3}" -f (whoami), $env:USERNAME, $env:SESSIONNAME, $me.SessionId)

# 1. 安装
if ($SkipInstall) {
    if (-not (Test-Path $Exe)) { Fail "SkipInstall 但没找到 $Exe" }
    if (-not (Test-Path $DefaultExe)) { Fail "SkipInstall 但没找到 $DefaultExe" }
    Write-Ok "复用已安装的 $DefaultExe + $Exe"
}
else {
    # 优先用共享目录里的同一份安装包：golden 镜像里的 C:\OEM 可能是旧快照，
    # 用它装、再用共享目录的新包更新，探针哈希永远对不上。
    $sharedSetup = Join-Path $Artifacts "SDWorkflow-setup.exe"
    if (Test-Path $sharedSetup) {
        # 从网络共享直接运行安装包会被 SmartScreen/Defender 卡住，先拷到本地再装。
        $localSetup = Join-Path $env:TEMP "sdw-acceptance-setup.exe"
        Copy-Item -Path $sharedSetup -Destination $localSetup -Force
        $Setup = $localSetup
        Write-Step "使用共享目录安装包（已拷到本地）: $Setup"
    }
    if ($Setup -eq "") {
        $Setup = Get-ChildItem -Path (Join-Path $Repo "dist\windows") -Filter "*-setup.exe" -ErrorAction SilentlyContinue |
            Sort-Object LastWriteTime -Descending | Select-Object -First 1 -ExpandProperty FullName
    }
    if (-not $Setup -or -not (Test-Path $Setup)) { Fail "没找到安装包（先跑 scripts/windows/build-windows.sh）" }
    if ($verifySignatures) {
        # 自签名测试证书进 Root 会弹系统安全警告；后台 job 自动点“是”。
        $confirmJob = Start-Job -ScriptBlock {
            Add-Type @"
using System;
using System.Runtime.InteropServices;
public class SdwCertDlg {
    [DllImport("user32.dll", CharSet = CharSet.Auto)] public static extern IntPtr FindWindow(string cls, string title);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
}
"@
            for ($i = 0; $i -lt 120; $i++) {
                foreach ($title in @("安全警告", "Security Warning")) {
                    $h = [SdwCertDlg]::FindWindow("#32770", $title)
                    if ($h -ne [IntPtr]::Zero) {
                        [void][SdwCertDlg]::PostMessage($h, 0x0111, [IntPtr]6, [IntPtr]::Zero)
                    }
                }
                Start-Sleep -Milliseconds 100
            }
        }
        Start-Sleep -Milliseconds 800
        try {
            $localCert = Join-Path $env:TEMP "sdw-test-codesign.cer"
            Copy-Item -Path $testCert -Destination $localCert -Force
            $certutil = Join-Path $env:SystemRoot "System32\certutil.exe"
            & $certutil -user -addstore -f Root $localCert | Out-Null
            & $certutil -user -addstore -f TrustedPublisher $localCert | Out-Null
        } finally {
            Stop-Job $confirmJob -ErrorAction SilentlyContinue
            Remove-Job $confirmJob -Force -ErrorAction SilentlyContinue
        }
        $rootCount = @(Get-ChildItem Cert:\CurrentUser\Root -ErrorAction SilentlyContinue |
            Where-Object { $_.Subject -like "*SDWorkflow Test Root*" }).Count
        Write-Step "已导入测试代码签名证书（Root 命中 $rootCount）"
        $setupSig = Get-AuthenticodeSignature -FilePath $Setup
        Write-Step "签名状态: $($setupSig.Status) / $($setupSig.StatusMessage) / $($setupSig.SignerCertificate.Subject)"
        if ($setupSig.Status -ne "Valid") { Fail "安装包签名无效: $($setupSig.Status)" }
        Write-Ok "安装包签名有效: $($setupSig.SignerCertificate.Subject)"
    } else {
        Write-Step "未提供测试证书，跳过安装包签名校验"
    }
    Write-Step "静默安装: $Setup"
    $setupProc = Start-Process -FilePath $Setup -ArgumentList "/S" -Wait -PassThru
    if ($setupProc.ExitCode -ne 0) { Fail "安装退出码 $($setupProc.ExitCode)" }
    if (-not (Test-Path $DefaultExe)) { Fail "安装结束但没找到 $DefaultExe" }
    if (-not (Test-Path $Exe)) { Fail "安装结束但没找到 $Exe" }
    if (-not (Test-Path $Frpc)) { Fail "安装结束但没找到随包 frpc.exe（可能被安全软件隔离）" }
    if ($verifySignatures) {
        foreach ($bin in @($DefaultExe, $Exe, $Frpc)) {
            $exeSig = Get-AuthenticodeSignature -FilePath $bin
            if ($exeSig.Status -ne "Valid") {
                Fail "安装后 $([IO.Path]::GetFileName($bin)) 签名无效: $($exeSig.Status)"
            }
        }
        Write-Ok "安装后三个 exe 签名有效"
    }
    $frpcOutput = & $Frpc --version 2>&1
    if ($LASTEXITCODE -ne 0) {
        Fail "随包 frpc 无法启动（可能被安全软件拦截）: $frpcOutput"
    }
    $frpcVersion = ($frpcOutput | Select-Object -First 1)
    Write-Ok "随包 frpc 可运行: $frpcVersion"
    Write-Ok "安装完成"

    # 环境依赖：安装器补装 ffmpeg/ffprobe；ffmpeg 放在 exe 同目录 bin。
    $ffmpeg = Join-Path $InstallDir "bin\ffmpeg.exe"
    $ffprobe = Join-Path $InstallDir "bin\ffprobe.exe"
    if (-not (Wait-Until { (Test-Path $ffmpeg) -and (Test-Path $ffprobe) } 30 "ffmpeg/ffprobe")) {
        Fail "安装后没有 $ffmpeg / $ffprobe（看 %LOCALAPPDATA%\SDWorkflow\logs\install-deps.log）"
    }
    $ffmpegVersion = & $ffmpeg -version 2>&1 | Select-Object -First 1
    if ($LASTEXITCODE -ne 0) { Fail "ffmpeg 跑不起来: $ffmpegVersion" }
    Write-Ok "运行依赖: $ffmpegVersion"
    # 依赖安装过程留档：下载耗时、镜像、是否跳过都能直接看。
    $depsLog = Join-Path $env:LOCALAPPDATA "SDWorkflow\logs\install-deps.log"
    if (Test-Path $depsLog) {
        Copy-Item $depsLog (Join-Path $Artifacts "install-deps.log") -Force -ErrorAction SilentlyContinue
        $lastDeps = Get-Content $depsLog -Tail 1 -Encoding UTF8
        Write-Step "  依赖日志: $lastDeps"
    }

    # 图标：安装包和 exe 都应带 app.ico；导出 PNG 供人工核对。
    try {
        Add-Type -AssemblyName System.Drawing
        $iconExe = [System.Drawing.Icon]::ExtractAssociatedIcon($DefaultExe)
        if ($iconExe) { $iconExe.ToBitmap().Save((Join-Path $Artifacts "app-icon.png")) }
        $iconLegacy = [System.Drawing.Icon]::ExtractAssociatedIcon($Exe)
        if ($iconLegacy) { $iconLegacy.ToBitmap().Save((Join-Path $Artifacts "sdwd-icon.png")) }
        $iconSetup = [System.Drawing.Icon]::ExtractAssociatedIcon($Setup)
        if ($iconSetup) { $iconSetup.ToBitmap().Save((Join-Path $Artifacts "setup-icon.png")) }
        Write-Ok "图标: 桌面端/服务/安装包图标已导出到 $Artifacts"
    } catch {
        Write-Step "图标导出失败: $($_.Exception.Message)"
    }
}

# 1.5 原生默认入口验收：快捷方式无参数，SDWorkflow.exe 启动并拉起 sdwd --service。
Write-Step "原生默认入口验收"
if (-not (Test-Path $DefaultExe)) { Fail "缺少默认入口 $DefaultExe" }
if (-not (Test-Path $Exe)) { Fail "缺少后台服务 $Exe" }
$wsh = New-Object -ComObject WScript.Shell
$desktopLnk = Join-Path ([Environment]::GetFolderPath("Desktop")) "SDWorkflow.lnk"
$startLnk = Join-Path ([Environment]::GetFolderPath("Programs")) "SDWorkflow\SDWorkflow.lnk"
foreach ($lnk in @($desktopLnk, $startLnk)) {
    if (-not (Test-Path $lnk)) { Fail "缺少快捷方式 $lnk" }
    $sc = $wsh.CreateShortcut($lnk)
    if ($sc.TargetPath -ne $DefaultExe) {
        Fail "快捷方式 $lnk 指向 $($sc.TargetPath)（期望 $DefaultExe）"
    }
    if ($sc.Arguments.Trim() -ne "") { Fail "快捷方式 $lnk 参数应为空，实际 '$($sc.Arguments)'" }
}
Write-Ok "快捷方式默认指向 SDWorkflow.exe（无参数）"

# 2. 准备隔离数据目录和验收环境变量
if ($DataHome -ne "") {
    $HomeDir = $DataHome
}
else {
    $HomeDir = Join-Path $env:TEMP ("sdw-acceptance-" + [Guid]::NewGuid().ToString("N").Substring(0, 8))
}
New-Item -ItemType Directory -Force -Path $HomeDir | Out-Null
$env:SDW_HOME = $HomeDir
$env:SDW_ADDR = "127.0.0.1:$Port"
$env:SDW_LOG_REQUESTS = "1"
Write-Step "SDW_HOME=$HomeDir  SDW_ADDR=$($env:SDW_ADDR)"

# 2.5 原生默认入口启动冒烟：无参数启动 SDWorkflow.exe，自动拉起同目录 sdwd.exe --service。
$nativeStdout = Join-Path $env:TEMP "sdw-native-acceptance-stdout.log"
$nativeStderr = Join-Path $env:TEMP "sdw-native-acceptance-stderr.log"
$script:StartedProcess = Start-Process -FilePath $DefaultExe -PassThru `
    -RedirectStandardOutput $nativeStdout -RedirectStandardError $nativeStderr
Write-Step "启动原生默认入口 SDWorkflow.exe (PID $($script:StartedProcess.Id))"
if (-not (Wait-Until {
            $script:StartedProcess.Refresh()
            return (-not $script:StartedProcess.HasExited -and
                $script:StartedProcess.MainWindowHandle -ne [IntPtr]::Zero -and
                $script:StartedProcess.MainWindowTitle -eq "SDWorkflow")
        } 25 "原生默认入口窗口")) {
    $script:StartedProcess.Refresh()
    Fail "原生默认入口窗口未就绪（alive=$(-not $script:StartedProcess.HasExited) title='$($script:StartedProcess.MainWindowTitle)'）"
}
$nativeHealth = Wait-HttpOk "http://127.0.0.1:$Port/api/v1/health" $TimeoutSec
if (-not $nativeHealth) { Fail "原生默认入口没有拉起后台服务（$TimeoutSec 秒内 /api/v1/health 未就绪）" }
$nativeSvc = @(Get-SdwProcessInfo | Where-Object {
        $_.Name -eq "sdwd.exe" -and $_.CommandLine -match "--service"
    })
if ($nativeSvc.Count -ne 1) {
    Fail "原生默认入口没有拉起 1 个 sdwd.exe --service（实际 $($nativeSvc.Count)）"
}
Write-Ok "原生默认入口：窗口 + 后台服务正常（service PID $($nativeSvc[0].Id)）"
Save-Desktop "windows-native-default.png"
Stop-AcceptanceProcess
if (-not (Wait-Until { @(Get-SdwProcessInfo).Count -eq 0 } 15 "原生入口退出")) {
    Fail "原生默认入口冒烟后仍有进程残留"
}
$script:StartedProcess = $null

# 3. 启动后台服务（stdout/stderr 先写本机临时文件，结束后再复制到 Artifacts）
$script:StartedProcess = Start-Process -FilePath $Exe -ArgumentList "--service" -PassThru `
    -RedirectStandardOutput $script:StdoutLog -RedirectStandardError $script:StderrLog
Write-Step "启动 sdwd.exe --service（PID $($script:StartedProcess.Id)）"
Start-Sleep -Milliseconds 1500

# 4. HTTP 服务
$health = Wait-HttpOk "http://127.0.0.1:$Port/health" $TimeoutSec
if (-not $health) { Fail "/health 在 $TimeoutSec 秒内没起来（看 $script:StderrLog）" }
Write-Ok "/health 200"

$apiHealth = Wait-HttpOk "http://127.0.0.1:$Port/api/v1/health" $TimeoutSec
if (-not $apiHealth) { Fail "/api/v1/health 没起来" }
Write-Ok "/api/v1/health 200"

# 诊断与结构化日志
$logFile = Join-Path $HomeDir "logs\sdwd.log"
if (-not (Wait-Until { Test-Path $logFile } 10 "结构化日志")) {
    Fail "没有生成 $logFile"
}
$diag = Invoke-SdwHttp -Rest -Uri "http://127.0.0.1:$Port/api/v1/diagnostics"
# 打包版本带 +sdworkflow.<打包时间哈希>；这里同时守住基础版本和格式。
if ($diag.data.version -notmatch '^2\.0\.0-alpha\.1(\+sdworkflow\.[0-9a-f]{8})?$') {
    Fail "诊断版本不对: $($diag.data.version)"
}
if ($diag.data.db_path -notmatch "sdw\.db$") { Fail "诊断 db_path 不对: $($diag.data.db_path)" }
if (@($diag.data.checks).Count -lt 3) { Fail "诊断 checks 太少" }
$dbCheck = @($diag.data.checks | Where-Object { $_.name -eq "database" })[0]
if (-not $dbCheck -or -not $dbCheck.ok) { Fail "诊断数据库检查失败" }
Write-Ok "诊断接口：counts/checks 正常（$($diag.data.counts.projects) 工程）"

# 同步快照：事件位置 + 版本 + 计数
$snapshot = Invoke-SdwHttp -Rest -Uri "http://127.0.0.1:$Port/api/v1/sync/snapshot"
if (-not $snapshot.data.epoch) { Fail "同步快照缺 epoch" }
# schema 版本以 /health 为准（不写死，避免每次迁移都要改验收脚本）
$healthNow = (Invoke-SdwHttp -Rest -Uri "http://127.0.0.1:$Port/health").data.schema_version
if ($snapshot.data.server.schema_version -ne $healthNow) {
    Fail "同步快照 schema=$($snapshot.data.server.schema_version) 与 health=$healthNow 不一致"
}
if ($snapshot.data.server.schema_version -lt 17) { Fail "同步快照 schema 太旧=$($snapshot.data.server.schema_version)" }
if ($null -eq $snapshot.data.counts.jobs.queued) { Fail "同步快照缺 jobs.queued" }
if ($null -eq $snapshot.data.counts.assets) { Fail "同步快照缺 assets" }
Write-Ok "同步快照: epoch/seq=$($snapshot.data.seq) · jobs=$($snapshot.data.counts.jobs.total) · assets=$($snapshot.data.counts.assets)"

# 供应商状态：六个角色 + key 不回显
$providers = Invoke-SdwHttp -Rest -Uri "http://127.0.0.1:$Port/api/v1/providers/status"
if (@($providers.data.providers).Count -ne 6) { Fail "供应商状态只有 $(@($providers.data.providers).Count) 条" }
$textProvider = @($providers.data.providers | Where-Object { $_.role -eq "text" })[0]
if ($textProvider.key_env -ne "SDW_TEXT_KEY") { Fail "text 供应商 key_env=$($textProvider.key_env)" }
if ($textProvider.key_hint -and $textProvider.key_hint -notmatch '\*\*\*\*$') { Fail "key_hint 未打码: $($textProvider.key_hint)" }
Write-Ok "供应商状态: 6 个角色 · text key_env=$($textProvider.key_env) present=$($textProvider.key_present)"
$logText = Get-Content $logFile -Raw -Encoding UTF8
if ($logText -notmatch '"event":"startup"') { Fail "日志里没有 startup 事件" }
if ($logText -notmatch '"event":"http_request"') { Fail "日志里没有 http_request 事件" }
Write-Ok "结构化日志：startup + http_request"

# 5. 静态前端
$ui = $null
try { $ui = Invoke-SdwHttp -Uri "http://127.0.0.1:$Port/ui/" -UseBasicParsing -TimeoutSec 10 } catch { }
if (-not $ui -or $ui.StatusCode -ne 200) { Fail "/ui/ 没返回 200" }
if ($ui.Content -notmatch 'id="root"') { Fail "/ui/ 内容不像前端 index.html" }
Write-Ok "/ui/ 返回 index.html"

# 9. API 数据链：工程、分支、素材、打包、审阅、回收站与工作流
Write-Step "API 数据链验收"
try {
    $sampleDir = "C:\OEM"
    if (-not (Test-Path $sampleDir)) { $sampleDir = $env:TEMP }
    $clickSample = Join-Path $sampleDir "sdw-click.png"
    $dropSample = Join-Path $sampleDir "sdw-drop.png"
    $osDragSample = Join-Path $sampleDir "sdw-osdrag.png"
    $emptySample = Join-Path $sampleDir "sdw-empty.bin"
    $png2x2 = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII="
    $png1x1 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg=="
    $png1x1b = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="
    [IO.File]::WriteAllBytes($clickSample, [Convert]::FromBase64String($png2x2))
    [IO.File]::WriteAllBytes($dropSample, [Convert]::FromBase64String($png1x1))
    [IO.File]::WriteAllBytes($osDragSample, [Convert]::FromBase64String($png1x1b))
    [IO.File]::WriteAllBytes($emptySample, @())

    $projectBody = @{
        name      = ("Acceptance " + (Get-Date -Format "HHmmss"))
        root_path = "C:\sdw-acceptance"
    } | ConvertTo-Json
    $created = Invoke-SdwHttp -Rest -Method Post -Uri "http://127.0.0.1:$Port/api/v1/projects" `
        -ContentType "application/json" -Body $projectBody
    $projectId = $created.data.id
    Write-Ok "创建验收工程 $projectId"

    # 分支：新工程自动有 main；新建分支不自动切换；切 current 后列表一致。
    $branches = Invoke-SdwHttp -Rest -Uri "http://127.0.0.1:$Port/api/v1/projects/$projectId/branches"
    if (@($branches.data).Count -ne 1 -or $branches.data[0].name -ne "main") {
        Fail "新工程分支不是单 main: $($branches.data | ConvertTo-Json -Compress)"
    }
    $alt = Invoke-SdwHttp -Rest -Method Post -Uri "http://127.0.0.1:$Port/api/v1/projects/$projectId/branches" `
        -ContentType "application/json" -Body (@{ name = "alt" } | ConvertTo-Json)
    $branches = Invoke-SdwHttp -Rest -Uri "http://127.0.0.1:$Port/api/v1/projects/$projectId/branches"
    $current = @($branches.data | Where-Object { $_.is_current })[0]
    if ($current.name -ne "main") { Fail "新建分支后 current=$($current.name)" }
    $altTimeline = Invoke-SdwHttp -Rest -Uri "http://127.0.0.1:$Port/api/v1/projects/$projectId/timeline?branch_id=$($alt.data.id)"
    if ($altTimeline.data.revision -ne 0) { Fail "新分支时间轴 revision=$($altTimeline.data.revision)" }
    Invoke-SdwHttp -Rest -Method Post -Uri "http://127.0.0.1:$Port/api/v1/projects/$projectId/current-branch" `
        -ContentType "application/json" -Body (@{ branch_id = $alt.data.id } | ConvertTo-Json) | Out-Null
    $branches = Invoke-SdwHttp -Rest -Uri "http://127.0.0.1:$Port/api/v1/projects/$projectId/branches"
    $current = @($branches.data | Where-Object { $_.is_current })[0]
    if ($current.name -ne "alt") { Fail "切分支后 current=$($current.name)" }
    Write-Ok "分支: main 自动创建 · alt 新建 · 切换 current 正常"

    # 内置 ComfyUI 工作流 + 风格参考包状态（不触发下载）
    $comfy = Invoke-SdwHttp -Rest -Uri "http://127.0.0.1:$Port/api/v1/comfy/workflows"
    if (@($comfy.data.workflows).Count -lt 15) { Fail "内置 ComfyUI 工作流只有 $(@($comfy.data.workflows).Count) 个" }
    $sd15 = Invoke-SdwHttp -Rest -Uri "http://127.0.0.1:$Port/api/v1/comfy/workflows/sd15_t2i"
    if (-not $sd15.data.workflow.PSObject.Properties.Name) { Fail "sd15_t2i 工作流为空" }
    $styleAssets = Invoke-SdwHttp -Rest -Uri "http://127.0.0.1:$Port/api/v1/style-assets"
    if (-not $styleAssets.data.enabled) { Fail "风格参考包未启用" }
    $firstPack = @($styleAssets.data.packs)[0]
    if ($firstPack.sha256.Length -ne 64) { Fail "参考包 sha256 不对: $($firstPack.sha256)" }
    Write-Ok "内置资源: ComfyUI 工作流 $(@($comfy.data.workflows).Count) 个 · 参考包 $($firstPack.id)（未安装=$(-not $firstPack.installed)）"

    # 本地模型清单（只读；不触发下载）
    $models = Invoke-SdwHttp -Rest -Uri "http://127.0.0.1:$Port/api/v1/models"
    if (@($models.data.items).Count -lt 30) { Fail "模型清单只有 $(@($models.data.items).Count) 项" }
    $h3 = @($models.data.items | Where-Object { $_.id -eq "h3-fl2va-int8" })[0]
    if (-not $h3 -or [int64]$h3.size_bytes -lt 1000000000) { Fail "h3-fl2va-int8 清单缺失/大小不对" }
    Write-Ok "本地模型清单: $(@($models.data.items).Count) 项 · h3-fl2va-int8 $([math]::Round($h3.size_bytes/1GB,1))GB · root=$($models.data.root)"

    # 9.4 上传与浏览器拖放已由 Rune/UIA 用例与 Playwright 覆盖；这里保留 API 数据链验证。
    foreach ($sample in @(
            @{ Path = $clickSample; Name = "sdw-click.png" },
            @{ Path = $dropSample; Name = "sdw-drop.png" },
            @{ Path = $osDragSample; Name = "sdw-osdrag.png" })) {
        Invoke-SdwHttp -Rest -Method Post `
            -Uri ("http://127.0.0.1:$Port/api/v1/projects/$projectId/assets?filename=" + [uri]::EscapeDataString($sample.Name)) `
            -ContentType "application/octet-stream" -InFile $sample.Path | Out-Null
    }
    $emptyRejected = $false
    try {
        Invoke-SdwHttp -Rest -Method Post `
            -Uri "http://127.0.0.1:$Port/api/v1/projects/$projectId/assets?filename=sdw-empty.bin" `
            -ContentType "application/octet-stream" -InFile $emptySample | Out-Null
    } catch {
        $emptyRejected = $true
    }
    if (-not $emptyRejected) { Fail "0 字节素材没有被拒绝" }
    Write-Ok "素材接口上传：3 张样本入库，0 字节拒绝"

    $assetList = Invoke-SdwHttp -Rest -Uri "http://127.0.0.1:$Port/api/v1/projects/$projectId/assets"
    $assetCount = @($assetList.data).Count
    if ($assetCount -lt 3) { Fail "素材接口只有 $assetCount 条" }
    Write-Ok "素材接口确认: $assetCount 条"

    # .sdwpack 全链路：打包 → 下载 → 逐项校验 → 导入成新工程 → 再校验
    $packCreated = Invoke-SdwHttp -Rest -Method Post -Uri "http://127.0.0.1:$Port/api/v1/projects/$projectId/packs" `
        -ContentType "application/json" -Body "{}"
    $packId = $packCreated.data.id
    $packPath = Join-Path $env:TEMP ("accept-" + $packId + ".sdwpack")
    Invoke-SdwHttp -Uri "http://127.0.0.1:$Port/api/v1/packs/$packId/file" -UseBasicParsing -OutFile $packPath
    $verify = Invoke-SdwHttp -Rest -Uri "http://127.0.0.1:$Port/api/v1/packs/$packId/verify"
    if (-not $verify.data.ok) { Fail ("打包校验失败: " + ($verify.data | ConvertTo-Json -Compress)) }
    $before = @((Invoke-SdwHttp -Rest -Uri "http://127.0.0.1:$Port/api/v1/projects?limit=100").data).Count
    $importName = "Imported " + (Get-Date -Format "HHmmss")
    $imported = Invoke-SdwHttp -Rest -Method Post `
        -Uri ("http://127.0.0.1:$Port/api/v1/packs/import?name=" + [uri]::EscapeDataString($importName)) `
        -ContentType "application/octet-stream" -InFile $packPath
    if ($imported.data.project.name -ne $importName) { Fail "导入工程名不对: $($imported.data.project.name)" }
    if ([int]$imported.data.assets_imported -lt 1) { Fail "导入素材数 $($imported.data.assets_imported)" }
    $after = @((Invoke-SdwHttp -Rest -Uri "http://127.0.0.1:$Port/api/v1/projects?limit=100").data).Count
    if ($after -ne $before + 1) { Fail "导入后工程数 $after（导入前 $before）" }
    $verify2 = Invoke-SdwHttp -Rest -Uri "http://127.0.0.1:$Port/api/v1/packs/$($imported.data.pack.id)/verify"
    if (-not $verify2.data.ok) { Fail ("导入包校验失败: " + ($verify2.data | ConvertTo-Json -Compress)) }
    Remove-Item $packPath -ErrorAction SilentlyContinue
    Write-Ok "打包/导入/校验: 素材 $($imported.data.assets_imported) · 时间轴 $($imported.data.timeline_imported)"

    # 素材搜索/筛选：按文件名、类型
    $searchByName = Invoke-SdwHttp -Rest -Uri "http://127.0.0.1:$Port/api/v1/projects/$projectId/assets/search?q=sdw-drop"
    if (@($searchByName.data).Count -ne 1) { Fail "素材搜索 q=sdw-drop 返回 $(@($searchByName.data).Count) 条" }
    $searchByKind = Invoke-SdwHttp -Rest -Uri "http://127.0.0.1:$Port/api/v1/projects/$projectId/assets/search?kind=image"
    if (@($searchByKind.data).Count -lt 3) { Fail "素材筛选 kind=image 返回 $(@($searchByKind.data).Count) 条" }
    Write-Ok "素材搜索: 名称 1 条 · 类型 image $(@($searchByKind.data).Count) 条"

    # 批量审阅 + 汇总
    $ids = @($assetList.data) | ForEach-Object { $_.id } | Select-Object -First 2
    $reviewBody = @{
        asset_ids  = @($ids)
        action     = "approve"
        project_id = $projectId
    } | ConvertTo-Json
    $reviewed = Invoke-SdwHttp -Rest -Method Post -Uri "http://127.0.0.1:$Port/api/v1/assets/review" `
        -ContentType "application/json" -Body $reviewBody
    if ([int]$reviewed.data.ok_count -lt 1) { Fail "批量审阅 ok_count=$($reviewed.data.ok_count)" }
    $summary = Invoke-SdwHttp -Rest -Uri "http://127.0.0.1:$Port/api/v1/projects/$projectId/review-summary"
    if ([int]$summary.data.approved -lt 1) { Fail "审阅汇总 approved=$($summary.data.approved)" }
    Write-Ok "批量审阅: 更新 $($reviewed.data.ok_count) · 汇总通过 $($summary.data.approved)/$($summary.data.total)"

    # 回收站：删除 → 恢复 → 再删除 → 彻底删除
    $trashId = $assetList.data[2].id
    $beforeTrash = @((Invoke-SdwHttp -Rest -Uri "http://127.0.0.1:$Port/api/v1/projects/$projectId/assets").data).Count
    Invoke-SdwHttp -Rest -Method Post -Uri "http://127.0.0.1:$Port/api/v1/assets/$trashId/trash" `
        -ContentType "application/json" -Body "{}" | Out-Null
    $trashList = Invoke-SdwHttp -Rest -Uri "http://127.0.0.1:$Port/api/v1/projects/$projectId/assets/search?trashed=true"
    if (@($trashList.data).Count -ne 1) { Fail "回收站列表 $(@($trashList.data).Count) 条" }
    Invoke-SdwHttp -Rest -Method Post -Uri "http://127.0.0.1:$Port/api/v1/assets/$trashId/restore" `
        -ContentType "application/json" -Body "{}" | Out-Null
    $restored = @((Invoke-SdwHttp -Rest -Uri "http://127.0.0.1:$Port/api/v1/projects/$projectId/assets").data).Count
    if ($restored -ne $beforeTrash) { Fail "恢复后素材数 $restored（删除前 $beforeTrash）" }
    Invoke-SdwHttp -Rest -Method Post -Uri "http://127.0.0.1:$Port/api/v1/assets/$trashId/trash" `
        -ContentType "application/json" -Body "{}" | Out-Null
    Invoke-SdwHttp -Rest -Method Post -Uri "http://127.0.0.1:$Port/api/v1/assets/$trashId/purge" `
        -ContentType "application/json" -Body (@{ confirm = $true } | ConvertTo-Json) | Out-Null
    $afterPurge = @((Invoke-SdwHttp -Rest -Uri "http://127.0.0.1:$Port/api/v1/projects/$projectId/assets").data).Count
    if ($afterPurge -ne $beforeTrash - 1) { Fail "彻底删除后素材数 $afterPurge（删除前 $beforeTrash）" }
    Write-Ok "回收站: 删除/恢复/彻底删除（$beforeTrash → $afterPurge）"

    # 工作流导出 → 导入（单包 + 同名跳过）
    $wfBody = @{
        name = "Acceptance WF"
        doc  = @{ nodes = @(@{ id = "n1"; kind = "text"; prompt = "写 {{input.topic}}" }) }
    } | ConvertTo-Json -Depth 6
    $wfCreated = Invoke-SdwHttp -Rest -Method Post -Uri "http://127.0.0.1:$Port/api/v1/projects/$projectId/workflows" `
        -ContentType "application/json" -Body $wfBody
    $wfId = $wfCreated.data.id
    $bundle = Invoke-SdwHttp -Rest -Uri "http://127.0.0.1:$Port/api/v1/workflows/$wfId/export"
    if ($bundle.schema_version -ne 1) { Fail "工作流导出 schema_version=$($bundle.schema_version)" }
    $bundle.name = "Acceptance WF Imported"
    $importBody = $bundle | ConvertTo-Json -Depth 8
    $wfImported = Invoke-SdwHttp -Rest -Method Post -Uri "http://127.0.0.1:$Port/api/v1/projects/$projectId/workflows/import" `
        -ContentType "application/json" -Body $importBody
    if (@($wfImported.data.imported).Count -ne 1) { Fail "工作流导入 $(@($wfImported.data.imported).Count) 个" }
    $wfAgain = Invoke-SdwHttp -Rest -Method Post -Uri "http://127.0.0.1:$Port/api/v1/projects/$projectId/workflows/import" `
        -ContentType "application/json" -Body $importBody
    if (@($wfAgain.data.skipped).Count -ne 1) { Fail "工作流重复导入没有跳过" }
    Write-Ok "工作流导出/导入: 1 个 · 重复导入跳过 1 个"
} catch {
    Fail "API 数据链异常: $_"
}

# 8.5 SDW_TOKEN：回环打开 UI 时自动下发 Cookie，本机浏览器不再 401；
# 远程 LAN 仍必须自己带 Bearer。
Write-Step "SDW_TOKEN 验收"
$savedToken = $env:SDW_TOKEN
$env:SDW_TOKEN = "accept token;中文=1"
try {
    $script:StartedProcess = Start-Process -FilePath $Exe -ArgumentList "--service" -PassThru `
        -RedirectStandardOutput $script:StdoutLog -RedirectStandardError $script:StderrLog
    if (-not (Wait-HttpOk "http://127.0.0.1:$Port/health" $TimeoutSec)) {
        Fail "SDW_TOKEN 实例 /health 没起来"
    }

    # Cookie 只发给回环 UI；带 Cookie 的会话能调业务接口，未带仍然 401。
    $session = New-Object Microsoft.PowerShell.Commands.WebRequestSession
    $uiResp = Invoke-SdwHttp -Uri "http://127.0.0.1:$Port/ui/" -UseBasicParsing -WebSession $session
    if ([string]($uiResp.Headers["Set-Cookie"]) -notmatch "sdw_token=") {
        Fail "回环 /ui/ 没有下发 sdw_token Cookie"
    }
    $cookieProjects = Invoke-SdwHttp -Rest -Uri "http://127.0.0.1:$Port/api/v1/projects" -WebSession $session
    if (@($cookieProjects.data).Count -lt 1) { Fail "带 Cookie 会话列工程为空" }
    $cookieAssets = Invoke-SdwHttp -Rest -Uri "http://127.0.0.1:$Port/api/v1/projects/$projectId/assets" -WebSession $session
    if (@($cookieAssets.data).Count -lt 1) { Fail "带 Cookie 会话列素材为空" }
    $thumbResp = Invoke-SdwHttp -Uri "http://127.0.0.1:$Port/api/v1/assets/$($cookieAssets.data[0].id)/thumb?w=64" -UseBasicParsing -WebSession $session
    if ($thumbResp.StatusCode -ne 200) { Fail "带 Cookie 会话缩略图返回 $($thumbResp.StatusCode)" }
    $unauthorized = $false
    try {
        Invoke-SdwHttp -Uri "http://127.0.0.1:$Port/api/v1/projects" -UseBasicParsing | Out-Null
    }
    catch {
        $unauthorized = ($_.Exception.Response.StatusCode.value__ -eq 401)
    }
    if (-not $unauthorized) { Fail "没有 Cookie 时业务接口没有返回 401" }
    Write-Ok "token Cookie：API/缩略图 200，不带 Cookie 401"

    # curl.exe 直接发原始字节；Windows PowerShell 的 Invoke-SdwHttp -Rest 对 byte[]
    # 的 -Body 处理不可靠（会被当成文本），所以统一用 curl。
    $winCurl = Get-Command curl.exe -ErrorAction SilentlyContinue
    if (-not $winCurl) { Fail "Windows 没有 curl.exe，无法测原始字节边界" }
    $cookies = $session.Cookies.GetCookies([Uri]"http://127.0.0.1:$Port/")
    $cookieHeader = (($cookies | ForEach-Object { "$($_.Name)=$($_.Value)" }) -join "; ")
    if (-not $cookieHeader) {
        $rawCookie = [string]($uiResp.Headers["Set-Cookie"])
        if ($rawCookie -match "(sdw_token=[^;]+)") { $cookieHeader = $matches[1] }
    }

    # 中文文件名 + 新内容（避免哈希去重）应正常入库。
    $png1x1 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg=="
    $uniqueBytes = [byte[]]([Convert]::FromBase64String($png1x1)) + [byte[]](7, 8, 9)
    $unicodeFile = Join-Path $env:TEMP "sdw-unicode.png"
    [IO.File]::WriteAllBytes($unicodeFile, $uniqueBytes)
    $unicodeName = [Uri]::EscapeDataString("中文 素材(1).png")
    $unicodeRespFile = Join-Path $env:TEMP "sdw-unicode-resp.json"
    $unicodeStatus = [string](& $winCurl.Source -s -o $unicodeRespFile -w "%{http_code}" `
        -H "Content-Type: application/octet-stream" -b $cookieHeader `
        --data-binary "@$unicodeFile" `
        "http://127.0.0.1:$Port/api/v1/projects/$projectId/assets?filename=$unicodeName")
    Remove-Item $unicodeFile -ErrorAction SilentlyContinue
    if ($unicodeStatus -ne "201") { Fail "中文文件名上传返回 $unicodeStatus" }
    $uploaded = Get-Content $unicodeRespFile -Raw | ConvertFrom-Json
    if ($uploaded.data.kind -ne "image") { Fail "中文文件名素材类型是 $($uploaded.data.kind)" }
    if ($uploaded.data.rel_path -notmatch "\.png$") { Fail "中文文件名素材 rel_path 是 $($uploaded.data.rel_path)" }
    Write-Ok "中文文件名上传：$($uploaded.data.rel_path)"

    # 65MB 超过 64MB body limit：必须 413 而不是断连/500。
    $bigFile = Join-Path $env:TEMP "sdw-big-65mb.bin"
    $stream = [IO.File]::Open($bigFile, [IO.FileMode]::Create)
    $stream.SetLength(65MB)
    $stream.Close()
    $bigRespFile = Join-Path $env:TEMP "sdw-big-resp.json"
    $bigStatus = [string](& $winCurl.Source -s -o $bigRespFile -w "%{http_code}" -H "Expect:" `
        -H "Content-Type: application/octet-stream" -b $cookieHeader `
        --data-binary "@$bigFile" `
        "http://127.0.0.1:$Port/api/v1/projects/$projectId/assets?filename=big.bin")
    Remove-Item $bigFile -ErrorAction SilentlyContinue
    if ($bigStatus -ne "413") { Fail "65MB 上传返回 $bigStatus（期望 413）" }
    $bigRaw = ""
    if (Test-Path $bigRespFile) {
        $bigRaw = [string](Get-Content $bigRespFile -Raw -ErrorAction SilentlyContinue)
    }
    Remove-Item $bigRespFile -ErrorAction SilentlyContinue
    $bigBody = $null
    if ($bigRaw) {
        try { $bigBody = $bigRaw | ConvertFrom-Json } catch { }
    }
    if ($bigBody -and $bigBody.error -and $bigBody.error.code -ne "payload_too_large") {
        Fail "65MB 上传错误码是 $($bigBody.error.code)"
    }
    if ($bigBody) {
        Write-Ok "边界：65MB 上传被拒（413 payload_too_large）"
    } else {
        Write-Ok "边界：65MB 上传被拒（413；客户端提前断开，响应体为空）"
    }
}
finally {
    Stop-AcceptanceProcess
    Start-Sleep -Milliseconds 500
    $env:SDW_TOKEN = $savedToken
}

# 8.55 自动更新：安装包 .env 默认源 + UNC/本地清单 + Ed25519 签名 + SHA-256 校验。
$updateManifest = Join-Path $Artifacts "update-manifest.json"
$updatePubkey = Join-Path $Artifacts "update-pubkey.txt"
if ((Test-Path $updateManifest) -and (Test-Path $updatePubkey)) {
    Write-Step "自动更新验收"
    $savedHome = $env:SDW_HOME
    $savedUrl = $env:SDW_UPDATE_URL
    $savedKey = $env:SDW_UPDATE_PUBKEY
    $savedAllow = $env:SDW_UPDATE_ALLOW_HTTP
    $savedUnsigned = $env:SDW_UPDATE_ALLOW_UNSIGNED
    $savedSigner = $env:SDW_UPDATE_SIGNER_SHA256
    $updateHome = Join-Path $env:TEMP ("sdw-update-" + [Guid]::NewGuid().ToString("N").Substring(0, 8))
    New-Item -ItemType Directory -Force -Path $updateHome | Out-Null
    $env:SDW_HOME = $updateHome
    Remove-Item Env:SDW_UPDATE_ALLOW_HTTP -ErrorAction SilentlyContinue
    Remove-Item Env:SDW_UPDATE_ALLOW_UNSIGNED -ErrorAction SilentlyContinue
    Remove-Item Env:SDW_UPDATE_SIGNER_SHA256 -ErrorAction SilentlyContinue
    try {
        $savedEap = $ErrorActionPreference
        $ErrorActionPreference = "Continue"

        # 安装包 .env 默认源：把进程环境变量全部删掉，让 sdwd 从 exe 同目录 .env 读取。
        Remove-Item Env:SDW_UPDATE_URL -ErrorAction SilentlyContinue
        Remove-Item Env:SDW_UPDATE_PUBKEY -ErrorAction SilentlyContinue
        $envFile = Join-Path (Split-Path $Exe) ".env"
        $hasEnvUpdate = (Test-Path $envFile) -and ((Get-Content $envFile -Raw -ErrorAction SilentlyContinue) -match "SDW_UPDATE_URL=")
        if ($hasEnvUpdate) {
            $builtinRaw = ""
            $builtinExit = 1
            for ($attempt = 1; $attempt -le 3; $attempt++) {
                $builtinRaw = & $Exe update check 2>&1 | Out-String
                $builtinExit = $LASTEXITCODE
                if ($builtinExit -eq 0) { break }
                if ($attempt -lt 3) { Start-Sleep -Seconds 5 }
            }
            if ($builtinExit -ne 0) { Fail "安装包 .env 更新源 check 失败: $builtinRaw" }
            $builtin = $builtinRaw | ConvertFrom-Json
            if (-not $builtin.configured) { Fail "安装包 .env 更新源没有生效（configured=false）: $builtinRaw" }
            if (-not $builtin.latest_version) { Fail "安装包 .env 更新源没有返回 latest_version: $builtinRaw" }
            if ($builtin.current_version -ne $diag.data.version) {
                Fail "安装包 .env 更新源 current_version 与安装版本不一致: $($builtin.current_version) vs $($diag.data.version)"
            }
            Write-Ok "安装包 .env 更新源：$($builtin.current_version) -> $($builtin.latest_version)"
        } else {
            Write-Step "安装包未提供 .env 更新源，跳过默认源验收"
        }

        # 其余用例继续用本地清单 + 临时测试密钥，保证可复现。
        $env:SDW_UPDATE_URL = $updateManifest
        $env:SDW_UPDATE_PUBKEY = (Get-Content $updatePubkey -Raw).Trim()
        $checkRaw = & $Exe update check 2>&1 | Out-String
        $checkExit = $LASTEXITCODE
        $ErrorActionPreference = $savedEap
        if ($checkExit -ne 0) { Fail "update check 失败: $checkRaw" }
        $check = $checkRaw | ConvertFrom-Json
        if (-not $check.available) { Fail "update check 没发现新版本: $checkRaw" }
        if ($check.latest_version -ne "9.9.9") { Fail "update latest 不是 9.9.9: $checkRaw" }
        Write-Ok "update check：$($check.current_version) -> $($check.latest_version)"

        $ErrorActionPreference = "Continue"
        $applyRaw = & $Exe update apply --dry-run 2>&1 | Out-String
        $applyExit = $LASTEXITCODE
        $ErrorActionPreference = $savedEap
        if ($applyExit -ne 0) { Fail "update apply --dry-run 失败: $applyRaw" }
        $applyResult = $applyRaw | ConvertFrom-Json
        if (-not $applyResult.dry_run) { Fail "update apply 没有 dry_run 标记: $applyRaw" }
        if ($applyResult.signature -ne "unsigned") {
            Fail "未签名安装包 dry-run 签名状态不对: $applyRaw"
        }
        $downloaded = Get-ChildItem (Join-Path $updateHome "updates") -Filter "SDWorkflow-9.9.9-setup.exe" -ErrorAction SilentlyContinue |
            Select-Object -First 1
        if (-not $downloaded) { Fail "update apply 没有下载安装包" }
        Write-Ok "update apply --dry-run：下载并校验 $($downloaded.Length) 字节"

        # 缺签名
        $env:SDW_UPDATE_URL = Join-Path $Artifacts "update-manifest-nosig.json"
        if (Test-Path $env:SDW_UPDATE_URL) {
            $ErrorActionPreference = "Continue"
            $nosig = & $Exe update check 2>&1 | Out-String
            $nosigExit = $LASTEXITCODE
            $ErrorActionPreference = $savedEap
            if ($nosigExit -eq 0) { Fail "缺签名清单被接受" }
            if ($nosig -notmatch '"error_code"\s*:\s*"missing_signature"') {
                Fail "缺签名错误码不对: $nosig"
            }
            Write-Ok "缺签名清单被拒"
        }

        # 错误 sha256
        $env:SDW_UPDATE_URL = Join-Path $Artifacts "update-manifest-bad.json"
        if (Test-Path $env:SDW_UPDATE_URL) {
            $ErrorActionPreference = "Continue"
            $bad = & $Exe update apply --dry-run 2>&1 | Out-String
            $badExit = $LASTEXITCODE
            $ErrorActionPreference = $savedEap
            if ($badExit -eq 0) { Fail "错误 sha256 的安装包被接受" }
            if ($bad -notmatch "SHA-256") { Fail "错误 sha256 的提示不对: $bad" }
            Write-Ok "错误 SHA-256 被拒"
        }

        # 明文 http 默认拒绝
        $env:SDW_UPDATE_URL = "http://127.0.0.1:9/manifest.json"
        $ErrorActionPreference = "Continue"
        $http = & $Exe update check 2>&1 | Out-String
        $httpExit = $LASTEXITCODE
        $ErrorActionPreference = $savedEap
        if ($httpExit -eq 0) { Fail "明文 http 更新地址被接受" }
        if ($http -notmatch '"error_code"\s*:\s*"insecure_url"') {
            Fail "明文 http 错误码不对: $http"
        }
        Write-Ok "明文 http 更新地址默认被拒"

        # 未签名安装包：默认拒绝，且必须在启动安装器之前失败（exe 探针保持不变）。
        $env:SDW_UPDATE_URL = $updateManifest
        $exeHashBefore = (Get-FileHash $Exe -Algorithm SHA256).Hash
        $probe = [IO.File]::Open($Exe, [IO.FileMode]::Append)
        $probe.WriteByte(0x5A)
        $probe.Close()
        $probeHash = (Get-FileHash $Exe -Algorithm SHA256).Hash
        if ($probeHash -eq $exeHashBefore) { Fail "更新探针没有写进去" }

        $ErrorActionPreference = "Continue"
        $unsignedRaw = & $Exe update apply 2>&1 | Out-String
        $unsignedExit = $LASTEXITCODE
        $ErrorActionPreference = $savedEap
        if ($unsignedExit -eq 0) { Fail "未签名安装包被接受: $unsignedRaw" }
        if ($unsignedRaw -notmatch "Authenticode") {
            Fail "未签名安装包提示不对: $unsignedRaw"
        }
        Start-Sleep -Milliseconds 1500
        if ((Get-FileHash $Exe -Algorithm SHA256).Hash -ne $probeHash) {
            Fail "未签名安装包启动了安装器"
        }
        Write-Ok "未签名安装包默认被拒（Authenticode）"

        # 已签名安装包：指纹固定 + dry-run 报告 valid + 真实静默安装。
        $signedManifest = Join-Path $Artifacts "update-manifest-signed.json"
        $signedInstaller = Join-Path $Artifacts "SDWorkflow-setup-signed.exe"
        $signedInstall = $false
        if ((Test-Path $signedManifest) -and (Test-Path $signedInstaller)) {
            $signedSig = Get-AuthenticodeSignature -FilePath $signedInstaller
            if ($signedSig.Status -ne "Valid") {
                Fail "更新用安装包签名无效: $($signedSig.Status)"
            }
            $sha256 = [System.Security.Cryptography.SHA256]::Create()
            $signerThumb = -join ($sha256.ComputeHash($signedSig.SignerCertificate.RawData) |
                    ForEach-Object { $_.ToString("x2") })

            # 错误指纹：必须拒绝，且不启动安装器。
            $env:SDW_UPDATE_URL = $signedManifest
            $env:SDW_UPDATE_SIGNER_SHA256 = ("0" * 64)
            $ErrorActionPreference = "Continue"
            $pinRaw = & $Exe update apply --dry-run 2>&1 | Out-String
            $pinExit = $LASTEXITCODE
            $ErrorActionPreference = $savedEap
            if ($pinExit -eq 0) { Fail "错误签名指纹被接受: $pinRaw" }
            if ($pinRaw -notmatch "signer_mismatch") { Fail "错误签名指纹提示不对: $pinRaw" }
            Write-Ok "签名证书指纹不符被拒"

            # 正确指纹：dry-run 报告 Authenticode valid。
            $env:SDW_UPDATE_SIGNER_SHA256 = $signerThumb
            $ErrorActionPreference = "Continue"
            $dryRaw = & $Exe update apply --dry-run 2>&1 | Out-String
            $dryExit = $LASTEXITCODE
            $ErrorActionPreference = $savedEap
            if ($dryExit -ne 0) { Fail "已签名安装包 dry-run 失败: $dryRaw" }
            $dryResult = $dryRaw | ConvertFrom-Json
            if ($dryResult.signature -ne "valid") {
                Fail "已签名安装包签名状态不是 valid: $dryRaw"
            }
            Write-Ok "已签名安装包：Authenticode 有效（指纹匹配）"

            $signedInstall = $true
        }

        # 真实安装：安装器会 taskkill 本 CLI，所以不要依赖退出码/输出。
        if ($signedInstall) {
            $env:SDW_UPDATE_URL = $signedManifest
            $ErrorActionPreference = "Continue"
            $signedOut = & $Exe update apply 2>&1 | Out-String
            $ErrorActionPreference = $savedEap
            Write-Step ("update apply 输出: " + ($signedOut -replace "`r?`n", " "))
            if (-not (Wait-Until {
                        -not (Test-ProbeByte $Exe)
                    } 90 "update apply 安装完成")) {
                $procs = ((Get-Process -Name SDWorkflow, sdwd -ErrorAction SilentlyContinue |
                        ForEach-Object { "$($_.Id):$($_.Path)" }) -join " | ")
                $pkgs = (Get-ChildItem (Join-Path $updateHome "updates") -Filter "*.exe" -ErrorAction SilentlyContinue |
                        ForEach-Object { "$($_.Name):$($_.Length)" }) -join " | "
                $files = (Get-ChildItem $InstallDir -ErrorAction SilentlyContinue |
                        ForEach-Object { "$($_.Name):$($_.Length):$($_.LastWriteTime.ToString('HH:mm:ss'))" }) -join " | "
                $olds = (Get-ChildItem $InstallDir -Filter "*.old" -ErrorAction SilentlyContinue |
                        ForEach-Object { $_.Name }) -join ","
                Fail "已签名安装包没有完成安装（exe 仍是探针版本）；进程: $procs；已下载: $pkgs；目录: $files；old: $olds；hash=$(Get-FileHash $Exe -Algorithm SHA256 -ErrorAction SilentlyContinue).Hash；before=$exeHashBefore"
            }
            Start-Sleep -Milliseconds 2000
            Write-Ok "已签名安装包：静默安装成功"
            $autoStarted = Wait-Until {
                @(Get-CimInstance Win32_Process -Filter "Name='SDWorkflow.exe'" -ErrorAction SilentlyContinue |
                    Where-Object { $_.ExecutablePath -eq $DefaultExe }).Count -gt 0
            } 30 "update autostart"
            if (-not $autoStarted) { Fail "更新安装完成后没有自动启动新版本" }
            Write-Ok "更新安装完成后已自动启动 SDWorkflow.exe"
            Stop-AcceptanceProcess
        } else {
            # 没有测试签名包时，只验证测试开关能放行未签名安装包（日志会留痕）。
            $env:SDW_UPDATE_URL = $updateManifest
            $env:SDW_UPDATE_ALLOW_UNSIGNED = "1"
            $ErrorActionPreference = "Continue"
            $unsignedApply = & $Exe update apply 2>&1 | Out-String
            $ErrorActionPreference = $savedEap
            Write-Step ("update apply 输出: " + ($unsignedApply -replace "`r?`n", " "))
            if (-not (Wait-Until {
                        -not (Test-ProbeByte $Exe)
                    } 90 "update apply 安装完成")) {
                $procs = ((Get-Process -Name SDWorkflow, sdwd -ErrorAction SilentlyContinue |
                        ForEach-Object { "$($_.Id):$($_.Path)" }) -join " | ")
                # 诊断：手动同步跑一次下载下来的安装包，区分「没启动」和「启动了没装」。
                $pkg = Get-ChildItem (Join-Path $updateHome "updates") -Filter "*.exe" -ErrorAction SilentlyContinue |
                    Sort-Object LastWriteTime -Descending | Select-Object -First 1
                $manual = "n/a"
                if ($pkg) {
                    $run = Start-Process -FilePath $pkg.FullName -ArgumentList "/S" -Wait -PassThru
                    Start-Sleep 3
                    $manual = "manual_exit=$($run.ExitCode) restored=$((Get-FileHash $Exe -Algorithm SHA256).Hash -eq $exeHashBefore) pkg=$($pkg.FullName)"
                }
                Fail "update apply 没有完成安装（exe 仍是探针版本）；进程: $procs；$manual"
            }
            Start-Sleep -Milliseconds 2000
            Write-Ok "update apply（测试开关放行未签名）：静默安装成功"
            $autoStarted = Wait-Until {
                @(Get-CimInstance Win32_Process -Filter "Name='SDWorkflow.exe'" -ErrorAction SilentlyContinue |
                    Where-Object { $_.ExecutablePath -eq $DefaultExe }).Count -gt 0
            } 30 "update autostart"
            if (-not $autoStarted) { Fail "更新安装完成后没有自动启动新版本" }
            Write-Ok "更新安装完成后已自动启动 SDWorkflow.exe"
            Stop-AcceptanceProcess
        }
    }
    finally {
        $ErrorActionPreference = $savedEap
        $env:SDW_HOME = $savedHome
        $env:SDW_UPDATE_URL = $savedUrl
        $env:SDW_UPDATE_PUBKEY = $savedKey
        if ($null -eq $savedAllow) {
            Remove-Item Env:SDW_UPDATE_ALLOW_HTTP -ErrorAction SilentlyContinue
        } else {
            $env:SDW_UPDATE_ALLOW_HTTP = $savedAllow
        }
        if ($null -eq $savedUnsigned) {
            Remove-Item Env:SDW_UPDATE_ALLOW_UNSIGNED -ErrorAction SilentlyContinue
        } else {
            $env:SDW_UPDATE_ALLOW_UNSIGNED = $savedUnsigned
        }
        if ($null -eq $savedSigner) {
            Remove-Item Env:SDW_UPDATE_SIGNER_SHA256 -ErrorAction SilentlyContinue
        } else {
            $env:SDW_UPDATE_SIGNER_SHA256 = $savedSigner
        }
        Remove-Item -Recurse -Force $updateHome -ErrorAction SilentlyContinue
    }
} else {
    Write-Step "未提供更新清单/公钥，跳过自动更新验收"
}

# 8.56 客户端日志上传：安装包 .env 的 SDW_LOG_UPLOAD_URL/TOKEN → 本机 /srv/sdw-logs。
$envFileLog = Join-Path (Split-Path $Exe) ".env"
$hasEnvLog = (Test-Path $envFileLog) -and ((Get-Content $envFileLog -Raw -ErrorAction SilentlyContinue) -match "SDW_LOG_UPLOAD_TOKEN=")
if ($hasEnvLog) {
    Write-Step "客户端日志上传验收"
    Remove-Item Env:SDW_LOG_UPLOAD_URL -ErrorAction SilentlyContinue
    Remove-Item Env:SDW_LOG_UPLOAD_TOKEN -ErrorAction SilentlyContinue
    $savedLogEap = $ErrorActionPreference
    $logRaw = ""
    $logExit = 1
    for ($attempt = 1; $attempt -le 3; $attempt++) {
        $ErrorActionPreference = "Continue"
        $logRaw = & $Exe logs upload --note "acceptance smoke: $($env:COMPUTERNAME)" 2>&1 | Out-String
        $logExit = $LASTEXITCODE
        if ($logExit -eq 0) { break }
        if ($attempt -lt 3) { Start-Sleep -Seconds 5 }
    }
    $ErrorActionPreference = $savedLogEap
    if ($logExit -ne 0) { Fail "日志上传失败: $logRaw" }
    $logResult = $logRaw | ConvertFrom-Json
    if (-not $logResult.ok -or -not $logResult.id) {
        Fail "日志上传没有返回 id: $logRaw"
    }
    Write-Ok "日志上传：$($logResult.id)（$($logResult.bytes) 字节）"
} else {
    Write-Step "安装包未提供 .env 日志上传配置，跳过客户端日志上传验收"
}

# 8.6 启动失败诊断：端口被占 / 数据库损坏时后台服务必须非零退出并输出原因。
Write-Step "启动失败诊断验收"
$failHome = Join-Path $env:TEMP ("sdw-fail-" + [Guid]::NewGuid().ToString("N").Substring(0, 8))
New-Item -ItemType Directory -Force -Path $failHome | Out-Null
$occupy = New-Object System.Net.Sockets.TcpListener([System.Net.IPAddress]::Loopback, 8807)
$occupy.Start()
try {
    $env:SDW_HOME = $failHome
    $env:SDW_ADDR = "127.0.0.1:8807"
    $busyErr = Join-Path $env:TEMP "sdw-fail-stderr.log"
    $busy = Start-Process -FilePath $Exe -ArgumentList "--service" -PassThru `
        -RedirectStandardOutput (Join-Path $env:TEMP "sdw-fail-stdout.log") `
        -RedirectStandardError $busyErr
    if (-not $busy.WaitForExit(20000)) {
        try { Stop-Process -Id $busy.Id -Force -ErrorAction SilentlyContinue } catch { }
        Fail "端口被占用时服务没有在 20 秒内退出"
    }
    $busy.Refresh()
    if ($busy.ExitCode -eq 0) { Fail "端口被占用时退出码是 0" }
    $busyLog = if (Test-Path $busyErr) { Get-Content $busyErr -Raw -Encoding UTF8 } else { "" }
    if ([string]::IsNullOrWhiteSpace($busyLog)) { Fail "端口占用没有输出错误原因" }
    Write-Ok "端口占用：退出码 $($busy.ExitCode)，错误已输出"
}
finally {
    $occupy.Stop()
}

$brokenHome = Join-Path $env:TEMP ("sdw-broken-" + [Guid]::NewGuid().ToString("N").Substring(0, 8))
New-Item -ItemType Directory -Force -Path $brokenHome | Out-Null
Set-Content -Path (Join-Path $brokenHome "sdw.db") -Value "not a sqlite database" -NoNewline
$env:SDW_HOME = $brokenHome
$env:SDW_ADDR = "127.0.0.1:8808"
$brokenErr = Join-Path $env:TEMP "sdw-broken-stderr.log"
$broken = Start-Process -FilePath $Exe -ArgumentList "--service" -PassThru `
    -RedirectStandardOutput (Join-Path $env:TEMP "sdw-broken-stdout.log") `
    -RedirectStandardError $brokenErr
if (-not $broken.WaitForExit(40000)) {
    try { Stop-Process -Id $broken.Id -Force -ErrorAction SilentlyContinue } catch { }
    Fail "数据库损坏时服务没有在 40 秒内退出"
}
$broken.Refresh()
if ($broken.ExitCode -eq 0) { Fail "数据库损坏时退出码是 0" }
$brokenLog = if (Test-Path $brokenErr) { Get-Content $brokenErr -Raw -Encoding UTF8 } else { "" }
if ([string]::IsNullOrWhiteSpace($brokenLog)) { Fail "数据库损坏没有输出错误原因" }
Write-Ok "数据库损坏：退出码 $($broken.ExitCode)，错误已输出"

$env:SDW_HOME = $HomeDir
$env:SDW_ADDR = "127.0.0.1:$Port"
Remove-Item -Recurse -Force $failHome, $brokenHome -ErrorAction SilentlyContinue

# HTTPS：共享目录提供 tls-fullchain.pem/tls-privkey.pem 时，用真实证书验一次。
$tlsCertShare = Join-Path $Artifacts "tls-fullchain.pem"
$tlsKeyShare = Join-Path $Artifacts "tls-privkey.pem"
if ((Test-Path $tlsCertShare) -and (Test-Path $tlsKeyShare)) {
    Write-Step "Windows HTTPS 验收"
    $curl = Get-Command curl.exe -ErrorAction SilentlyContinue
    if (-not $curl) { Fail "Windows 没有 curl.exe，无法验证 HTTPS" }
    $tlsCert = Join-Path $env:TEMP "sdw-tls-cert.pem"
    $tlsKey = Join-Path $env:TEMP "sdw-tls-key.pem"
    Copy-Item $tlsCertShare $tlsCert -Force
    Copy-Item $tlsKeyShare $tlsKey -Force
    $tlsHome = Join-Path $env:TEMP ("sdw-tls-" + [Guid]::NewGuid().ToString("N").Substring(0, 8))
    New-Item -ItemType Directory -Force -Path $tlsHome | Out-Null
    $savedHome = $env:SDW_HOME
    $savedAddr = $env:SDW_ADDR
    $savedCert = $env:SDW_TLS_CERT
    $savedKey = $env:SDW_TLS_KEY
    $savedTlsAddr = $env:SDW_TLS_ADDR
    $env:SDW_HOME = $tlsHome
    $env:SDW_ADDR = "127.0.0.1:8803"
    $env:SDW_TLS_CERT = $tlsCert
    $env:SDW_TLS_KEY = $tlsKey
    $env:SDW_TLS_ADDR = "127.0.0.1:8444"
    $tlsProc = Start-Process -FilePath $Exe -PassThru `
        -RedirectStandardOutput (Join-Path $env:TEMP "sdw-tls-stdout.log") `
        -RedirectStandardError (Join-Path $env:TEMP "sdw-tls-stderr.log")
    try {
        if (-not (Wait-HttpOk "http://127.0.0.1:8803/health" 30)) {
            Fail "Windows TLS 实例 HTTP 没起来"
        }
        $health = Try-HttpsGet $curl.Source "https://${TlsHost}:8444/health"
        if (-not $health -or $health -notmatch '"status":"ok"') {
            Fail "Windows HTTPS /health 失败"
        }
        Write-Ok "Windows HTTPS /health 200（真实证书）"
        $uiText = Try-HttpsGet $curl.Source "https://${TlsHost}:8444/ui/"
        if (-not $uiText -or $uiText -notmatch 'id="root"') {
            Fail "Windows HTTPS /ui/ 失败"
        }
        Write-Ok "Windows HTTPS /ui/ 200"
    } finally {
        if ($tlsProc -and -not $tlsProc.HasExited) {
            Stop-Process -Id $tlsProc.Id -Force -ErrorAction SilentlyContinue
        }
        $env:SDW_HOME = $savedHome
        $env:SDW_ADDR = $savedAddr
        $env:SDW_TLS_CERT = $savedCert
        $env:SDW_TLS_KEY = $savedKey
        $env:SDW_TLS_ADDR = $savedTlsAddr
        Remove-Item -Recurse -Force $tlsHome -ErrorAction SilentlyContinue
        Remove-Item $tlsCert, $tlsKey -ErrorAction SilentlyContinue
    }
} else {
    Write-Step "未提供 TLS 证书，跳过 Windows HTTPS 验收"
}

# 自签 CA：--lan 没有外部证书时自动生成 CA + 叶子，/lan/info 指纹与 /lan/ca.pem 可下载。
Write-Step "自签 CA 验收"
$curlSelf = Get-Command curl.exe -ErrorAction SilentlyContinue
if ($curlSelf) {
    $selfHome = Join-Path $env:TEMP ("sdw-self-" + [Guid]::NewGuid().ToString("N").Substring(0, 8))
    New-Item -ItemType Directory -Force -Path $selfHome | Out-Null
    $saved = @{
        Home = $env:SDW_HOME; Addr = $env:SDW_ADDR; Token = $env:SDW_TOKEN
        SelfSigned = $env:SDW_TLS_SELF_SIGNED; TlsAddr = $env:SDW_TLS_ADDR
    }
    $env:SDW_HOME = $selfHome
    $env:SDW_ADDR = "127.0.0.1:8805"
    $env:SDW_TOKEN = "self-signed-token"
    $env:SDW_TLS_SELF_SIGNED = "1"
    $env:SDW_TLS_ADDR = "127.0.0.1:8446"
    $selfProc = Start-Process -FilePath $Exe -PassThru `
        -RedirectStandardOutput (Join-Path $env:TEMP "sdw-self-stdout.log") `
        -RedirectStandardError (Join-Path $env:TEMP "sdw-self-stderr.log")
    try {
        if (-not (Wait-HttpOk "http://127.0.0.1:8805/health" 30)) { Fail "自签实例 HTTP 没起来" }
        $info = Invoke-SdwHttp -Rest -Uri "http://127.0.0.1:8805/lan/info"
        if ($info.data.trust -ne "pin") { Fail "自签 /lan/info trust=$($info.data.trust)" }
        if (-not $info.data.fingerprint -or $info.data.fingerprint.Length -ne 64) {
            Fail "自签指纹不对: $($info.data.fingerprint)"
        }
        $caPath = Join-Path $selfHome "tls\ca.pem"
        if (-not (Test-Path $caPath)) { Fail "没有生成 $caPath" }
        $caText = & $curlSelf.Source -fsS "http://127.0.0.1:8805/lan/ca.pem" 2>$null
        if (($caText -join "`n") -notmatch "BEGIN CERTIFICATE") { Fail "/lan/ca.pem 内容不对" }
        # Windows 的 curl 走 schannel；本地 CA 没有吊销信息，必须关吊销检查。
        $health = & $curlSelf.Source -fsS --ssl-no-revoke --cacert $caPath "https://localhost:8446/health" 2>$null
        if ($LASTEXITCODE -ne 0 -or ($health -join "") -notmatch '"status":"ok"') {
            Fail "自签 HTTPS /health 失败（curl=$LASTEXITCODE）"
        }
        Write-Ok "自签 CA：指纹 $($info.data.fingerprint.Substring(0,12))… · HTTPS 校验通过 · CA 可下载"
    } finally {
        if ($selfProc -and -not $selfProc.HasExited) {
            Stop-Process -Id $selfProc.Id -Force -ErrorAction SilentlyContinue
        }
        $env:SDW_HOME = $saved.Home
        $env:SDW_ADDR = $saved.Addr
        $env:SDW_TOKEN = $saved.Token
        $env:SDW_TLS_SELF_SIGNED = $saved.SelfSigned
        $env:SDW_TLS_ADDR = $saved.TlsAddr
        Remove-Item -Recurse -Force $selfHome -ErrorAction SilentlyContinue
    }
} else {
    Write-Step "没有 curl.exe，跳过自签 CA 验收"
}

# 8.7 覆盖安装：应用正在运行时直接 /S 覆盖，不能卡住，也不能静默跳过被占用的 exe。
if (-not $SkipInstall -and $Setup -ne "" -and (Test-Path $Setup)) {
    Write-Step "覆盖安装验收（应用运行中）"
    $env:SDW_HOME = $HomeDir
    $env:SDW_ADDR = "127.0.0.1:$Port"
    # 在 exe 末尾加 1 字节做“升级探针”：安装成功后哈希必须回到原值。
    # 这样能区分“真的替换了”和“文件被占用所以静默跳过”。
    $exeHashBefore = (Get-FileHash $Exe -Algorithm SHA256).Hash
    $defaultHashBefore = (Get-FileHash $DefaultExe -Algorithm SHA256).Hash
    $probe = [IO.File]::Open($Exe, [IO.FileMode]::Append)
    $probe.WriteByte(0x5A)
    $probe.Close()
    $probeDefault = [IO.File]::Open($DefaultExe, [IO.FileMode]::Append)
    $probeDefault.WriteByte(0x5A)
    $probeDefault.Close()
    if (((Get-FileHash $Exe -Algorithm SHA256).Hash -eq $exeHashBefore) -or
        ((Get-FileHash $DefaultExe -Algorithm SHA256).Hash -eq $defaultHashBefore)) {
        Fail "升级探针没有写进去"
    }
    $script:StartedProcess = Start-Process -FilePath $Exe -ArgumentList "--service" -PassThru `
        -RedirectStandardOutput $script:StdoutLog -RedirectStandardError $script:StderrLog
    if (-not (Wait-HttpOk "http://127.0.0.1:$Port/health" $TimeoutSec)) {
        Fail "覆盖安装前实例没起来"
    }
    $oldApp = $script:StartedProcess
    $upgrade = Start-Process -FilePath $Setup -ArgumentList "/S" -PassThru
    if (-not $upgrade.WaitForExit(180000)) {
        try { Stop-Process -Id $upgrade.Id -Force -ErrorAction SilentlyContinue } catch { }
        Fail "覆盖安装 180 秒没结束（可能卡在运行中的 exe 上）"
    }
    $upgrade.Refresh()
    if ($upgrade.ExitCode -ne 0) { Fail "覆盖安装退出码 $($upgrade.ExitCode)" }
    if ($oldApp -and -not $oldApp.HasExited -and -not $oldApp.WaitForExit(15000)) {
        Fail "覆盖安装后旧进程仍在运行"
    }
    # 探针字节是最可靠的信号：换包/换构建时哈希会变，但 0x5A 必须消失。
    if ((Test-ProbeByte $Exe) -or (Test-ProbeByte $DefaultExe)) {
        $olds = (Get-ChildItem $InstallDir -Filter "*.old" -ErrorAction SilentlyContinue |
                ForEach-Object { "$($_.Name):$($_.Length)" }) -join ","
        Fail "覆盖安装没有替换正在运行的 exe（探针字节仍在，文件被跳过）；old: $olds"
    }
    Stop-AcceptanceProcess
    Start-Sleep -Milliseconds 800
    $script:StartedProcess = Start-Process -FilePath $Exe -ArgumentList "--service" -PassThru `
        -RedirectStandardOutput $script:StdoutLog -RedirectStandardError $script:StderrLog
    if (-not (Wait-HttpOk "http://127.0.0.1:$Port/health" 60)) {
        Fail "覆盖安装后重新启动失败（新 exe 可能被写坏）"
    }
    Write-Ok "覆盖安装：运行中的 exe 被真正替换，重启正常"
    Stop-AcceptanceProcess
    Start-Sleep -Milliseconds 500
}

if (-not $SkipUiTest) {
    Write-Step "Rune 原生 UI 验收（ux-gui-test.ps1）"
    Stop-AcceptanceProcess
    $uxScript = Join-Path $PSScriptRoot "ux-gui-test.ps1"
    if (-not (Test-Path $uxScript)) { Fail "缺少 Rune 原生 UI 验收脚本 $uxScript" }
    $uxResult = Join-Path $Artifacts "RESULT_uxgui.json"
    & powershell.exe -NoProfile -ExecutionPolicy Bypass -File $uxScript `
        -SkipInstall -InstallDir $InstallDir -Artifacts $Artifacts `
        -ResultPath $uxResult -TimeoutSec $TimeoutSec
    if ($LASTEXITCODE -ne 0) {
        Fail "Rune 原生 UI 验收失败（退出码 $LASTEXITCODE，结果 $uxResult）"
    }
    Write-Ok "Rune 原生 UI 验收通过"
}

Write-Step "清理"
Stop-AcceptanceProcess
Start-Sleep -Milliseconds 500

if (-not $KeepHome -and (Test-Path $HomeDir)) {
    Remove-Item -Recurse -Force $HomeDir -ErrorAction SilentlyContinue
}

if (-not $SkipUninstall -and -not $SkipInstall) {
    $uninstaller = Join-Path $InstallDir "Uninstall.exe"
    if (Test-Path $uninstaller) {
        Write-Step "静默卸载（应用运行中）"
        $env:SDW_HOME = $HomeDir
        $env:SDW_ADDR = "127.0.0.1:$Port"
        $script:StartedProcess = Start-Process -FilePath $Exe -ArgumentList "--service" -PassThru `
            -RedirectStandardOutput $script:StdoutLog -RedirectStandardError $script:StderrLog
        if (-not (Wait-HttpOk "http://127.0.0.1:$Port/health" $TimeoutSec)) {
            Fail "卸载前实例没起来"
        }
        $uninstallApp = $script:StartedProcess
        Start-Process -FilePath $uninstaller -ArgumentList "/S" -Wait | Out-Null
        if (-not $uninstallApp.HasExited -and -not $uninstallApp.WaitForExit(15000)) {
            Fail "卸载没有关闭运行中的实例"
        }
        for ($i = 0; $i -lt 20; $i++) {
            if (-not (Test-Path $Exe) -and -not (Test-Path $DefaultExe)) { break }
            Start-Sleep -Milliseconds 500
        }
        if ((Test-Path $Exe) -or (Test-Path $DefaultExe)) { Fail "卸载后 exe 仍在（文件被占用）" }
        Write-Ok "卸载完成（运行中的实例已被关闭）"
    }
}
if (-not $KeepHome -and (Test-Path $HomeDir)) {
    Remove-Item -Recurse -Force $HomeDir -ErrorAction SilentlyContinue
}

Restore-Env
Copy-AcceptanceLogs
Write-Step "ACCEPTANCE PASS"
Save-Result $true ""
exit 0
