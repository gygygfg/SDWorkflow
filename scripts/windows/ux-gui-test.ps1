<#
.SYNOPSIS
Windows 原生桌面端全组件 GUI/UX 验收（Rune 原生窗口，使用 Windows UI Automation 真实操作）。

.DESCRIPTION
1. 静默安装安装包，校验安装文件、快捷方式、运行依赖。
2. 启动默认入口 SDWorkflow.exe（自动拉起 sdwd.exe --service），用 UIA 操作界面：
   文件 / 剪辑 / P 图 / 时间轴 / 审阅 / 任务 / 3D 白模 / 素材源 / 平台 / 导出 /
   配置（10 个分类）/ Agent 栏 / 托盘 / 单实例 / 退出行为。
3. 测试数据：只在测试环境通过接口预置少量图片/音频素材与角色卡，其它业务动作都通过 GUI 完成。
4. 全程监控可见控制台窗口（命令行闪烁应为 0）。

用法（ebk 或本机）：
  powershell -ExecutionPolicy Bypass -File scripts\windows\ux-gui-test.ps1 `
      -Setup .\dist\windows\SDWorkflow-*-setup.exe -Artifacts .\dist\ux-gui
#>

[CmdletBinding()]
param(
    [string]$Setup = "",
    [string]$InstallDir = "",
    [int]$Port = 18877,
    [string]$DataHome = "",
    [string]$Artifacts = "",
    [string]$ResultPath = "",
    [int]$TimeoutSec = 120,
    [switch]$SkipInstall,
    [switch]$KeepHome
)

$ErrorActionPreference = "Stop"
try { [Console]::OutputEncoding = [System.Text.Encoding]::UTF8 } catch { }

$script:Share = $Artifacts
if (-not $script:Share) {
    $script:Repo = ""
    try { $script:Repo = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path } catch { }
    if ($script:Repo) { $script:Share = Join-Path $script:Repo "dist\ux-gui" } else { $script:Share = Join-Path $env:TEMP "sdw-ux-gui" }
}
try { [IO.Directory]::CreateDirectory($script:Share) | Out-Null } catch { }
if (-not $ResultPath) { $ResultPath = Join-Path $script:Share "RESULT_uxgui.json" }

$script:LogPath = Join-Path $script:Share "ux-gui.log"
$script:Checks = New-Object System.Collections.ArrayList
$script:Failures = New-Object System.Collections.ArrayList
$script:Metrics = [ordered]@{}
$script:Hwnd = [IntPtr]::Zero
$script:Root = $null
$script:App = $null
$script:InstallDir = $InstallDir
$script:DefaultExe = ""
$script:ServiceExe = ""
$script:Base = "http://127.0.0.1:$Port"
$script:WatchStarted = $false
$script:WatchStopped = $false
$script:SavedEnv = @{}

function Log([string]$msg) {
    $line = "[{0:HH:mm:ss}] {1}" -f (Get-Date), $msg
    Write-Host $line
    try { [IO.File]::AppendAllText($script:LogPath, $line + "`r`n", (New-Object System.Text.UTF8Encoding -ArgumentList @($false))) } catch { }
}

function Save-Result([bool]$passed, [string]$message) {
    $payload = [ordered]@{
        status = $(if ($passed) { "pass" } else { "fail" })
        at     = (Get-Date).ToString("o")
        host   = $env:COMPUTERNAME
        user   = $env:USERNAME
    }
    if ($message) {
        $payload["error_b64"] = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($message))
    }
    try {
        $json = $payload | ConvertTo-Json -Compress
        [IO.File]::WriteAllText($ResultPath, $json, (New-Object System.Text.UTF8Encoding -ArgumentList @($false)))
    } catch { }
}

function Save-Detail {
    $payload = [ordered]@{
        status   = $(if ($script:Failures.Count -eq 0) { "pass" } else { "fail" })
        at       = (Get-Date).ToString("o")
        metrics  = $script:Metrics
        failures = @($script:Failures)
        checks   = @($script:Checks)
    }
    try {
        $json = $payload | ConvertTo-Json -Depth 8
        [IO.File]::WriteAllText((Join-Path $script:Share "ux-detail.json"), $json, (New-Object System.Text.UTF8Encoding -ArgumentList @($false)))
    } catch { }
}

function Add-Check([string]$name, [bool]$ok, [string]$detail) {
    [void]$script:Checks.Add([ordered]@{ name = $name; status = $(if ($ok) { "pass" } else { "fail" }); detail = $detail })
    if (-not $ok) { [void]$script:Failures.Add("${name}: $detail") }
}

function Run-Check([string]$name, [scriptblock]$body) {
    Log "CHECK $name"
    try {
        & $body
        Add-Check $name $true ""
        Log "  PASS $name"
    } catch {
        $detail = $_.Exception.Message + " (line=" + $_.InvocationInfo.ScriptLineNumber + ")"
        Log "  FAIL ${name}: $detail"
        try { Save-Screen ("ux-fail-" + ($name -replace '[^A-Za-z0-9\u4e00-\u9fff]', '_') + ".png") } catch { }
        Add-Check $name $false $detail
    }
}

function Assert([bool]$condition, [string]$message) {
    if (-not $condition) { throw $message }
}

Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
public static class UxNative {
    static volatile bool watching = false;
    static int maxConsoles = 0;
    static Thread watchThread = null;
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags, int dx, int dy, int data, UIntPtr extra);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint msg, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
    [DllImport("kernel32.dll")] public static extern IntPtr GetConsoleWindow();
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassNameW(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc cb, IntPtr p);
    delegate bool EnumProc(IntPtr h, IntPtr p);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    public static int CountVisibleConsoles() {
        int count = 0;
        EnumWindows(delegate(IntPtr h, IntPtr p) {
            if (!IsWindowVisible(h)) return true;
            var sb = new StringBuilder(64);
            GetClassNameW(h, sb, sb.Capacity);
            string c = sb.ToString();
            if (c == "ConsoleWindowClass" || c == "CASCADIA_HOSTING_WINDOW_CLASS") count++;
            return true;
        }, IntPtr.Zero);
        return count;
    }
    public static void StartConsoleWatch() {
        maxConsoles = CountVisibleConsoles();
        watching = true;
        watchThread = new Thread(delegate() {
            while (watching) {
                int c = CountVisibleConsoles();
                if (c > maxConsoles) maxConsoles = c;
                Thread.Sleep(5);
            }
        });
        watchThread.IsBackground = true;
        watchThread.Start();
    }
    public static int StopConsoleWatch() {
        watching = false;
        if (watchThread != null) { watchThread.Join(1000); watchThread = null; }
        return maxConsoles;
    }
    public static int CountDiff(byte[] a, byte[] b, int width, int height, int stride) {
        int count = 0;
        for (int y = 0; y < height; y++) {
            int off = y * stride;
            for (int x = 0; x < width * 4; x += 4) {
                if (a[off + x] != b[off + x] || a[off + x + 1] != b[off + x + 1] || a[off + x + 2] != b[off + x + 2]) {
                    count++;
                }
            }
        }
        return count;
    }
}
"@

# ---------------------------------------------------------------- 截图 / 鼠标
function Capture-Screen([string]$name) {
    $bounds = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bmp = New-Object System.Drawing.Bitmap -ArgumentList @($bounds.Width, $bounds.Height)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen($bounds.Location, [System.Drawing.Point]::Empty, $bounds.Size)
    $g.Dispose()
    $path = Join-Path $script:Share $name
    $bmp.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
    return $bmp
}

function Save-Screen([string]$name) {
    try {
        $bmp = Capture-Screen $name
        $bmp.Dispose()
        Log "  screenshot $name"
    } catch {
        Log "  screenshot $name failed: $($_.Exception.Message)"
    }
}

function Get-ImageDiff([System.Drawing.Bitmap]$before, [System.Drawing.Bitmap]$after) {
    $w = [Math]::Min($before.Width, $after.Width)
    $h = [Math]::Min($before.Height, $after.Height)
    $rect = New-Object System.Drawing.Rectangle -ArgumentList @(0, 0, $w, $h)
    $da = $before.LockBits($rect, [System.Drawing.Imaging.ImageLockMode]::ReadOnly, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $db = $after.LockBits($rect, [System.Drawing.Imaging.ImageLockMode]::ReadOnly, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $stride = [Math]::Abs($da.Stride)
    $len = $stride * $h
    $ba = New-Object byte[] $len
    $bb = New-Object byte[] $len
    [System.Runtime.InteropServices.Marshal]::Copy($da.Scan0, $ba, 0, $len)
    [System.Runtime.InteropServices.Marshal]::Copy($db.Scan0, $bb, 0, $len)
    $before.UnlockBits($da)
    $after.UnlockBits($db)
    return [UxNative]::CountDiff($ba, $bb, $w, $h, $stride)
}

# ---------------------------------------------------------------- HTTP / API（只做数据夹具与结果核对）
function Api-Raw([string]$method, [string]$path, $body = $null, [string]$contentType = "application/json; charset=utf-8") {
    $uri = $script:Base + $path
    $lastErr = ""
    for ($i = 0; $i -lt 4; $i++) {
        try {
            $params = @{
                Uri             = $uri
                Method          = $method
                UseBasicParsing = $true
                TimeoutSec      = 20
            }
            if ($null -ne $body) {
                if ($body -is [string]) {
                    $params["Body"] = $body
                } else {
                    $params["Body"] = ($body | ConvertTo-Json -Depth 12 -Compress)
                }
                $params["ContentType"] = $contentType
            }
            $resp = Invoke-WebRequest @params
            $text = ""
            try {
                if ($null -ne $resp.RawContentStream) {
                    $text = [Text.Encoding]::UTF8.GetString($resp.RawContentStream.ToArray())
                }
            } catch { }
            if (-not $text) { $text = [string]$resp.Content }
            if ($text) { return ($text | ConvertFrom-Json) }
            return $null
        } catch {
            $lastErr = $_.Exception.Message
            Start-Sleep -Milliseconds (150 * ($i + 1))
        }
    }
    throw "API $method $path failed: $lastErr"
}

function Api-GetData([string]$path) {
    $r = Api-Raw "GET" $path
    if ($null -eq $r) { return $null }
    return $r.data
}

function Api-PostData([string]$path, $body) {
    $r = Api-Raw "POST" $path $body
    if ($null -eq $r) { return $null }
    return $r.data
}

function Api-PatchData([string]$path, $body) {
    $r = Api-Raw "PATCH" $path $body
    if ($null -eq $r) { return $null }
    return $r.data
}

function Api-UploadAsset([string]$projectId, [string]$filename, [string]$filePath) {
    $uri = $script:Base + "/api/v1/projects/$projectId/assets?filename=" + [uri]::EscapeDataString($filename)
    $lastErr = ""
    for ($i = 0; $i -lt 4; $i++) {
        try {
            $resp = Invoke-WebRequest -Uri $uri -Method Post -ContentType "application/octet-stream" -InFile $filePath -UseBasicParsing -TimeoutSec 30
            $text = ""
            try {
                if ($null -ne $resp.RawContentStream) {
                    $text = [Text.Encoding]::UTF8.GetString($resp.RawContentStream.ToArray())
                }
            } catch { }
            if (-not $text) { $text = [string]$resp.Content }
            return ($text | ConvertFrom-Json).data
        } catch {
            $lastErr = $_.Exception.Message
            Start-Sleep -Milliseconds (200 * ($i + 1))
        }
    }
    throw "upload $filename failed: $lastErr"
}

function Wait-Until([scriptblock]$condition, [double]$seconds, [string]$label) {
    $deadline = (Get-Date).AddSeconds($seconds)
    while ((Get-Date) -lt $deadline) {
        try {
            if (& $condition) { return $true }
        } catch { }
        Start-Sleep -Milliseconds 150
    }
    Log "  wait timeout: $label"
    return $false
}

function Wait-Api([string]$path, [scriptblock]$condition, [double]$seconds, [string]$label) {
    $deadline = (Get-Date).AddSeconds($seconds)
    $last = $null
    while ((Get-Date) -lt $deadline) {
        try {
            $last = Api-GetData $path
            if (& $condition $last) { return $last }
        } catch { }
        Start-Sleep -Milliseconds 250
    }
    throw "API wait timeout: $label (last=$($last | ConvertTo-Json -Depth 5 -Compress))"
}

# ---------------------------------------------------------------- UIA 操作
function Refresh-Root {
    $script:Root = [System.Windows.Automation.AutomationElement]::FromHandle($script:Hwnd)
}

function Get-UiElement([string]$id, [double]$timeoutSec = 0) {
    $deadline = (Get-Date).AddSeconds($timeoutSec)
    while ($true) {
        try {
            if ($null -eq $script:Root) { Refresh-Root }
            $cond = New-Object System.Windows.Automation.PropertyCondition(
                [System.Windows.Automation.AutomationElement]::AutomationIdProperty, $id)
            $el = $script:Root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $cond)
            if ($null -ne $el) { return $el }
        } catch {
            $script:Root = $null
        }
        if ((Get-Date) -ge $deadline) { return $null }
        Start-Sleep -Milliseconds 100
    }
}

function Find-UiByPrefix([string]$prefix, [double]$timeoutSec = 0, [string[]]$exclude = @()) {
    $deadline = (Get-Date).AddSeconds($timeoutSec)
    while ($true) {
        try {
            if ($null -eq $script:Root) { Refresh-Root }
            $all = $script:Root.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition)
            foreach ($el in $all) {
                try {
                    $aid = [string]$el.Current.AutomationId
                    if ($aid.StartsWith($prefix) -and -not ($exclude -contains $aid)) { return $el }
                } catch { }
            }
        } catch {
            $script:Root = $null
        }
        if ((Get-Date) -ge $deadline) { return $null }
        Start-Sleep -Milliseconds 120
    }
}

function Get-UiNames {
    $names = New-Object System.Collections.ArrayList
    try {
        if ($null -eq $script:Root) { Refresh-Root }
        $all = $script:Root.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition)
        foreach ($el in $all) {
            try {
                $n = [string]$el.Current.Name
                if ($n) { [void]$names.Add($n) }
            } catch { }
        }
    } catch {
        $script:Root = $null
    }
    return @($names)
}

function Get-UiTextBlob {
    return ((Get-UiNames) -join "`n")
}

function Wait-UiText([string]$text, [double]$timeoutSec = 10) {
    $deadline = (Get-Date).AddSeconds($timeoutSec)
    while ((Get-Date) -lt $deadline) {
        $blob = Get-UiTextBlob
        if ($blob.Contains($text)) { return $true }
        Start-Sleep -Milliseconds 180
    }
    return $false
}

function Assert-UiText([string]$text, [double]$timeoutSec = 10) {
    if (-not (Wait-UiText $text $timeoutSec)) {
        $names = (Get-UiNames) | Select-Object -First 80
        throw "UI text not found: [$text]; names=$($names -join ' | ')"
    }
}

function Assert-UiId([string]$id, [double]$timeoutSec = 8) {
    $el = Get-UiElement $id $timeoutSec
    if ($null -eq $el) { throw "UI element not found: $id" }
    return $el
}

function Get-UiName([string]$id, [double]$timeoutSec = 5) {
    $el = Get-UiElement $id $timeoutSec
    if ($null -eq $el) { throw "UI element not found: $id" }
    return [string]$el.Current.Name
}

function Get-UiValue([string]$id, [double]$timeoutSec = 5) {
    $el = Get-UiElement $id $timeoutSec
    if ($null -eq $el) { throw "UI element not found: $id" }
    $pat = $null
    if (-not $el.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref]$pat)) {
        throw "UI element has no ValuePattern: $id"
    }
    return [string]$pat.Current.Value
}

function Invoke-Element($el, [string]$id) {
    $cur = $el.Current
    if (-not $cur.IsEnabled) { throw "UI disabled: $id" }
    $pat = $null
    if ($el.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$pat)) {
        $pat.Invoke()
        Start-Sleep -Milliseconds 220
        return
    }
    $r = $cur.BoundingRectangle
    if ($r.Width -le 0 -or $r.Height -le 0) { throw "UI element has no bounds: $id" }
    [void][UxNative]::SetForegroundWindow($script:Hwnd)
    Start-Sleep -Milliseconds 80
    $x = [int]($r.X + $r.Width / 2)
    $y = [int]($r.Y + $r.Height / 2)
    [void][UxNative]::SetCursorPos($x, $y)
    Start-Sleep -Milliseconds 100
    [UxNative]::mouse_event(0x0002, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 40
    [UxNative]::mouse_event(0x0004, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 220
}

function Invoke-Ui([string]$id, [double]$timeoutSec = 8) {
    $deadline = (Get-Date).AddSeconds($timeoutSec)
    $last = "not found"
    while ((Get-Date) -lt $deadline) {
        $el = Get-UiElement $id 0.35
        if ($null -ne $el) {
            try {
                if ($el.Current.IsEnabled) {
                    Invoke-Element $el $id
                    return
                }
                $last = "disabled (name=" + [string]$el.Current.Name + ")"
            } catch {
                $last = $_.Exception.Message
            }
        }
        Start-Sleep -Milliseconds 120
    }
    throw "Invoke-Ui failed: $id ($last)"
}

function Set-UiText([string]$id, [string]$value, [double]$timeoutSec = 8) {
    $deadline = (Get-Date).AddSeconds($timeoutSec)
    $last = "not found"
    while ((Get-Date) -lt $deadline) {
        $el = Get-UiElement $id 0.35
        if ($null -ne $el) {
            try {
                $pat = $null
                if ($el.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref]$pat)) {
                    $pat.SetValue($value)
                    Start-Sleep -Milliseconds 180
                    try {
                        if ([string]$pat.Current.Value -eq $value) { return }
                    } catch { return }
                    $last = "value mismatch"
                } else {
                    $last = "no ValuePattern"
                }
                # 兜底：真实点击后粘贴（中文用剪贴板）
                $r = $el.Current.BoundingRectangle
                [void][UxNative]::SetForegroundWindow($script:Hwnd)
                [void][UxNative]::SetCursorPos([int]($r.X + $r.Width / 2), [int]($r.Y + $r.Height / 2))
                Start-Sleep -Milliseconds 100
                [UxNative]::mouse_event(0x0002, 0, 0, 0, [UIntPtr]::Zero)
                [UxNative]::mouse_event(0x0004, 0, 0, 0, [UIntPtr]::Zero)
                Start-Sleep -Milliseconds 120
                Set-Clipboard -Value $value
                [System.Windows.Forms.SendKeys]::SendWait("^a")
                Start-Sleep -Milliseconds 60
                [System.Windows.Forms.SendKeys]::SendWait("^v")
                Start-Sleep -Milliseconds 220
                return
            } catch {
                $last = $_.Exception.Message
            }
        }
        Start-Sleep -Milliseconds 120
    }
    throw "Set-UiText failed: $id ($last)"
}

function Set-ScrollPercent([string]$id, [double]$percent) {
    $el = Get-UiElement $id 1.5
    if ($null -eq $el) { return $false }
    $pat = $null
    try {
        if ($el.TryGetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern, [ref]$pat)) {
            $pat.SetScrollPercent(-1.0, $percent)
            Start-Sleep -Milliseconds 260
            return $true
        }
    } catch { }
    return $false
}

function Get-ScrollPercent([string]$id) {
    $el = Get-UiElement $id 1.5
    if ($null -eq $el) { return -1.0 }
    $pat = $null
    try {
        if ($el.TryGetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern, [ref]$pat)) {
            return [double]$pat.Current.VerticalScrollPercent
        }
    } catch { }
    return -1.0
}

function Find-UiScrolling([string]$paneId, [string]$id, [double]$timeoutSec = 8) {
    $deadline = (Get-Date).AddSeconds($timeoutSec)
    $steps = @(0.0, 25.0, 50.0, 75.0, 100.0)
    while ((Get-Date) -lt $deadline) {
        foreach ($p in $steps) {
            [void](Set-ScrollPercent $paneId $p)
            $el = Get-UiElement $id 0.18
            if ($null -ne $el) { return $el }
        }
        Start-Sleep -Milliseconds 100
    }
    return $null
}

function Find-UiByPrefixScrolling([string]$paneId, [string]$prefix, [double]$timeoutSec = 8, [string[]]$exclude = @()) {
    $deadline = (Get-Date).AddSeconds($timeoutSec)
    $steps = @(0.0, 25.0, 50.0, 75.0, 100.0)
    while ((Get-Date) -lt $deadline) {
        foreach ($p in $steps) {
            [void](Set-ScrollPercent $paneId $p)
            $el = Find-UiByPrefix $prefix 0.18 $exclude
            if ($null -ne $el) { return $el }
        }
        Start-Sleep -Milliseconds 100
    }
    return $null
}

function Invoke-UiScrolling([string]$paneId, [string]$id, [double]$timeoutSec = 10) {
    $deadline = (Get-Date).AddSeconds($timeoutSec)
    while ((Get-Date) -lt $deadline) {
        $el = Find-UiScrolling $paneId $id 1.2
        if ($null -ne $el) {
            try {
                if ($el.Current.IsEnabled) {
                    Invoke-Element $el $id
                    return
                }
            } catch { }
        }
        Start-Sleep -Milliseconds 150
    }
    throw "Invoke-UiScrolling failed: $id"
}

function Wait-UiTextScrolling([string]$paneId, [string]$text, [double]$timeoutSec = 10) {
    $deadline = (Get-Date).AddSeconds($timeoutSec)
    $steps = @(0.0, 25.0, 50.0, 75.0, 100.0)
    while ((Get-Date) -lt $deadline) {
        foreach ($p in $steps) {
            [void](Set-ScrollPercent $paneId $p)
            if ((Get-UiTextBlob).Contains($text)) { return $true }
        }
        Start-Sleep -Milliseconds 120
    }
    return $false
}

function Click-ScreenPoint([int]$x, [int]$y) {
    [void][UxNative]::SetForegroundWindow($script:Hwnd)
    [void][UxNative]::SetCursorPos($x, $y)
    Start-Sleep -Milliseconds 120
    [UxNative]::mouse_event(0x0002, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 40
    [UxNative]::mouse_event(0x0004, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 180
}

# ---------------------------------------------------------------- 夹具生成
function New-TestPng([string]$path, [int]$w, [int]$h, [string]$hex1, [string]$hex2, [string]$label) {
    $c1 = [System.Drawing.ColorTranslator]::FromHtml($hex1)
    $c2 = [System.Drawing.ColorTranslator]::FromHtml($hex2)
    $bmp = New-Object System.Drawing.Bitmap -ArgumentList @($w, $h)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $rect = New-Object System.Drawing.Rectangle -ArgumentList @(0, 0, $w, $h)
    $brush = New-Object System.Drawing.Drawing2D.LinearGradientBrush -ArgumentList @($rect, $c1, $c2, 35.0)
    $g.FillRectangle($brush, $rect)
    $pen = New-Object System.Drawing.Pen -ArgumentList @([System.Drawing.Color]::White, 6)
    $g.DrawRectangle($pen, 18, 18, $w - 36, $h - 36)
    $font = New-Object System.Drawing.Font -ArgumentList @("Arial", 34, [System.Drawing.FontStyle]::Bold)
    $g.DrawString($label, $font, [System.Drawing.Brushes]::White, 28, [int]($h / 2 - 26))
    $g.Dispose()
    $bmp.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
    $brush.Dispose()
    $pen.Dispose()
    $font.Dispose()
}

function New-TestWav([string]$path, [double]$seconds = 1.0, [double]$freq = 440.0) {
    $sr = 44100
    $n = [int]($sr * $seconds)
    $dataSize = $n * 2
    $ms = New-Object IO.MemoryStream
    $bw = New-Object IO.BinaryWriter -ArgumentList @($ms)
    $bw.Write([Text.Encoding]::ASCII.GetBytes("RIFF"))
    $bw.Write([int](36 + $dataSize))
    $bw.Write([Text.Encoding]::ASCII.GetBytes("WAVE"))
    $bw.Write([Text.Encoding]::ASCII.GetBytes("fmt "))
    $bw.Write([int]16)
    $bw.Write([int16]1)
    $bw.Write([int16]1)
    $bw.Write([int]$sr)
    $bw.Write([int]($sr * 2))
    $bw.Write([int16]2)
    $bw.Write([int16]16)
    $bw.Write([Text.Encoding]::ASCII.GetBytes("data"))
    $bw.Write([int]$dataSize)
    for ($i = 0; $i -lt $n; $i++) {
        $v = [int16]([Math]::Sin(2.0 * [Math]::PI * $freq * $i / $sr) * 11000.0)
        $bw.Write($v)
    }
    $bw.Flush()
    [IO.File]::WriteAllBytes($path, $ms.ToArray())
    $bw.Dispose()
    $ms.Dispose()
}

function Get-SdwProcesses {
    @(Get-CimInstance Win32_Process -Filter "Name='SDWorkflow.exe' OR Name='sdwd.exe'" -ErrorAction SilentlyContinue |
        ForEach-Object { [pscustomobject]@{ Id = [int]$_.ProcessId; Name = [string]$_.Name; CommandLine = [string]$_.CommandLine } })
}

function Stop-SdwProcesses {
    try { if ($script:App -and -not $script:App.HasExited) { Stop-Process -Id $script:App.Id -Force -ErrorAction SilentlyContinue } } catch { }
    try {
        Get-Process SDWorkflow, sdw-desktop, sdwd -ErrorAction SilentlyContinue | ForEach-Object {
            try { Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue } catch { }
        }
    } catch { }
}

function Copy-RunLogs {
    try {
        foreach ($pair in @(
                @((Join-Path $env:TEMP "sdw-ux-app-out.log"), "ux-desktop-stdout.log"),
                @((Join-Path $env:TEMP "sdw-ux-app-err.log"), "ux-desktop-stderr.log")
            )) {
            if (Test-Path $pair[0]) { Copy-Item -Force $pair[0] (Join-Path $script:Share $pair[1]) -ErrorAction SilentlyContinue }
        }
    } catch { }
    try {
        $homeDir = $env:SDW_HOME
        if ($homeDir -and (Test-Path (Join-Path $homeDir "logs"))) {
            foreach ($f in @("sdwd.log", "desktop.log")) {
                $src = Join-Path (Join-Path $homeDir "logs") $f
                if (Test-Path $src) { Copy-Item -Force $src (Join-Path $script:Share ("ux-" + $f)) -ErrorAction SilentlyContinue }
            }
        }
    } catch { }
}

$exitCode = 1
try {
    try { if (Test-Path $script:LogPath) { Remove-Item -Force $script:LogPath -ErrorAction SilentlyContinue } } catch { }
    Log "==== SDWorkflow UX GUI test start ===="
    Log ("share={0} result={1}" -f $script:Share, $ResultPath)

    foreach ($name in @("SDW_HOME", "SDW_ADDR", "SDW_DESKTOP_API", "SDW_P2P", "SDW_RELAY_ENROLL", "SDW_UPDATE_URL", "SDW_DESKTOP_NO_SPAWN")) {
        $script:SavedEnv[$name] = [Environment]::GetEnvironmentVariable($name, "Process")
    }

    # 等 Windows 首次登录动画结束
    for ($i = 0; $i -lt 90; $i++) {
        if (-not (Get-Process FirstLogonAnim -ErrorAction SilentlyContinue)) { break }
        Start-Sleep -Seconds 2
    }

    if (-not $script:InstallDir) { $script:InstallDir = Join-Path $env:LOCALAPPDATA "Programs\SDWorkflow" }

    # ---------------- 安装
    if (-not $SkipInstall) {
        if (-not $Setup) {
            $sharedSetup = Join-Path $script:Share "SDWorkflow-setup.exe"
            if (Test-Path $sharedSetup) { $Setup = $sharedSetup }
        }
        if (-not $Setup -or -not (Test-Path $Setup)) {
            $Setup = "C:\OEM\SDWorkflow-setup.exe"
        }
        Assert (Test-Path $Setup) "找不到安装包: $Setup"
        # 测试环境预置 ffmpeg/ffprobe：安装器检测到已可用会跳过联网下载，避免 VM 外网抖动把安装卡住。
        $seedFfmpeg = Join-Path $script:Share "ffmpeg.exe"
        $seedFfprobe = Join-Path $script:Share "ffprobe.exe"
        if ((Test-Path $seedFfmpeg) -and (Test-Path $seedFfprobe)) {
            $seedBin = Join-Path $script:InstallDir "bin"
            New-Item -ItemType Directory -Force -Path $seedBin | Out-Null
            Copy-Item -Force $seedFfmpeg (Join-Path $seedBin "ffmpeg.exe")
            Copy-Item -Force $seedFfprobe (Join-Path $seedBin "ffprobe.exe")
            Log "pre-seeded ffmpeg/ffprobe from shared test fixtures"
        }
        $localSetup = Join-Path $env:TEMP "sdw-ux-setup.exe"
        Log "copy setup $Setup"
        if ($Setup -ne $localSetup) { Copy-Item -Force $Setup $localSetup }
        Log "run installer /S"
        $installProc = Start-Process -FilePath $localSetup -ArgumentList "/S" -PassThru
        if (-not $installProc.WaitForExit(240000)) {
            try { Stop-Process -Id $installProc.Id -Force -ErrorAction SilentlyContinue } catch { }
            throw "安装器 240 秒内没有退出（可能卡在运行依赖下载）"
        }
        Assert ($installProc.ExitCode -eq 0) "安装退出码 $($installProc.ExitCode)"
        Log "installer exit=0"
    } else {
        Log "skip install (reuse existing)"
    }
    $script:DefaultExe = Join-Path $script:InstallDir "SDWorkflow.exe"
    $script:ServiceExe = Join-Path $script:InstallDir "sdwd.exe"
    Assert (Test-Path $script:DefaultExe) "缺少 $($script:DefaultExe)"
    Assert (Test-Path $script:ServiceExe) "缺少 $($script:ServiceExe)"

    # 安装产物、快捷方式、运行依赖、.env
    $wsh = New-Object -ComObject WScript.Shell
    $desktopLnk = Join-Path ([Environment]::GetFolderPath("Desktop")) "SDWorkflow.lnk"
    $startLnk = Join-Path ([Environment]::GetFolderPath("Programs")) "SDWorkflow\SDWorkflow.lnk"
    $shortcutOk = $true
    foreach ($lnk in @($desktopLnk, $startLnk)) {
        if (-not (Test-Path $lnk)) { $shortcutOk = $false; continue }
        $sc = $wsh.CreateShortcut($lnk)
        if ($sc.TargetPath -ne $script:DefaultExe) { $shortcutOk = $false }
        if ($sc.Arguments -match "--desktop") { $shortcutOk = $false }
    }
    $script:Metrics.shortcutsOk = $shortcutOk
    $script:Metrics.installDir = $script:InstallDir
    $script:Metrics.installedExeBytes = (Get-Item $script:DefaultExe).Length

    $ffmpeg = Join-Path $script:InstallDir "bin\ffmpeg.exe"
    $ffprobe = Join-Path $script:InstallDir "bin\ffprobe.exe"
    if (-not (Wait-Until { (Test-Path $ffmpeg) -and (Test-Path $ffprobe) } 35 "ffmpeg/ffprobe")) {
        throw "安装后缺少 ffmpeg/ffprobe"
    }
    $ffVersion = (& $ffmpeg -version 2>&1 | Select-Object -First 1)
    Assert ($LASTEXITCODE -eq 0) "ffmpeg 启动失败: $ffVersion"
    $script:Metrics.ffmpeg = [string]$ffVersion

    $envPath = Join-Path $script:InstallDir ".env"
    $envKeys = @{}
    if (Test-Path $envPath) {
        foreach ($line in Get-Content -Path $envPath -Encoding UTF8) {
            $s = $line.Trim()
            if (-not $s -or $s.StartsWith("#") -or $s.IndexOf("=") -lt 1) { continue }
            $idx = $s.IndexOf("=")
            $k = $s.Substring(0, $idx).Trim()
            $v = $s.Substring($idx + 1).Trim().Trim('"').Trim("'")
            $envKeys[$k] = $v
        }
    }
    $providerPresent = @()
    foreach ($k in @("DASHSCOPE_API_KEY", "ARK_API_KEY", "DOUBAO_API_KEY", "MINIMAX_API_KEY", "DEEPSEEK_API_KEY")) {
        if ($envKeys.ContainsKey($k) -and $envKeys[$k]) { $providerPresent += $k }
    }
    $script:Metrics.packagedProviderKeys = $providerPresent
    $script:EnvSecretValues = @()
    foreach ($k in $envKeys.Keys) {
        if ($k -match "API_KEY$" -and $envKeys[$k].Length -gt 8) { $script:EnvSecretValues += [string]$envKeys[$k] }
    }

    # ---------------- 启动桌面端
    if (-not $DataHome) { $DataHome = "C:\Windows\Temp\sdw-ux-home" }
    $homeDir = $DataHome
    Remove-Item -Recurse -Force $homeDir -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Force -Path $homeDir | Out-Null
    $env:SDW_HOME = $homeDir
    $env:SDW_ADDR = "127.0.0.1:$Port"
    $env:SDW_DESKTOP_API = $script:Base
    $env:SDW_P2P = "0"
    $env:SDW_RELAY_ENROLL = "0"
    $env:SDW_UPDATE_URL = ""
    Remove-Item Env:SDW_DESKTOP_NO_SPAWN -ErrorAction SilentlyContinue

    $outLog = Join-Path $env:TEMP "sdw-ux-app-out.log"
    $errLog = Join-Path $env:TEMP "sdw-ux-app-err.log"
    Remove-Item -Force $outLog, $errLog -ErrorAction SilentlyContinue
    $script:App = Start-Process -FilePath $script:DefaultExe -PassThru -RedirectStandardOutput $outLog -RedirectStandardError $errLog
    Log "started SDWorkflow.exe pid=$($script:App.Id)"
    $hwnd = [IntPtr]::Zero
    for ($i = 0; $i -lt 150; $i++) {
        Start-Sleep -Milliseconds 300
        $script:App.Refresh()
        if ($script:App.HasExited) { break }
        if ($script:App.MainWindowHandle -ne [IntPtr]::Zero -and $script:App.MainWindowTitle -eq "SDWorkflow") {
            $hwnd = $script:App.MainWindowHandle
            break
        }
    }
    Assert ($hwnd -ne [IntPtr]::Zero) "桌面窗口未就绪 (alive=$(-not $script:App.HasExited) title='$($script:App.MainWindowTitle)')"
    $script:Hwnd = $hwnd
    Log "window ready hwnd=$hwnd title=$($script:App.MainWindowTitle)"

    $healthy = Wait-Until {
        $h = Api-GetData "/api/v1/health"
        return ($null -ne $h -and $h.status -eq "ok")
    } $TimeoutSec "service health"
    Assert $healthy "SDWorkflow.exe 没有拉起后台服务 /api/v1/health"
    $svcProcs = @(Get-SdwProcesses | Where-Object { $_.Name -eq "sdwd.exe" -and $_.CommandLine -match "--service" })
    $script:Metrics.serviceCount = $svcProcs.Count
    Assert ($svcProcs.Count -eq 1) "后台服务进程数异常: $($svcProcs.Count)"
    $svcProc = $svcProcs[0]

    [void][UxNative]::ShowWindow($script:Hwnd, 3)
    Start-Sleep -Milliseconds 800
    [void][UxNative]::SetForegroundWindow($script:Hwnd)
    Start-Sleep -Milliseconds 500
    Refresh-Root
    $rootName = [string]$script:Root.Current.Name
    Assert ($rootName -eq "SDWorkflow") "UIA 根窗口名字不对: $rootName"
    Log "UIA root attached: $rootName"

    $consoleHwnd = [UxNative]::GetConsoleWindow()
    if ($consoleHwnd -ne [IntPtr]::Zero) { [void][UxNative]::ShowWindow($consoleHwnd, 0) }
    [UxNative]::StartConsoleWatch()
    $script:WatchStarted = $true

    # 固定夹具目录
    $fixtureDir = "C:\Windows\Temp\sdw-ux-fixtures"
    Remove-Item -Recurse -Force $fixtureDir -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Force -Path $fixtureDir | Out-Null
    $pngRed = Join-Path $fixtureDir "ux-red.png"
    $pngBlue = Join-Path $fixtureDir "ux-blue.png"
    $pngExtra = Join-Path $fixtureDir "ux-extra.png"
    $wavPath = Join-Path $fixtureDir "ux-tone.wav"
    New-TestPng $pngRed 320 180 "#d9534f" "#8b1e1e" "RED"
    New-TestPng $pngBlue 320 180 "#3b82f6" "#1e3a8a" "BLUE"
    New-TestPng $pngExtra 320 180 "#22c55e" "#14532d" "EXTRA"
    New-TestWav $wavPath 1.0 440.0
    Save-Screen "ux-00-start.png"

    # 全局变量
    $script:ProjectId = ""
    $script:Project2Id = ""
    $script:AssetRed = ""
    $script:AssetBlue = ""
    $script:AssetExtra = ""
    $script:AssetWav = ""
    $script:AssetRedKey = ""
    $script:AssetBlueKey = ""
    $script:AssetExtraKey = ""
    $script:CharacterId = ""
    $script:WorkflowId = ""
    $script:ExportedBytes = 0
    $script:JobId = ""
    $script:JobState = ""
    $script:AgentSessionId = ""
    $script:AgentReply = ""

    # ---------------- 文件页：新建、项目菜单、归档、删除确认
    Run-Check "文件页-新建工程与统计" {
        Invoke-Ui "tab-files"
        Assert-UiId "new-project-name"
        Set-UiText "new-project-name" "UX 测试工程"
        Set-UiText "new-project-root" "C:\Windows\Temp\sdw-ux-project"
        Invoke-Ui "create-project"
        $projects = Wait-Api "/api/v1/projects?limit=100" { param($d) ($null -ne $d) -and (@($d | Where-Object { $null -ne $_ }).Count -ge 1) } 12 "create project 1"
        $p1 = @($projects) | Where-Object { $_.name -eq "UX 测试工程" } | Select-Object -First 1
        Assert ($null -ne $p1) "未找到新建工程 UX 测试工程"
        $script:ProjectId = [string]$p1.id
        Assert-UiId ("project-" + $script:ProjectId) 10
        Assert-UiText "UX 测试工程" 6
        Log "  project1=$($script:ProjectId)"
        Save-Screen "ux-01-files-created.png"
    }

    Run-Check "文件页-新建第二个工程/归档/删除确认/工程切换" {
        Assert ($script:ProjectId -ne "") "前置工程未创建"
        Set-UiText "new-project-name" "UX 归档测试"
        Set-UiText "new-project-root" "C:\Windows\Temp\sdw-ux-project2"
        Invoke-Ui "create-project"
        $projects = Wait-Api "/api/v1/projects?limit=100" { param($d) ($null -ne $d) -and (@($d | Where-Object { $null -ne $_ }).Count -ge 2) } 12 "create project 2"
        $p2 = @($projects) | Where-Object { $_.name -eq "UX 归档测试" } | Select-Object -First 1
        Assert ($null -ne $p2) "未找到第二个工程"
        $script:Project2Id = [string]$p2.id
        Start-Sleep -Milliseconds 600
        Invoke-Ui "archive-project"
        [void](Wait-Api "/api/v1/projects?limit=100" {
                param($d) ($null -ne $d) -and (@($d | Where-Object { $_ -and $_.id -eq $script:Project2Id -and $_.status -eq "archived" }).Count -eq 1)
            } 10 "archive project")
        Assert-UiText "已归档" 6
        Assert-UiText "取消归档" 4
        Invoke-Ui "archive-project"
        [void](Wait-Api "/api/v1/projects?limit=100" {
                param($d) ($null -ne $d) -and (@($d | Where-Object { $_ -and $_.id -eq $script:Project2Id -and $_.status -eq "active" }).Count -eq 1)
            } 10 "unarchive project")
        Invoke-Ui "delete-project"
        Assert-UiId "delete-confirm-group" 5
        Assert-UiId "delete-project-confirm" 4
        Assert-UiId "delete-project-cancel" 4
        Invoke-Ui "delete-project-cancel"
        Assert (-not (Wait-Until { $null -ne (Get-UiElement "delete-confirm-group" 0.1) } 2 "delete confirm cancel"))
        Assert-UiId "delete-project" 5
        # 用顶部工程切换菜单切回第一个工程
        Invoke-Ui "project-select"
        Assert-UiId ("project-option-" + $script:ProjectId) 6
        Invoke-Ui ("project-option-" + $script:ProjectId)
        [void](Wait-Until { (Get-UiName "project-select" 1).Contains("UX 测试工程") } 8 "switch project via menu")
        Log "  switched back to project1 via project-select menu"
    }

    # ---------------- 夹具上传 + 打包 + Adobe 对话框 + 滑块验证
    Run-Check "文件页-素材夹具/打包/Adobe 对话框" {
        Assert ($script:ProjectId -ne "") "前置工程未创建"
        $pid1 = $script:ProjectId
        $a = Api-UploadAsset $pid1 "ux-red.png" $pngRed
        $script:AssetRed = [string]$a.id
        $script:AssetRedKey = (($a.rel_path -split "/")[-1] -replace "\.[^.]+$", "").Substring(0, 12)
        $a = Api-UploadAsset $pid1 "ux-blue.png" $pngBlue
        $script:AssetBlue = [string]$a.id
        $script:AssetBlueKey = (($a.rel_path -split "/")[-1] -replace "\.[^.]+$", "").Substring(0, 12)
        $a = Api-UploadAsset $pid1 "ux-extra.png" $pngExtra
        $script:AssetExtra = [string]$a.id
        $script:AssetExtraKey = (($a.rel_path -split "/")[-1] -replace "\.[^.]+$", "").Substring(0, 12)
        $a = Api-UploadAsset $pid1 "ux-tone.wav" $wavPath
        $script:AssetWav = [string]$a.id
        Assert ($script:AssetRed -and $script:AssetBlue -and $script:AssetExtra -and $script:AssetWav) "素材夹具上传失败"
        $char = Api-PostData "/api/v1/projects/$pid1/characters" @{
            name        = "林夜"
            appearance  = "雨夜女剑客，黑色长发，冷色披风"
            wardrobe    = "深色劲装"
            consistency = "左眼角泪痣"
            negative    = "多余手指"
        }
        $script:CharacterId = [string]$char.id
        Assert ($script:CharacterId -ne "") "角色卡夹具创建失败"
        Log "  assets red=$($script:AssetRed) blue=$($script:AssetBlue) extra=$($script:AssetExtra) wav=$($script:AssetWav) char=$($script:CharacterId)"

        # 打包工程
        Invoke-UiScrolling "desk-main-files" "create-pack" 10
        $packs = Wait-Api "/api/v1/projects/$pid1/packs" { param($d) ($null -ne $d) -and (@($d | Where-Object { $null -ne $_ }).Count -ge 1) } 15 "create pack"
        $script:Metrics.packCount = @($packs).Count
        Assert-UiText "工程包已生成" 8

        # Adobe 对话框错误路径 + 关闭
        [void](Set-ScrollPercent "desk-main-files" 0.0)
        Invoke-Ui "open-adobe-project"
        Assert-UiId "adobe-dialog-box" 6
        Set-UiText "adobe-path" "C:\Windows\Temp\sdw-ux-missing.fla"
        Invoke-Ui "adobe-open-submit"
        [void](Wait-Until { $null -ne (Get-UiElement "adobe-error" 0.15) } 12 "adobe error")
        $adobeErr = Get-UiName "adobe-error" 2
        Assert ($adobeErr.Length -gt 0) "Adobe 对话框错误提示为空"
        Log "  adobe error shown: $adobeErr"
        Invoke-Ui "adobe-cancel"
        Assert (-not (Wait-Until { $null -ne (Get-UiElement "adobe-dialog" 0.1) } 2 "adobe dialog close"))
        [void](Set-ScrollPercent "desk-main-files" 0.0)
    }

    # ---------------- 剪辑页：搜索筛选 + 时间轴
    Run-Check "剪辑页-素材库搜索筛选/选中/时间轴编辑保存" {
        Assert ($script:AssetRed -ne "") "素材夹具缺失"
        Invoke-Ui "tab-editor"
        Assert-UiId ("asset-" + $script:AssetRed) 10
        Assert (Wait-UiText $script:AssetRedKey 5) "素材列表没有显示红图素材"
        # 搜索（内容寻址文件名：用哈希前缀定位唯一素材）
        Set-UiText "asset-search" $script:AssetRedKey
        Assert (Wait-UiText "1/4" 5) "素材搜索没有过滤到 1/4"
        Assert ($null -eq (Get-UiElement ("asset-" + $script:AssetBlue) 0.4)) "搜索红图后仍显示 blue 素材"
        Set-UiText "asset-search" ""
        Assert (Wait-UiText "4/4" 5) "清空搜索没有恢复 4/4"
        # 三个筛选按钮循环
        Invoke-Ui "asset-kind-filter"
        Assert ((Get-UiName "asset-kind-filter" 3).Contains("图片")) "类型筛选没有切到图片"
        Assert (Wait-UiText "3/4" 4) "类型图片筛选不是 3/4"
        for ($i = 0; $i -lt 5; $i++) { Invoke-Ui "asset-kind-filter" 4; Start-Sleep -Milliseconds 120 }
        Assert ((Get-UiName "asset-kind-filter" 3).Contains("全部类型")) "类型筛选没有循环回全部类型"
        Invoke-Ui "asset-review-filter"
        Assert ((Get-UiName "asset-review-filter" 3).Contains("待审")) "审阅筛选没有切到待审"
        for ($i = 0; $i -lt 4; $i++) { Invoke-Ui "asset-review-filter" 4; Start-Sleep -Milliseconds 120 }
        Assert ((Get-UiName "asset-review-filter" 3).Contains("全部")) "审阅筛选没有循环回全部"
        Invoke-Ui "asset-quality-filter"
        Assert ((Get-UiName "asset-quality-filter" 3).Contains("体检：pass")) "体检筛选没有切到 pass"
        for ($i = 0; $i -lt 4; $i++) { Invoke-Ui "asset-quality-filter" 4; Start-Sleep -Milliseconds 120 }
        Assert ((Get-UiName "asset-quality-filter" 3).Contains("全部体检")) "体检筛选没有循环回全部"

        # 选中红图，加入时间轴
        Invoke-Ui ("asset-" + $script:AssetRed)
        Assert-UiId "preview-add-timeline" 5
        Assert-UiId "preview-open-photo" 5
        Invoke-Ui "preview-add-timeline"
        Assert (Wait-UiText "已加入时间轴（未保存）" 6) "加入时间轴没有提示"
        # 字幕
        Set-UiText "subtitle-input" "测试字幕"
        Invoke-Ui "timeline-add-subtitle"
        Assert-UiId "clip-text" 6
        Assert ((Get-UiValue "clip-text" 3).Contains("测试字幕")) "新增字幕没有进入字幕编辑框"
        Set-UiText "clip-text" "更新后的字幕"
        Invoke-Ui "clip-text-apply"
        Assert (Wait-UiText "字幕已更新（未保存）" 5) "应用字幕没有更新提示"
        # 撤销 / 重做 / 缩放
        Invoke-Ui "timeline-undo"
        Invoke-Ui "timeline-redo"
        Invoke-Ui "timeline-zoom-in"
        Assert (Wait-UiText "125%" 4) "时间轴放大没有到 125%"
        Invoke-Ui "timeline-zoom-out"
        Assert (Wait-UiText "100%" 4) "时间轴缩小没有回 100%"
        # 加音频轨 + 音频素材
        Invoke-Ui "timeline-add-audio"
        Start-Sleep -Milliseconds 250
        Invoke-Ui ("asset-" + $script:AssetWav)
        Start-Sleep -Milliseconds 300
        Invoke-Ui "preview-add-timeline"
        Start-Sleep -Milliseconds 300
        $tl = Wait-Api "/api/v1/projects/$($script:ProjectId)/timeline" {
            param($d) ($null -ne $d -and [int]$d.revision -ge 1)
        } 12 "autosave timeline"
        $doc = $tl.doc
        $tracks = @($doc.tracks)
        Assert ($tracks.Count -ge 3) "保存后时间轴轨道数不足: $($tracks.Count)"
        $clipJson = $doc | ConvertTo-Json -Depth 12 -Compress
        Assert ($clipJson.Contains("更新后的字幕")) "保存后的时间轴缺少更新后的字幕"
        Assert ($clipJson.Contains($script:AssetWav)) "保存后的时间轴缺少音频素材"
        $script:Metrics.timelineRevision = [int]$tl.revision
        $script:Metrics.timelineTracks = $tracks.Count
        Assert (Wait-UiText "已保存" 6) "时间轴自动保存后界面没有显示已保存"
        Save-Screen "ux-02-editor-timeline.png"
    }

    # ---------------- P 图
    Run-Check "剪辑页-P 图工具/文字/导出 PNG/保存 PSD" {
        Assert ($script:AssetRed -ne "") "素材夹具缺失"
        Invoke-Ui ("asset-" + $script:AssetRed)
        Start-Sleep -Milliseconds 300
        Invoke-Ui "preview-open-photo"
        Assert-UiId "photo-view" 8
        Assert-UiId "photo-canvas" 10
        Assert (Wait-UiText "图片已打开" 8) "P 图没有加载图片"
        Save-Screen "ux-03-photo-open.png"
        Invoke-Ui "photo-adjust-bright"
        Assert (Wait-UiText "已应用调整" 4) "P 图提亮没有提示"
        Invoke-Ui "photo-undo"
        Assert (Wait-UiText "已撤销" 4) "P 图撤销没有提示"
        Invoke-Ui "photo-redo"
        Assert (Wait-UiText "已重做" 4) "P 图重做没有提示"
        Invoke-Ui "photo-rotate-cw"
        Assert (Wait-UiText "已顺时针旋转" 4) "P 图旋转没有提示"
        Invoke-Ui "photo-flip-h"
        Assert (Wait-UiText "已水平翻转" 4) "P 图翻转没有提示"
        Set-UiText "photo-text" "UX测试"
        Invoke-Ui "photo-add-text"
        Assert (Wait-UiText "已添加文字图层" 5) "P 图添加文字没有提示"
        $beforeCount = @((Api-GetData "/api/v1/projects/$($script:ProjectId)/assets?limit=300")).Count
        Invoke-Ui "photo-export-png"
        $assets = Wait-Api "/api/v1/projects/$($script:ProjectId)/assets?limit=300" {
            param($d) ($null -ne $d) -and (@($d | Where-Object { $null -ne $_ }).Count -ge $beforeCount + 1)
        } 15 "photo export png"
        Assert-UiText "已导出为新素材" 8
        Invoke-Ui "photo-save-psd"
        $assets2 = Wait-Api "/api/v1/projects/$($script:ProjectId)/assets?limit=300" {
            param($d) ($null -ne $d) -and (@($d | Where-Object { $null -ne $_ }).Count -ge $beforeCount + 2)
        } 20 "photo save psd"
        Assert-UiText "已保存 PSD" 8
        Assert (@($assets2).Count -ge $beforeCount + 2) "P 图导出后素材数没有增加"
        $psdAsset = @($assets2) | Where-Object { $_.rel_path -match "\.psd$" } | Select-Object -First 1
        Assert ($null -ne $psdAsset) "P 图保存 PSD 后没有生成 .psd 素材"
        $script:Metrics.photoAssetCount = @($assets2).Count
        Save-Screen "ux-04-photo-saved.png"
        Invoke-Ui "editor-mode-timeline"
        Assert-UiId "editor-preview" 5
    }

    # ---------------- 审阅
    Run-Check "审阅页-筛选/搜索/详情/返工校验/通过/批量" {
        Assert ($script:AssetRed -ne "") "素材夹具缺失"
        Invoke-Ui "tab-review"
        Assert-UiId "review-search" 8
        Invoke-Ui "review-filter-pending"
        Start-Sleep -Milliseconds 300
        Set-UiText "review-search" $script:AssetRedKey
        Assert-UiId ("review-card-" + $script:AssetRed) 8
        Invoke-Ui ("review-detail-" + $script:AssetRed)
        Assert-UiId "review-detail-pane" 6
        Assert-UiText "素材详情" 4
        Invoke-Ui "review-detail-close"
        Assert (-not (Wait-Until { $null -ne (Get-UiElement "review-detail-pane" 0.1) } 2 "review detail close"))
        Invoke-Ui ("review-approve-" + $script:AssetRed)
        [void](Wait-Api "/api/v1/projects/$($script:ProjectId)/assets?limit=300" {
                param($d) ($null -ne $d) -and (@($d | Where-Object { $_ -and $_.id -eq $script:AssetRed -and $_.review_state -eq "approved" }).Count -eq 1)
            } 10 "review approve red")
        Set-UiText "review-search" $script:AssetBlueKey
        Assert-UiId ("review-rework-" + $script:AssetBlue) 8
        # 未填原因时应拦下
        Invoke-Ui ("review-rework-" + $script:AssetBlue)
        Assert (Wait-UiText "返工请先填写原因" 5) "未填返工原因没有提示"
        $blueStill = @((Api-GetData "/api/v1/projects/$($script:ProjectId)/assets?limit=300") | Where-Object { $_.id -eq $script:AssetBlue })[0]
        Assert ($blueStill.review_state -eq "pending") "未填原因却提交了返工"
        Set-UiText "review-note" "请调整颜色"
        Invoke-Ui ("review-rework-" + $script:AssetBlue)
        [void](Wait-Api "/api/v1/projects/$($script:ProjectId)/assets?limit=300" {
                param($d) ($null -ne $d) -and (@($d | Where-Object { $_ -and $_.id -eq $script:AssetBlue -and $_.review_state -eq "rework" }).Count -eq 1)
            } 10 "review rework blue")
        Set-UiText "review-search" $script:AssetExtraKey
        Assert-UiId ("review-pick-" + $script:AssetExtra) 8
        Invoke-Ui ("review-pick-" + $script:AssetExtra)
        Assert (Wait-UiText "已选 1" 4) "审阅勾选计数没有变为 1"
        Invoke-Ui "review-batch-approve"
        [void](Wait-Api "/api/v1/projects/$($script:ProjectId)/assets?limit=300" {
                param($d) ($null -ne $d) -and (@($d | Where-Object { $_ -and $_.id -eq $script:AssetExtra -and $_.review_state -eq "approved" }).Count -eq 1)
            } 10 "review batch approve")
        Set-UiText "review-search" ""
        Invoke-Ui "review-filter-all"
        Start-Sleep -Milliseconds 300
        Invoke-Ui "review-select-all"
        $allTexts = (Get-UiNames) -join "`n"
        Assert ($allTexts -match "已选\s*[1-9]") "全选后没有已选数量"
        Invoke-Ui "review-select-none"
        Assert (Wait-UiText "已选 0" 5) "清空选择后没有回到 0"
        Save-Screen "ux-05-review.png"
    }

    # ---------------- Agent 栏（固定身份/会话/折叠/真实发消息）
    Run-Check "Agent 栏-折叠展开/固定助手/会话/发送消息" {
        Assert ($script:ProjectId -ne "") "前置工程未创建"
        Assert-UiId "agent-dock" 5
        Invoke-Ui "agent-collapse"
        Assert-UiId "agent-rail" 5
        Invoke-Ui "agent-rail"
        Invoke-Ui "agent-new-session"
        $sessions = Wait-Api "/api/v1/agent/sessions?limit=50" { param($d) ($null -ne $d) -and (@($d | Where-Object { $null -ne $_ }).Count -ge 1) } 10 "create agent session"
        $sid = [string]@($sessions)[0].id
        $script:AgentSessionId = $sid
        Log "  agent session=$sid"
        Assert ($null -eq (Get-UiElement "agent-identity" 1)) "Agent 不应再显示身份切换按钮"
        Assert (Wait-UiText "通用助手" 8) "Agent 没有显示固定通用助手身份"
        Assert (Wait-UiText "可以直接说" 8) "新 Agent 会话没有加载出输入提示"
        Set-UiText "agent-input" "你好，请用一句话回复 UX 测试。"
        Invoke-Ui "agent-send"
        $deadline = (Get-Date).AddSeconds(120)
        $reply = ""
        $sawError = ""
        while ((Get-Date) -lt $deadline) {
            $blob = Get-UiTextBlob
            foreach ($bad in @("缺少模型密钥", "模型调用失败", "SDW_TEXT_KEY")) {
                if ($blob.Contains($bad)) { $sawError = $bad; break }
            }
            if ($sawError) { break }
            try {
                $detail = Api-GetData "/api/v1/agent/sessions/$sid"
                $msgs = @($detail.messages)
                $assistant = @($msgs | Where-Object { $_.role -eq "assistant" -and $_.content -and ([string]$_.content).Trim().Length -gt 0 })
                $user = @($msgs | Where-Object { $_.role -eq "user" })
                if ($user.Count -ge 1 -and $assistant.Count -ge 1) {
                    $reply = [string]$assistant[-1].content
                    break
                }
            } catch { }
            Start-Sleep -Milliseconds 500
        }
        Assert (-not $sawError) "Agent 报错: $sawError"
        Assert ($reply.Length -gt 0) "Agent 120 秒内没有回复"
        $script:AgentReply = $reply
        Log "  agent reply length=$($reply.Length)"
        Start-Sleep -Milliseconds 600
        $snippet = (($reply -replace "\s+", " ").Trim())
        if ($snippet.Length -gt 6) { $snippet = $snippet.Substring(0, 6) }
        Assert (Wait-UiText "助手" 8) "Agent 回复没有显示在界面"
        $uiReply = Wait-UiText $snippet 8
        if (-not $uiReply) { Log "  agent reply snippet not found literally: [$snippet]" }
        Assert $uiReply "Agent 回复内容没有显示在界面"
        Save-Screen "ux-06-agent-chat.png"
    }

    # ---------------- 任务
    Run-Check "任务页-筛选/创建作业/详情/状态" {
        Assert ($script:ProjectId -ne "") "前置工程未创建"
        Invoke-Ui "tab-jobs"
        Assert-UiId "job-prompt" 8
        Invoke-Ui "job-filter-queued"
        Start-Sleep -Milliseconds 250
        Invoke-Ui "job-filter-all"
        Set-UiText "job-prompt" "用一句话介绍 SDWorkflow"
        Invoke-Ui "job-create"
        $jobs = Wait-Api "/api/v1/jobs?limit=100" { param($d) ($null -ne $d) -and (@($d | Where-Object { $null -ne $_ }).Count -ge 1) } 12 "create job"
        $job = @($jobs) | Sort-Object created_at -Descending | Select-Object -First 1
        $script:JobId = [string]$job.id
        Log "  job id=$($script:JobId)"
        Assert-UiId ("job-" + $script:JobId) 10
        Invoke-Ui ("job-" + $script:JobId)
        Assert-UiId "jobs-detail" 6
        Assert-UiText "作业详情" 4
        $j = Api-GetData ("/api/v1/jobs/" + $script:JobId)
        Assert ([string]$j.state -eq "queued") "新建作业初始状态不是 queued: $($j.state)"
        Assert-UiId ("job-cancel-" + $script:JobId) 5
        Invoke-Ui ("job-cancel-" + $script:JobId)
        $cancelled = Wait-Api ("/api/v1/jobs/" + $script:JobId) {
            param($d) ($null -ne $d) -and ([string]$d.state -eq "cancelled")
        } 10 "cancel queued job"
        $script:JobState = "cancelled"
        $script:Metrics.jobState = "cancelled"
        Assert (Wait-UiText "cancelled" 8) "任务页没有刷新为 cancelled"
        Save-Screen "ux-07-jobs.png"
    }

    # ---------------- 3D 白模
    Run-Check "3D 白模-加对象/选中编辑/重置机位/保存" {
        Assert ($script:ProjectId -ne "") "前置工程未创建"
        Invoke-Ui "tab-blockout"
        Assert-UiId "blockout-canvas" 8
        Assert-UiId "blockout-save" 5
        $before = Api-GetData "/api/v1/projects/$($script:ProjectId)/blockout"
        $beforeScene = $before.scene
        if ($null -eq $beforeScene) { $beforeScene = $before.template }
        $beforeObjs = @(($beforeScene.objects)).Count
        Invoke-Ui "blockout-add-box"
        Assert (Wait-UiText "未保存" 4) "加体块后没有未保存状态"
        Invoke-Ui "blockout-add-cylinder"
        Invoke-Ui "blockout-reset-camera"
        # 选对象卡片并调整
        $card = Find-UiByPrefixScrolling "desk-main-blockout" "blockout-card-" 6
        Assert ($null -ne $card) "找不到白模对象卡片"
        Invoke-Element $card "blockout-card-*"
        Invoke-UiScrolling "desk-main-blockout" "blockout-position-X-plus" 8
        Invoke-UiScrolling "desk-main-blockout" "blockout-rot-plus" 8
        Invoke-UiScrolling "desk-main-blockout" "blockout-save" 8
        $saved = Wait-Api "/api/v1/projects/$($script:ProjectId)/blockout" {
            param($d) ($null -ne $d) -and ([int]$d.revision -ge 1) -and (@($d.scene.objects).Count -ge $beforeObjs + 2)
        } 12 "save blockout"
        Assert (Wait-UiText "已保存场景" 6) "白模保存后界面未显示已保存场景"
        $script:Metrics.blockoutRevision = [int]$saved.revision
        $script:Metrics.blockoutObjects = @($saved.scene.objects).Count
        Save-Screen "ux-08-blockout.png"
    }

    # ---------------- 素材源
    Run-Check "素材源-目录/筛选/站点选择/搜索交互" {
        Invoke-Ui "tab-sources"
        Assert-UiId "sources-catalog" 8
        Assert-UiText "站点目录" 5
        Assert-UiText "Pexels" 4
        Assert-UiText "未实测" 4
        Invoke-Ui "sources-verified-only"
        Assert ((Get-UiName "sources-verified-only" 3).Contains("只看已实测 ✓")) "只看已实测开关没有按下"
        Invoke-Ui "sources-verified-only"
        Assert ((Get-UiName "sources-verified-only" 3) -eq "只看已实测") "只看已实测开关没有恢复"
        Invoke-Ui "source-site-pexels"
        Assert (Wait-UiText "站点：Pexels" 4) "选择站点后搜索范围没有更新"
        Invoke-Ui "source-all"
        Set-UiText "sources-filter" "openverse"
        $siteTotal = @((Api-GetData "/api/v1/sources").sites).Count
        Assert (Wait-UiText "1/$siteTotal" 5) "站点筛选 openverse 计数不对"
        Set-UiText "sources-filter" ""
        Invoke-Ui "source-kind-cycle"
        Assert ((Get-UiName "source-kind-cycle" 3).Contains("图片")) "素材源类型没有切到图片"
        for ($i = 0; $i -lt 3; $i++) { Invoke-Ui "source-kind-cycle" 4; Start-Sleep -Milliseconds 100 }
        Set-UiText "source-search-input" "cat"
        Invoke-Ui "source-search-btn"
        # 搜索依赖外网：等待动作结束；不把外网失败当 UI 缺陷
        Start-Sleep -Milliseconds 600
        [void](Wait-Until {
                $btn = Get-UiElement "source-search-btn" 0.2
                if ($null -eq $btn) { return $false }
                return ($btn.Current.IsEnabled -and $btn.Current.Name -eq "搜索")
            } 25 "source search done")
        $srcBlob = Get-UiTextBlob
        $hasResults = ($null -ne (Get-UiElement "sources-results" 0.2)) -or $srcBlob.Contains("搜索结果")
        $hasMsg = ($null -ne (Get-UiElement "sources-message" 0.2))
        $script:Metrics.sourcesSearchUi = if ($hasResults) { "results" } elseif ($hasMsg) { "message" } else { "no-result" }
        Log "  sources search UI=$($script:Metrics.sourcesSearchUi)"
        Save-Screen "ux-09-sources.png"
    }

    # ---------------- 平台
    Run-Check "平台页-列表/筛选/详情/空状态" {
        Invoke-Ui "tab-platforms"
        Assert-UiId "platforms-summary" 8
        Assert-UiId "platforms-cards" 6
        Assert-UiId "platforms-detail" 6
        Assert-UiId "platforms-works" 6
        Assert-UiId "platforms-pubs" 6
        Assert-UiText "抖音" 4
        Assert-UiText "先登录平台账号" 4
        Invoke-Ui "platform-card-douyin"
        Assert (Wait-UiText "creator.douyin.com" 5) "平台详情没有显示登录页"
        Assert-UiId "platform-login" 4
        Assert-UiId "platform-publish" 5
        Set-UiText "platform-filter" "抖音"
        $platformTotal = @((Api-GetData "/api/v1/platforms").platforms).Count
        Assert (Wait-UiText "已连接 0/$platformTotal" 5) "平台筛选计数不对"
        Set-UiText "platform-filter" ""
        Invoke-Ui "platforms-connected-only"
        Assert ((Get-UiName "platforms-connected-only" 3).Contains("✓")) "只看已连接开关没有按下"
        Invoke-Ui "platforms-connected-only"
        Save-Screen "ux-10-platforms.png"
    }

    # ---------------- 导出
    Run-Check "导出页-筛选/勾选/导出检查/提交导出/文件读取" {
        Assert ($script:ProjectId -ne "") "前置工程未创建"
        Invoke-Ui "tab-files"
        Invoke-Ui "files-tab-exports"
        Assert-UiId "export-project-list" 8
        Assert-UiId "batch-export" 5
        Assert-UiId "create-export" 6
        Assert-UiText "可以导出" 8
        Set-UiText "exports-filter" "UX 测试"
        Assert (Wait-UiText "1 已选 / 2" 4) "导出页状态文本未显示"
        Assert ($null -eq (Get-UiElement ("export-project-" + $script:Project2Id) 0.4)) "导出页工程筛选没有隐藏第二个工程"
        Set-UiText "exports-filter" ""
        Invoke-Ui "exports-select-all"
        Assert (Wait-UiText "2 已选 / 2" 5) "导出页全选没有选中 2 个"
        Invoke-Ui "exports-clear"
        Assert (Wait-UiText "0 已选 / 2" 5) "导出页清空没有清掉选中"
        Invoke-Ui ("export-project-" + $script:ProjectId)
        Assert (Wait-UiText "1 已选 / 2" 5) "导出页单选工程失败"
        Invoke-Ui "create-export"
        $exports = Wait-Api "/api/v1/projects/$($script:ProjectId)/exports" { param($d) ($null -ne $d) -and (@($d | Where-Object { $null -ne $_ }).Count -ge 1) } 25 "create export"
        $exp = @($exports)[0]
        Log "  export id=$($exp.id) size=$($exp.size_bytes)"
        Assert ([int64]$exp.size_bytes -gt 1000) "导出文件太小: $($exp.size_bytes)"
        $tmpFile = Join-Path $env:TEMP "sdw-ux-export.mp4"
        Invoke-WebRequest -Uri ($script:Base + "/api/v1/exports/$($exp.id)/file") -OutFile $tmpFile -UseBasicParsing -TimeoutSec 30
        $script:ExportedBytes = (Get-Item $tmpFile).Length
        Assert ($script:ExportedBytes -gt 1000) "导出文件下载为空"
        $script:Metrics.exportBytes = $script:ExportedBytes
        Assert (Wait-UiText "1 条记录" 8) "导出记录列表没有刷新"
        Save-Screen "ux-11-exports.png"
    }

    # ---------------- 配置页（11 个分类 + 滚动条 + 模型/供应商）
    Run-Check "配置页-模型与供应商/滚动条/模型列表" {
        Invoke-Ui "tab-config"
        Assert-UiId "config-cat-models" 8
        Invoke-Ui "config-cat-models"
        Assert-UiText "本地模型清单" 8
        Invoke-Ui "config-cat-providers"
        [void](Set-ScrollPercent "desk-main-config" 0.0)
        Assert-UiId "provider-models-toggle-bailian" 25
        Assert-UiText "阿里百炼" 4
        Assert-UiText "火山引擎方舟" 4
        Assert-UiText "MiniMax" 4
        Assert-UiText "DASHSCOPE_API_KEY 已设置" 4
        # 界面不能泄露任何完整 provider key
        $blob = Get-UiTextBlob
        foreach ($secret in $script:EnvSecretValues) {
            Assert (-not $blob.Contains($secret)) "配置页泄露了完整 API key"
        }
        # 真实滚轮 + 像素变化 + 滚动百分比
        [void](Set-ScrollPercent "desk-main-config" 0.0)
        $mainEl = Assert-UiId "desk-main-config" 4
        $r = $mainEl.Current.BoundingRectangle
        $cx = [int]($r.X + $r.Width / 2)
        $cy = [int]($r.Y + $r.Height / 2)
        [void][UxNative]::SetForegroundWindow($script:Hwnd)
        [void][UxNative]::SetCursorPos($cx, $cy)
        Start-Sleep -Milliseconds 350
        $beforeBmp = Capture-Screen "ux-12-config-scroll-before.png"
        $beforePct = Get-ScrollPercent "desk-main-config"
        for ($i = 0; $i -lt 8; $i++) {
            [UxNative]::mouse_event(0x0800, 0, 0, -120, [UIntPtr]::Zero)
            Start-Sleep -Milliseconds 90
        }
        Start-Sleep -Milliseconds 900
        $afterBmp = Capture-Screen "ux-12-config-scroll-after.png"
        $afterPct = Get-ScrollPercent "desk-main-config"
        $changed = Get-ImageDiff $beforeBmp $afterBmp
        $beforeBmp.Dispose()
        $afterBmp.Dispose()
        Log "  config wheel scroll: pct $beforePct -> $afterPct, changedPixels=$changed"
        Assert ($afterPct -gt $beforePct) "配置页滚轮没有改变滚动百分比 ($beforePct -> $afterPct)"
        Assert ($changed -gt 4000) "配置页滚轮后画面几乎没变 ($changed)"
        $script:Metrics.configScrollBefore = $beforePct
        $script:Metrics.configScrollAfter = $afterPct
        $script:Metrics.configScrollChangedPixels = $changed

        # 火山方舟模型列表展开/收起
        [void](Set-ScrollPercent "desk-main-config" 0.0)
        Invoke-Ui "provider-models-toggle-ark" 6
        Assert ((Get-UiName "provider-models-toggle-ark" 4).Contains("收起模型列表")) "方舟模型列表展开失败"
        Start-Sleep -Milliseconds 400
        Invoke-Ui "provider-models-toggle-ark" 5
        Assert ((Get-UiName "provider-models-toggle-ark" 4).Contains("展开模型列表")) "方舟模型列表收起失败"

        # DeepSeek + 本地模型清单
        $ds = Find-UiScrolling "desk-main-config" "provider-models-toggle-deepseek" 8
        Assert ($null -ne $ds) "找不到 DeepSeek 模型列表开关"
        Invoke-Ui "provider-models-toggle-deepseek" 5
        Assert ((Get-UiName "provider-models-toggle-deepseek" 5).Contains("收起模型列表")) "DeepSeek 模型列表展开失败"
        Invoke-Ui "provider-models-toggle-deepseek" 5
        Assert (Wait-UiTextScrolling "desk-main-config" "本地模型清单" 8) "模型页没有本地模型清单"
        [void](Set-ScrollPercent "desk-main-config" 0.0)
    }

    Run-Check "配置页-桌面设置入口" {
        Invoke-Ui "config-cat-desktop"
        [void](Set-ScrollPercent "desk-main-config" 0.0)
        Assert-UiId "close-behavior-tray" 8
        Assert-UiId "close-behavior-exit" 5
        Assert-UiText "最小化到托盘" 4
        Assert-UiText "退出进程" 4
        Assert-UiText "后台服务" 4
    }

    Run-Check "配置页-Agent 审批保存" {
        Invoke-Ui "config-cat-agent"
        [void](Set-ScrollPercent "desk-main-config" 0.0)
        Assert-UiId "agent-approval-none" 8
        Invoke-Ui "agent-approval-tools"
        Assert-UiId "agent-tool-filter" 6
        $toolEl = Find-UiByPrefix "agent-tool-" 5 -exclude @("agent-tool-filter")
        Assert ($null -ne $toolEl) "Agent 工具列表为空"
        $toolId = [string]$toolEl.Current.AutomationId
        $toolName = $toolId.Substring("agent-tool-".Length)
        Invoke-Ui $toolId
        Start-Sleep -Milliseconds 200
        Invoke-UiScrolling "desk-main-config" "agent-approval-save" 8
        [void](Wait-Until {
                $v = Api-GetData "/api/v1/config/agent/approval/resolve?scope=global"
                $val = $v.value
                return (-not $val.all -and @($val.tools).Count -ge 1 -and (@($val.tools) -contains $toolName))
            } 10 "save agent approval tools")
        [void](Set-ScrollPercent "desk-main-config" 0.0)
        Invoke-Ui "agent-approval-none"
        Invoke-UiScrolling "desk-main-config" "agent-approval-save" 8
        [void](Wait-Until {
                $v = Api-GetData "/api/v1/config/agent/approval/resolve?scope=global"
                $val = $v.value
                return (-not $val.all -and @($val.tools).Count -eq 0)
            } 10 "restore agent approval none")
        [void](Set-ScrollPercent "desk-main-config" 0.0)
    }

    Run-Check "配置页-提示词编译与角色/风格卡" {
        Invoke-Ui "config-cat-prompts"
        [void](Set-ScrollPercent "desk-main-config" 0.0)
        Assert-UiId "prompt-form" 8
        Set-UiText "prompt-subject" "雨夜女剑客"
        Set-UiText "prompt-action" "拔剑转身"
        Set-UiText "prompt-camera" "低机位近景"
        Set-UiText "prompt-lighting" "霓虹侧逆光"
        Set-UiText "prompt-style" "电影感"
        Set-UiText "prompt-negative" "模糊, 变形"
        Invoke-Ui "prompt-provider"
        Assert ((Get-UiName "prompt-provider" 3).Contains("h3_local")) "提示词 Provider 没有切换"
        for ($i = 0; $i -lt 3; $i++) { Invoke-Ui "prompt-provider" 4; Start-Sleep -Milliseconds 100 }
        Assert ((Get-UiName "prompt-provider" 3).Contains("generic")) "提示词 Provider 没有循环回来"
        Invoke-Ui "prompt-language"
        Assert ((Get-UiName "prompt-language" 3).Contains("English")) "提示词语言没有切换"
        Invoke-Ui "prompt-language"
        Assert ((Get-UiName "prompt-language" 3).Contains("中文")) "提示词语言没有切回中文"
        $charEl = Find-UiScrolling "desk-main-config" "prompt-char-$($script:CharacterId)" 6
        Assert ($null -ne $charEl) "提示词表单没有显示角色卡按钮"
        Invoke-Ui "prompt-char-$($script:CharacterId)" 5
        $styles = @(Api-GetData "/api/v1/styles")
        Assert ($styles.Count -ge 1) "风格卡列表为空"
        $styleId = [string]$styles[0].id
        Invoke-UiScrolling "desk-main-config" "prompt-style-$styleId" 8
        Invoke-UiScrolling "desk-main-config" "prompt-compile" 8
        Assert (Wait-UiText "提示词已编译" 12) "提示词编译没有完成"
        $resEl = Find-UiScrolling "desk-main-config" "prompt-result" 8
        Assert ($null -ne $resEl) "提示词编译结果面板没有显示"
        [void](Wait-UiTextScrolling "desk-main-config" "雨夜女剑客" 8)
        $blob = Get-UiTextBlob
        Assert ($blob.Contains("雨夜女剑客")) "正向提示词没有包含主体"
        Assert ($blob.Contains("负面提示词")) "提示词结果缺少负面提示词"
        Save-Screen "ux-13-config-prompts.png"
        [void](Set-ScrollPercent "desk-main-config" 0.0)
    }

    Run-Check "配置页-工作流 DAG 新建/编辑/依赖/保存/输入校验" {
        Assert ($script:ProjectId -ne "") "前置工程未创建"
        Invoke-Ui "config-cat-workflows"
        [void](Set-ScrollPercent "desk-main-config" 0.0)
        Assert-UiId "workflow-name" 8
        Set-UiText "workflow-name" "UX 验收工作流"
        Invoke-Ui "workflow-create"
        $wfs = Wait-Api "/api/v1/projects/$($script:ProjectId)/workflows?limit=50" { param($d) ($null -ne $d) -and (@($d | Where-Object { $null -ne $_ }).Count -ge 1) } 12 "create workflow"
        $wf = @($wfs) | Where-Object { $_.name -eq "UX 验收工作流" } | Select-Object -First 1
        Assert ($null -ne $wf) "工作流未创建"
        $script:WorkflowId = [string]$wf.id
        Invoke-UiScrolling "desk-main-config" "wf-node-n1" 10
        [void](Set-ScrollPercent "desk-main-config" 30.0)
        $el = Find-UiScrolling "desk-main-config" "workflow-node-prompt" 8
        Assert ($null -ne $el) "工作流节点编辑框没有出现"
        Set-UiText "workflow-node-prompt" "写一段关于 {{input.topic}} 的分镜描述"
        Invoke-UiScrolling "desk-main-config" "workflow-node-apply" 8
        Assert (Wait-UiTextScrolling "desk-main-config" "节点提示词已更新" 6) "节点提示词更新没有提示"
        Invoke-UiScrolling "desk-main-config" "workflow-add-node" 8
        Start-Sleep -Milliseconds 500
        # 新节点默认选中；编辑提示词并依赖 n1
        $el = Find-UiScrolling "desk-main-config" "workflow-node-prompt" 8
        Assert ($null -ne $el) "新节点编辑器没有出现"
        Set-UiText "workflow-node-prompt" "为 {{n1.text}} 生成关键帧"
        Invoke-UiScrolling "desk-main-config" "workflow-node-apply" 8
        $depEl = Find-UiByPrefixScrolling "desk-main-config" "workflow-dep-" 5 -exclude @("workflow-dep-none")
        if ($null -ne $depEl) {
            $depId = [string]$depEl.Current.AutomationId
            if ($depId -match "^workflow-dep-(.+)-n1$") { Invoke-Ui $depId }
        }
        Invoke-UiScrolling "desk-main-config" "workflow-save" 8
        $wfs2 = Wait-Api "/api/v1/projects/$($script:ProjectId)/workflows?limit=50" {
            param($d) ($null -ne $d) -and (@($d | Where-Object { $_ -and $_.id -eq $script:WorkflowId -and [int]$_.revision -ge 2 }).Count -eq 1)
        } 12 "save workflow"
        $wf2 = @($wfs2) | Where-Object { $_.id -eq $script:WorkflowId } | Select-Object -First 1
        Assert (@($wf2.doc.nodes).Count -ge 2) "工作流保存后节点数不足"
        Assert (Wait-UiText "工作流已保存" 8) "工作流保存没有提示"
        # 运行输入 JSON 校验（不真正调用模型）
        $inputEl = Find-UiScrolling "desk-main-config" "workflow-input" 8
        Assert ($null -ne $inputEl) "工作流运行输入框没有出现"
        Set-UiText "workflow-input" "{bad"
        Invoke-UiScrolling "desk-main-config" "workflow-run" 8
        Assert (Wait-UiTextScrolling "desk-main-config" "输入 JSON 错误" 6) "非法输入 JSON 没有校验提示"
        Set-UiText "workflow-input" "{}"
        $script:Metrics.workflowRevision = [int]$wf2.revision
        $script:Metrics.workflowNodes = @($wf2.doc.nodes).Count
        Save-Screen "ux-14-config-workflows.png"
        [void](Set-ScrollPercent "desk-main-config" 0.0)
    }

    Run-Check "配置页-角色卡/用量/设备/更新/诊断" {
        Invoke-Ui "config-cat-characters"
        [void](Set-ScrollPercent "desk-main-config" 0.0)
        Assert (Wait-UiText "角色卡" 5) "角色卡页没有加载"
        Assert (Wait-UiText "林夜" 5) "角色卡夹具没有显示"
        Assert (Wait-UiText "雨夜女剑客" 4) "角色卡描述没有显示"

        Invoke-Ui "config-cat-cost"
        [void](Set-ScrollPercent "desk-main-config" 0.0)
        Assert (Wait-UiText "用量" 5) "用量页没有加载"
        Assert (Wait-UiText "预算" 5) "预算面板没有加载"
        Assert (Wait-UiText "调用" 4) "用量统计没有加载"

        Invoke-Ui "config-cat-devices"
        [void](Set-ScrollPercent "desk-main-config" 0.0)
        Assert (Wait-UiText "设备配对" 5) "设备配对页没有加载"
        Assert (Wait-UiText "公网 P2P" 5) "P2P 面板没有加载"

        Invoke-Ui "config-cat-update"
        [void](Set-ScrollPercent "desk-main-config" 0.0)
        Assert-UiId "update-check" 8
        Assert (Wait-UiText "自动更新" 4) "更新页没有加载"
        Invoke-Ui "update-check"
        Start-Sleep -Milliseconds 400
        [void](Wait-Until {
                $btn = Get-UiElement "update-check" 0.15
                return ($null -ne $btn -and $btn.Current.IsEnabled)
            } 15 "update check done")
        Save-Screen "ux-15-config-update.png"

        Invoke-Ui "config-cat-diagnostics"
        [void](Set-ScrollPercent "desk-main-config" 0.0)
        Assert (Wait-UiText "健康检查" 5) "诊断页没有加载"
        Assert (Wait-UiText "database" 5) "诊断健康检查项没有显示"
        Assert (Wait-UiText "schema 21" 5) "诊断页 schema 版本不是 21"
    }

    # ---------------- 托盘 / 单实例
    Run-Check "托盘-关窗后台/再次启动恢复窗口" {
        [void][UxNative]::ShowWindow($script:Hwnd, 9)
        [void][UxNative]::SetForegroundWindow($script:Hwnd)
        Start-Sleep -Milliseconds 500
        Save-Screen "ux-16-tray-visible.png"
        [void][UxNative]::PostMessageW($script:Hwnd, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero)
        Start-Sleep -Milliseconds 1500
        $script:App.Refresh()
        Assert (-not $script:App.HasExited) "默认关窗直接退出了进程（应进托盘）"
        Assert (-not [UxNative]::IsWindowVisible($script:Hwnd)) "关窗后窗口仍可见"
        Save-Screen "ux-16-tray-hidden.png"
        $reopen = Start-Process -FilePath $script:DefaultExe -PassThru
        $exited = $reopen.WaitForExit(15000)
        if (-not $exited) { try { Stop-Process -Id $reopen.Id -Force -ErrorAction SilentlyContinue } catch { } }
        Assert $exited "再次启动没有在 15 秒内退出（单实例失效）"
        Assert ($reopen.ExitCode -eq 0) "再次启动退出码 $($reopen.ExitCode)"
        $visible = Wait-Until { [UxNative]::IsWindowVisible($script:Hwnd) } 10 "window restored"
        Assert $visible "再次启动没有恢复窗口"
        $script:App.Refresh()
        Assert (-not $script:App.HasExited) "恢复窗口后前台进程已退出"
        $svcNow = @(Get-SdwProcesses | Where-Object { $_.Name -eq "sdwd.exe" -and $_.CommandLine -match "--service" })
        Assert ($svcNow.Count -eq 1) "托盘恢复后后台服务进程数异常: $($svcNow.Count)"
        Start-Sleep -Milliseconds 500
        Save-Screen "ux-16-tray-restored.png"
    }

    # ---------------- 配置页：关闭行为改为退出进程（真实验证）
    Run-Check "桌面设置-退出进程关闭窗口与服务" {
        Invoke-Ui "tab-config"
        Invoke-Ui "config-cat-desktop"
        [void](Set-ScrollPercent "desk-main-config" 0.0)
        Invoke-Ui "close-behavior-exit"
        [void](Wait-Until {
                $v = Api-GetData "/api/v1/config/desktop/default/resolve?scope=global"
                return ($v.value.close_behavior -eq "exit")
            } 10 "save close_behavior exit")
        Assert (Wait-UiText "已保存" 5) "切换退出进程后没有保存提示"
        [void][UxNative]::PostMessageW($script:Hwnd, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero)
        $exited = Wait-Until {
            $script:App.Refresh()
            return $script:App.HasExited
        } 10 "app exit on close"
        Assert $exited "close_behavior=exit 后前台进程没有退出"
        $svcGone = Wait-Until {
            @(Get-SdwProcesses | Where-Object { $_.Name -eq "sdwd.exe" -and $_.CommandLine -match "--service" }).Count -eq 0
        } 8 "service exit on close"
        Assert $svcGone "close_behavior=exit 后后台服务没有退出"
    }

    # ---------------- 控制台闪烁检查
    if ($script:WatchStarted -and -not $script:WatchStopped) {
        $maxConsoles = [UxNative]::StopConsoleWatch()
        $script:WatchStopped = $true
        $script:Metrics.maxVisibleConsoles = $maxConsoles
        Run-Check "桌面操作不闪命令行窗口" {
            Assert ($maxConsoles -eq 0) "操作过程中出现过可见控制台窗口: maxVisibleConsoles=$maxConsoles"
        }
    }

    if ($script:Failures.Count -eq 0) {
        Log "==== UX GUI TEST PASS ===="
        $exitCode = 0
    } else {
        Log ("==== UX GUI TEST FAIL ({0} failed) ====" -f $script:Failures.Count)
        $exitCode = 1
    }
}
catch {
    $msg = $_.Exception.Message + " (line=" + $_.InvocationInfo.ScriptLineNumber + ")"
    Log "FATAL: $msg"
    [void]$script:Failures.Add("FATAL: $msg")
    try { Save-Screen "ux-fatal.png" } catch { }
    $exitCode = 1
}
finally {
    if ($script:WatchStarted -and -not $script:WatchStopped) {
        try {
            $maxConsoles = [UxNative]::StopConsoleWatch()
            $script:Metrics.maxVisibleConsoles = $maxConsoles
        } catch { }
    }
    Copy-RunLogs
    Stop-SdwProcesses
    Save-Detail
    if ($exitCode -eq 0) {
        Save-Result $true ""
    } else {
        $summary = ($script:Failures | Select-Object -First 6) -join " | "
        if (-not $summary) { $summary = "unknown failure" }
        Save-Result $false $summary
    }
    foreach ($name in $script:SavedEnv.Keys) {
        try { [Environment]::SetEnvironmentVariable($name, $script:SavedEnv[$name], "Process") } catch { }
    }
    if (-not $KeepHome -and $env:SDW_HOME -and $env:SDW_HOME -like "*sdw-ux-home*") {
        try { Remove-Item -Recurse -Force $env:SDW_HOME -ErrorAction SilentlyContinue } catch { }
    }
}
exit $exitCode
