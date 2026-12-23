#requires -Version 5.1
<#
.SYNOPSIS
Real image/video generation acceptance for the Rune desktop app.

.DESCRIPTION
Runs inside a Windows EBK guest. The script installs the real package, configures
real Ark model routes, then uses Windows UI Automation to create a project and
image/video jobs through the Rune window. Cost confirmations are also clicked in
the UI. It verifies the downloaded image and video files and checks that task
details render as structured fields rather than raw JSON.

The script never creates placeholder media. A missing key, failed API call, or
invalid media file fails the run.
#>

[CmdletBinding()]
param(
    [string]$Setup = "",
    [string]$InstallDir = "",
    [int]$Port = 18901,
    [string]$DataHome = "",
    [string]$Artifacts = "",
    [string]$ResultPath = "",
    [string]$EnvFile = "",
    [int]$TimeoutSec = 60,
    [int]$InstallerTimeoutSec = 900,
    [int]$ImageTimeoutSec = 420,
    [int]$VideoTimeoutSec = 1200,
    [int]$ImageWidth = 1024,
    [int]$ImageHeight = 1024,
    [int]$VideoWidth = 1280,
    [int]$VideoHeight = 720,
    [int]$VideoDurationSec = 5,
    [int]$VideoFps = 24,
    [long]$Seed = 20261222,
    [switch]$SkipInstall,
    [switch]$KeepHome
)

$ErrorActionPreference = "Stop"
try {
    [Console]::OutputEncoding = New-Object System.Text.UTF8Encoding -ArgumentList @($false)
} catch { }

$script:Share = $Artifacts
if ([string]::IsNullOrWhiteSpace($script:Share)) {
    $script:Share = Join-Path $env:TEMP "sdw-ebk-generation"
}
[IO.Directory]::CreateDirectory($script:Share) | Out-Null
if ([string]::IsNullOrWhiteSpace($ResultPath)) {
    $ResultPath = Join-Path $script:Share "RESULT_generation.json"
}

$script:LogPath = Join-Path $script:Share "generation-gui.log"
$script:DetailPath = Join-Path $script:Share "generation-detail.json"
$script:Base = "http://127.0.0.1:$Port"
$script:Hwnd = [IntPtr]::Zero
$script:Root = $null
$script:App = $null
$script:Metrics = [ordered]@{}
$script:HomeDir = $DataHome
$script:InstallDir = $InstallDir
$script:KeyName = ""
$script:ArkBase = ""

$script:AllowedEnv = @(
    "ARK_API_KEY",
    "DOUBAO_API_KEY",
    "ARK_BASE_URL",
    "SDW_GEN_IMAGE_MODEL",
    "SDW_GEN_VIDEO_MODEL",
    "SDW_GEN_TEXT_MODEL",
    "SDW_GEN_SEED"
)

function Log([string]$Message) {
    $line = "[{0:HH:mm:ss}] {1}" -f (Get-Date), $Message
    Write-Host $line
    try {
        [IO.File]::AppendAllText(
            $script:LogPath,
            $line + "`r`n",
            (New-Object System.Text.UTF8Encoding -ArgumentList @($false))
        )
    } catch { }
}

function Assert([bool]$Condition, [string]$Message) {
    if (-not $Condition) { throw $Message }
}

function Save-Result([bool]$Passed, [string]$Message) {
    $payload = [ordered]@{
        status = $(if ($Passed) { "pass" } else { "fail" })
        at     = (Get-Date).ToString("o")
        host   = $env:COMPUTERNAME
        user   = $env:USERNAME
    }
    if ($Passed) {
        $payload["metrics"] = $script:Metrics
    } elseif (-not [string]::IsNullOrWhiteSpace($Message)) {
        $payload["error_hex"] = (
            [BitConverter]::ToString([Text.Encoding]::UTF8.GetBytes($Message)) -replace "-", ""
        ).ToLowerInvariant()
    }
    try {
        $json = $payload | ConvertTo-Json -Depth 16
        [IO.File]::WriteAllText(
            $ResultPath,
            $json,
            (New-Object System.Text.UTF8Encoding -ArgumentList @($false))
        )
    } catch { }
}

function Save-Detail([bool]$Passed, [string]$Message) {
    $payload = [ordered]@{
        status = $(if ($Passed) { "pass" } else { "fail" })
        at     = (Get-Date).ToString("o")
        metrics = $script:Metrics
    }
    if (-not $Passed -and -not [string]::IsNullOrWhiteSpace($Message)) {
        $payload["error_hex"] = (
            [BitConverter]::ToString([Text.Encoding]::UTF8.GetBytes($Message)) -replace "-", ""
        ).ToLowerInvariant()
    }
    try {
        $json = $payload | ConvertTo-Json -Depth 16
        [IO.File]::WriteAllText(
            $script:DetailPath,
            $json,
            (New-Object System.Text.UTF8Encoding -ArgumentList @($false))
        )
    } catch { }
}

function Import-KeyValueFile([string]$FilePath, [string[]]$Allowed) {
    if ([string]::IsNullOrWhiteSpace($FilePath) -or -not (Test-Path -LiteralPath $FilePath)) {
        return 0
    }
    $loaded = 0
    foreach ($line in [IO.File]::ReadAllLines($FilePath, [Text.Encoding]::UTF8)) {
        $trimmed = $line.Trim()
        if (-not $trimmed -or $trimmed.StartsWith("#")) { continue }
        $idx = $trimmed.IndexOf("=")
        if ($idx -lt 1) { continue }
        $name = $trimmed.Substring(0, $idx).Trim()
        if ($Allowed -notcontains $name) { continue }
        if (-not [string]::IsNullOrWhiteSpace(
                [Environment]::GetEnvironmentVariable($name, "Process")
            )) {
            continue
        }
        $value = $trimmed.Substring($idx + 1).Trim()
        if ($value.Length -ge 2 -and $value.StartsWith('"') -and $value.EndsWith('"')) {
            try {
                $value = [string]($value | ConvertFrom-Json)
            } catch {
                $value = $value.Trim('"')
            }
        } elseif ($value.Length -ge 2 -and $value.StartsWith("'") -and $value.EndsWith("'")) {
            $value = $value.Trim("'")
        }
        if ([string]::IsNullOrWhiteSpace($value)) { continue }
        [Environment]::SetEnvironmentVariable($name, $value, "Process")
        $loaded++
    }
    return $loaded
}

function Get-EnvOrDefault([string]$Name, [string]$DefaultValue) {
    $value = [Environment]::GetEnvironmentVariable($Name, "Process")
    if ([string]::IsNullOrWhiteSpace($value)) { return $DefaultValue }
    return $value.Trim()
}

Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class GenerationNative {
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags, int dx, int dy, int data, UIntPtr extra);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
}
"@

function Capture-Screen([string]$Name) {
    $bounds = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bmp = New-Object System.Drawing.Bitmap -ArgumentList @($bounds.Width, $bounds.Height)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    try {
        $g.CopyFromScreen($bounds.Location, [System.Drawing.Point]::Empty, $bounds.Size)
    } finally {
        $g.Dispose()
    }
    $path = Join-Path $script:Share $Name
    $bmp.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
}

function Save-Screen([string]$Name) {
    try {
        Capture-Screen $Name
        Log "screenshot $Name"
    } catch {
        Log "screenshot failed for ${Name}: $($_.Exception.Message)"
    }
}

function Wait-Until([scriptblock]$Condition, [double]$Seconds, [string]$Label) {
    $deadline = (Get-Date).AddSeconds($Seconds)
    while ((Get-Date) -lt $deadline) {
        try {
            if (& $Condition) { return $true }
        } catch { }
        Start-Sleep -Milliseconds 150
    }
    Log "wait timeout: $Label"
    return $false
}

function Api-Raw(
    [string]$Method,
    [string]$Path,
    $Body = $null,
    [string]$ContentType = "application/json; charset=utf-8"
) {
    $uri = $script:Base + $Path
    $lastError = ""
    for ($i = 0; $i -lt 4; $i++) {
        try {
            $params = @{
                Uri             = $uri
                Method          = $Method
                UseBasicParsing = $true
                TimeoutSec      = 30
            }
            if ($null -ne $Body) {
                if ($Body -is [string]) {
                    $params["Body"] = $Body
                } else {
                    $params["Body"] = ($Body | ConvertTo-Json -Depth 16 -Compress)
                }
                $params["ContentType"] = $ContentType
            }
            $response = Invoke-WebRequest @params
            $text = ""
            try {
                if ($null -ne $response.RawContentStream) {
                    $text = [Text.Encoding]::UTF8.GetString(
                        $response.RawContentStream.ToArray()
                    )
                }
            } catch { }
            if (-not $text) { $text = [string]$response.Content }
            if ($text) { return ($text | ConvertFrom-Json) }
            return $null
        } catch {
            $lastError = $_.Exception.Message
            Start-Sleep -Milliseconds (200 * ($i + 1))
        }
    }
    throw "API $Method $Path failed: $lastError"
}

function Api-GetData([string]$Path) {
    $response = Api-Raw "GET" $Path
    if ($null -eq $response) { return $null }
    return $response.data
}

function Api-PutData([string]$Path, $Body) {
    $response = Api-Raw "PUT" $Path $Body
    if ($null -eq $response) { return $null }
    return $response.data
}

function Wait-Api(
    [string]$Path,
    [scriptblock]$Condition,
    [double]$Seconds,
    [string]$Label
) {
    $deadline = (Get-Date).AddSeconds($Seconds)
    $last = $null
    while ((Get-Date) -lt $deadline) {
        try {
            $last = Api-GetData $Path
            if (& $Condition $last) { return $last }
        } catch { }
        Start-Sleep -Milliseconds 250
    }
    throw "API wait timeout: $Label"
}

function Download-ApiFile([string]$Path, [string]$OutFile) {
    $lastError = ""
    for ($i = 0; $i -lt 4; $i++) {
        try {
            Invoke-WebRequest `
                -Uri ($script:Base + $Path) `
                -Method Get `
                -OutFile $OutFile `
                -UseBasicParsing `
                -TimeoutSec 180
            if (Test-Path -LiteralPath $OutFile) {
                $size = (Get-Item -LiteralPath $OutFile).Length
                if ($size -gt 0) { return [int64]$size }
            }
            $lastError = "empty file"
        } catch {
            $lastError = $_.Exception.Message
            Start-Sleep -Milliseconds (300 * ($i + 1))
        }
    }
    throw "download $Path failed: $lastError"
}

function Refresh-Root {
    $script:Root = [System.Windows.Automation.AutomationElement]::FromHandle($script:Hwnd)
}

function Get-UiElement([string]$Id, [double]$TimeoutSec = 0) {
    $deadline = (Get-Date).AddSeconds($TimeoutSec)
    while ($true) {
        try {
            if ($null -eq $script:Root) { Refresh-Root }
            $condition = New-Object System.Windows.Automation.PropertyCondition(
                [System.Windows.Automation.AutomationElement]::AutomationIdProperty,
                $Id
            )
            $el = $script:Root.FindFirst(
                [System.Windows.Automation.TreeScope]::Descendants,
                $condition
            )
            if ($null -ne $el) { return $el }
        } catch {
            $script:Root = $null
        }
        if ((Get-Date) -ge $deadline) { return $null }
        Start-Sleep -Milliseconds 100
    }
}

function Wait-UiId([string]$Id, [double]$TimeoutSec = 8) {
    $el = Get-UiElement $Id $TimeoutSec
    if ($null -eq $el) { throw "UI element not found: $Id" }
    return $el
}

function Get-UiName([string]$Id, [double]$TimeoutSec = 5) {
    $el = Get-UiElement $Id $TimeoutSec
    if ($null -eq $el) { throw "UI element not found: $Id" }
    return [string]$el.Current.Name
}

function Invoke-Element($Element, [string]$Id) {
    $current = $Element.Current
    if (-not $current.IsEnabled) { throw "UI disabled: $Id" }
    $pattern = $null
    if ($Element.TryGetCurrentPattern(
            [System.Windows.Automation.InvokePattern]::Pattern,
            [ref]$pattern
        )) {
        $pattern.Invoke()
        Start-Sleep -Milliseconds 220
        return
    }
    $rect = $current.BoundingRectangle
    if ($rect.Width -le 0 -or $rect.Height -le 0) {
        throw "UI element has no bounds: $Id"
    }
    [void][GenerationNative]::SetForegroundWindow($script:Hwnd)
    Start-Sleep -Milliseconds 80
    $x = [int]($rect.X + $rect.Width / 2)
    $y = [int]($rect.Y + $rect.Height / 2)
    [void][GenerationNative]::SetCursorPos($x, $y)
    Start-Sleep -Milliseconds 100
    [GenerationNative]::mouse_event(0x0002, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 40
    [GenerationNative]::mouse_event(0x0004, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 220
}

function Invoke-Ui([string]$Id, [double]$TimeoutSec = 8) {
    $deadline = (Get-Date).AddSeconds($TimeoutSec)
    $last = "not found"
    while ((Get-Date) -lt $deadline) {
        $el = Get-UiElement $Id 0.35
        if ($null -ne $el) {
            try {
                if ($el.Current.IsEnabled) {
                    Invoke-Element $el $Id
                    return
                }
                $last = "disabled"
            } catch {
                $last = $_.Exception.Message
            }
        }
        Start-Sleep -Milliseconds 120
    }
    throw "Invoke-Ui failed: $Id ($last)"
}

function Set-UiText([string]$Id, [string]$Value, [double]$TimeoutSec = 8) {
    $deadline = (Get-Date).AddSeconds($TimeoutSec)
    $last = "not found"
    while ((Get-Date) -lt $deadline) {
        $el = Get-UiElement $Id 0.35
        if ($null -ne $el) {
            try {
                $pattern = $null
                if ($el.TryGetCurrentPattern(
                        [System.Windows.Automation.ValuePattern]::Pattern,
                        [ref]$pattern
                    )) {
                    $pattern.SetValue($Value)
                    Start-Sleep -Milliseconds 180
                    try {
                        if ([string]$pattern.Current.Value -eq $Value) { return }
                    } catch {
                        return
                    }
                    $last = "value mismatch"
                } else {
                    $last = "no ValuePattern"
                }
                $rect = $el.Current.BoundingRectangle
                [void][GenerationNative]::SetForegroundWindow($script:Hwnd)
                [void][GenerationNative]::SetCursorPos(
                    [int]($rect.X + $rect.Width / 2),
                    [int]($rect.Y + $rect.Height / 2)
                )
                Start-Sleep -Milliseconds 100
                [GenerationNative]::mouse_event(0x0002, 0, 0, 0, [UIntPtr]::Zero)
                [GenerationNative]::mouse_event(0x0004, 0, 0, 0, [UIntPtr]::Zero)
                Start-Sleep -Milliseconds 120
                Set-Clipboard -Value $Value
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
    throw "Set-UiText failed: $Id ($last)"
}

function Get-UiNames {
    $names = New-Object System.Collections.ArrayList
    try {
        if ($null -eq $script:Root) { Refresh-Root }
        $all = $script:Root.FindAll(
            [System.Windows.Automation.TreeScope]::Descendants,
            [System.Windows.Automation.Condition]::TrueCondition
        )
        foreach ($el in $all) {
            try {
                $name = [string]$el.Current.Name
                if ($name) { [void]$names.Add($name) }
            } catch { }
        }
    } catch {
        $script:Root = $null
    }
    return @($names)
}

function Get-UiNamesScrolling([string]$PaneId) {
    $names = New-Object System.Collections.Generic.HashSet[string]
    foreach ($percent in @(0.0, 25.0, 50.0, 75.0, 100.0)) {
        [void](Set-ScrollPercent $PaneId $percent)
        Start-Sleep -Milliseconds 180
        foreach ($name in @(Get-UiNames)) {
            if (-not [string]::IsNullOrWhiteSpace($name)) {
                [void]$names.Add($name)
            }
        }
    }
    return @($names)
}

function Get-UiCountByPrefix([string]$Prefix) {
    $count = 0
    try {
        if ($null -eq $script:Root) { Refresh-Root }
        $all = $script:Root.FindAll(
            [System.Windows.Automation.TreeScope]::Descendants,
            [System.Windows.Automation.Condition]::TrueCondition
        )
        foreach ($el in $all) {
            try {
                if (([string]$el.Current.AutomationId).StartsWith($Prefix)) { $count++ }
            } catch { }
        }
    } catch {
        $script:Root = $null
    }
    return $count
}

function Set-ScrollPercent([string]$Id, [double]$Percent) {
    $el = Get-UiElement $Id 1.5
    if ($null -eq $el) { return $false }
    $pattern = $null
    try {
        if ($el.TryGetCurrentPattern(
                [System.Windows.Automation.ScrollPattern]::Pattern,
                [ref]$pattern
            )) {
            $pattern.SetScrollPercent(-1.0, $Percent)
            Start-Sleep -Milliseconds 260
            return $true
        }
    } catch { }
    return $false
}

function Find-UiScrolling([string]$PaneId, [string]$Id, [double]$TimeoutSec = 10) {
    $deadline = (Get-Date).AddSeconds($TimeoutSec)
    $steps = @(0.0, 25.0, 50.0, 75.0, 100.0)
    while ((Get-Date) -lt $deadline) {
        foreach ($percent in $steps) {
            [void](Set-ScrollPercent $PaneId $percent)
            $el = Get-UiElement $Id 0.2
            if ($null -ne $el) { return $el }
        }
        Start-Sleep -Milliseconds 120
    }
    return $null
}

function Invoke-UiScrolling([string]$PaneId, [string]$Id, [double]$TimeoutSec = 12) {
    $deadline = (Get-Date).AddSeconds($TimeoutSec)
    while ((Get-Date) -lt $deadline) {
        $el = Find-UiScrolling $PaneId $Id 1.4
        if ($null -ne $el) {
            try {
                if ($el.Current.IsEnabled) {
                    Invoke-Element $el $Id
                    return
                }
            } catch { }
        }
        Start-Sleep -Milliseconds 150
    }
    throw "Invoke-UiScrolling failed: $Id"
}

function Get-MaxUiCount([string]$PaneId, [string]$Prefix) {
    $max = 0
    foreach ($percent in @(0.0, 25.0, 50.0, 75.0, 100.0)) {
        [void](Set-ScrollPercent $PaneId $percent)
        Start-Sleep -Milliseconds 180
        $current = Get-UiCountByPrefix $Prefix
        if ($current -gt $max) { $max = $current }
    }
    return $max
}

function Set-ModelRoute([string]$Role, [string]$Model, [int]$TimeoutSeconds) {
    $route = [ordered]@{
        enabled     = $true
        provider    = "ark"
        base_url    = $script:ArkBase
        model       = $Model
        api_key_env = $script:KeyName
        timeout_secs = $TimeoutSeconds
    }
    [void](Api-PutData ("/api/v1/config/models/" + $Role + "?scope=global") @{ value = $route })
    $resolved = Api-GetData ("/api/v1/config/models/" + $Role + "/resolve?scope=global")
    Assert ($null -ne $resolved -and $null -ne $resolved.value) "model route $Role did not resolve"
    Assert ([string]$resolved.value.provider -eq "ark") "model route $Role provider mismatch"
    Assert ([string]$resolved.value.model -eq $Model) "model route $Role model mismatch"
    Assert ([string]$resolved.value.api_key_env -eq $script:KeyName) "model route $Role key env mismatch"
}

function Get-JobIds {
    $jobs = @(Api-GetData "/api/v1/jobs?limit=100")
    $ids = New-Object System.Collections.ArrayList
    foreach ($job in $jobs) {
        if ($null -ne $job -and $job.id) { [void]$ids.Add([string]$job.id) }
    }
    return @($ids)
}

function Wait-GenerationJob(
    [string]$Kind,
    [string]$ProjectId,
    [string[]]$BeforeIds,
    [int]$TimeoutSeconds,
    [string]$CostShot
) {
    $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
    $approvals = 0
    $capturedCost = $false
    $last = "no job"
    while ((Get-Date) -lt $deadline) {
        $approveButton = Get-UiElement "cost-approve" 0.05
        if ($null -ne $approveButton -and $approveButton.Current.IsEnabled) {
            if (-not $capturedCost) {
                Save-Screen $CostShot
                $capturedCost = $true
            }
            Invoke-Ui "cost-approve" 3
            $approvals++
            Start-Sleep -Milliseconds 250
            continue
        }

        $jobs = @()
        try {
            $jobs = @(Api-GetData "/api/v1/jobs?limit=100")
        } catch {
            $last = $_.Exception.Message
            Start-Sleep -Milliseconds 300
            continue
        }

        $candidate = $null
        foreach ($job in $jobs) {
            if ($null -eq $job) { continue }
            if ([string]$job.kind -ne $Kind) { continue }
            if ([string]$job.project_id -ne $ProjectId) { continue }
            if ($BeforeIds -contains [string]$job.id) { continue }
            $candidate = $job
            break
        }
        if ($null -eq $candidate) {
            Start-Sleep -Milliseconds 350
            continue
        }

        $state = [string]$candidate.state
        if ($state -eq "succeeded") {
            return [pscustomobject]@{
                Job = $candidate
                CostApprovals = $approvals
            }
        }
        if ($state -eq "failed" -or $state -eq "cancelled") {
            throw "Job $($candidate.id) ended as ${state}: $($candidate.error)"
        }
        $last = "job $($candidate.id) state=$state"
        Start-Sleep -Milliseconds 350
    }
    throw "Timed out waiting for $Kind job ($last)"
}

function Ensure-JobKind([string]$Kind) {
    for ($i = 0; $i -lt 8; $i++) {
        $name = Get-UiName "job-kind-cycle" 5
        if ($name.EndsWith($Kind)) { return }
        Invoke-Ui "job-kind-cycle" 5
        Start-Sleep -Milliseconds 180
    }
    throw "Could not select job kind $Kind"
}

function Select-FirstGeneratedImage {
    $enabled = Wait-Until {
        $el = Get-UiElement "job-first-frame" 0.2
        return ($null -ne $el -and $el.Current.IsEnabled)
    } 20 "first-frame button enabled"
    Assert $enabled "first-frame button never became enabled"
    $before = Get-UiName "job-first-frame" 3
    Invoke-Ui "job-first-frame" 5
    Start-Sleep -Milliseconds 400
    $after = Get-UiName "job-first-frame" 3
    Assert ($after -ne $before) "first-frame selection did not change"
}

function Assert-ImageFile([string]$Path) {
    $bytes = (Get-Item -LiteralPath $Path).Length
    Assert ($bytes -ge 2048) "generated image is too small: $bytes bytes"
    $image = [System.Drawing.Image]::FromFile($Path)
    try {
        $width = [int]$image.Width
        $height = [int]$image.Height
    } finally {
        $image.Dispose()
    }
    Assert ($width -ge 256 -and $height -ge 256) "generated image dimensions are invalid: ${width}x${height}"
    $bmp = New-Object System.Drawing.Bitmap -ArgumentList @($Path)
    try {
        $colors = New-Object 'System.Collections.Generic.HashSet[int]'
        $sx = [Math]::Max(1, [int]($bmp.Width / 16))
        $sy = [Math]::Max(1, [int]($bmp.Height / 16))
        for ($y = 0; $y -lt $bmp.Height; $y += $sy) {
            for ($x = 0; $x -lt $bmp.Width; $x += $sx) {
                [void]$colors.Add($bmp.GetPixel($x, $y).ToArgb())
            }
        }
    } finally {
        $bmp.Dispose()
    }
    Assert ($colors.Count -ge 12) "generated image looks like a flat placeholder ($($colors.Count) colors)"
    return [ordered]@{
        bytes  = [int64]$bytes
        width  = $width
        height = $height
        colors = $colors.Count
    }
}

function Assert-VideoFile([string]$Path, [string]$Ffprobe, [string]$Ffmpeg) {
    $bytes = (Get-Item -LiteralPath $Path).Length
    Assert ($bytes -ge 8192) "generated video is too small: $bytes bytes"
    $savedErrorAction = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    $probeRaw = & $Ffprobe -v error -select_streams v:0 -show_entries "stream=codec_name,width,height,r_frame_rate,nb_frames" -show_entries "format=duration,size" -of json $Path 2>&1
    $probeCode = $LASTEXITCODE
    $ErrorActionPreference = $savedErrorAction
    $probeText = (@($probeRaw) | ForEach-Object { [string]$_ }) -join "`n"
    Assert ($probeCode -eq 0) "ffprobe failed: $probeText"
    $meta = $probeText | ConvertFrom-Json
    $stream = @($meta.streams) | Select-Object -First 1
    Assert ($null -ne $stream) "ffprobe returned no video stream"
    $width = [int]$stream.width
    $height = [int]$stream.height
    $codec = [string]$stream.codec_name
    $duration = [double]$meta.format.duration
    Assert (-not [string]::IsNullOrWhiteSpace($codec)) "video codec is empty"
    Assert ($width -ge 256 -and $height -ge 256) "video dimensions are invalid: ${width}x${height}"
    Assert ($duration -gt 0.2) "video duration is invalid: $duration"

    $savedErrorAction = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    $decodeRaw = & $Ffmpeg -v error -i $Path -f null - 2>&1
    $decodeCode = $LASTEXITCODE
    $ErrorActionPreference = $savedErrorAction
    $decodeText = (@($decodeRaw) | ForEach-Object { [string]$_ }) -join "`n"
    Assert ($decodeCode -eq 0) "ffmpeg decode failed: $decodeText"
    return [ordered]@{
        bytes    = [int64]$bytes
        codec    = $codec
        width    = $width
        height   = $height
        duration = $duration
    }
}

function Assert-StructuredJobDetail([string]$JobId, [string]$ExpectedModel, [int]$MinimumFields) {
    Invoke-UiScrolling "desk-main-jobs" ("job-" + $JobId) 12
    $outputCard = Find-UiScrolling "desk-main-jobs" "job-output-detail" 12
    Assert ($null -ne $outputCard) "job output detail card not found"
    $inputFields = Get-MaxUiCount "desk-main-jobs" "job-input-field-"
    $outputFields = Get-MaxUiCount "desk-main-jobs" "job-output-field-"
    $total = $inputFields + $outputFields
    Assert ($total -ge $MinimumFields) "job detail has too few structured fields: $total"
    $blob = (Get-UiNamesScrolling "desk-main-jobs") -join "`n"
    Assert ($blob.Contains($ExpectedModel)) "job detail does not show model $ExpectedModel"
    Assert (-not ($blob -match '"asset_id"\s*:')) "job detail still renders raw JSON"
    return [ordered]@{
        input_fields  = $inputFields
        output_fields = $outputFields
    }
}

function Copy-RunLogs {
    try {
        foreach ($pair in @(
                @((Join-Path $env:TEMP "sdw-gen-app-out.log"), "generation-desktop-stdout.log"),
                @((Join-Path $env:TEMP "sdw-gen-app-err.log"), "generation-desktop-stderr.log")
            )) {
            if (Test-Path -LiteralPath $pair[0]) {
                Copy-Item -Force -LiteralPath $pair[0] -Destination (Join-Path $script:Share $pair[1])
            }
        }
    } catch { }
    try {
        if ($script:HomeDir) {
            $logDir = Join-Path $script:HomeDir "logs"
            foreach ($name in @("sdwd.log", "desktop.log")) {
                $src = Join-Path $logDir $name
                if (Test-Path -LiteralPath $src) {
                    Copy-Item -Force -LiteralPath $src -Destination (
                        Join-Path $script:Share ("generation-" + $name)
                    )
                }
            }
        }
    } catch { }
}

function Stop-AppProcesses {
    try {
        if ($script:App -and -not $script:App.HasExited) {
            Stop-Process -Id $script:App.Id -Force -ErrorAction SilentlyContinue
        }
    } catch { }
    try {
        Get-Process SDWorkflow, sdw-desktop, sdwd -ErrorAction SilentlyContinue |
            ForEach-Object {
                try { Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue } catch { }
            }
    } catch { }
}

$exitCode = 1
$fatalMessage = ""
try {
    if (Test-Path -LiteralPath $script:LogPath) {
        Remove-Item -Force -LiteralPath $script:LogPath -ErrorAction SilentlyContinue
    }
    Log "==== SDWorkflow real generation acceptance start ===="
    Log ("share={0} result={1}" -f $script:Share, $ResultPath)

    for ($i = 0; $i -lt 90; $i++) {
        if (-not (Get-Process FirstLogonAnim -ErrorAction SilentlyContinue)) { break }
        Start-Sleep -Seconds 2
    }

    $loadedFromOem = Import-KeyValueFile $EnvFile $script:AllowedEnv
    if ($loadedFromOem -gt 0) {
        Log "loaded $loadedFromOem allowlisted runtime variables from OEM payload"
    }
    if (-not [string]::IsNullOrWhiteSpace($EnvFile) -and (Test-Path -LiteralPath $EnvFile)) {
        try {
            Remove-Item -Force -LiteralPath $EnvFile -ErrorAction Stop
            Log "removed the OEM credential file after loading it"
        } catch {
            Log "could not remove the OEM credential file: $($_.Exception.Message)"
        }
    }

    if ([string]::IsNullOrWhiteSpace($script:InstallDir)) {
        $script:InstallDir = Join-Path $env:LOCALAPPDATA "Programs\SDWorkflow"
    }
    $defaultExe = Join-Path $script:InstallDir "SDWorkflow.exe"
    $serviceExe = Join-Path $script:InstallDir "sdwd.exe"
    $ffmpeg = Join-Path $script:InstallDir "bin\ffmpeg.exe"
    $ffprobe = Join-Path $script:InstallDir "bin\ffprobe.exe"

    if (-not $SkipInstall) {
        if ([string]::IsNullOrWhiteSpace($Setup)) {
            $candidate = Join-Path "C:\OEM" "SDWorkflow-setup.exe"
            if (Test-Path -LiteralPath $candidate) { $Setup = $candidate }
        }
        Assert (-not [string]::IsNullOrWhiteSpace($Setup) -and (Test-Path -LiteralPath $Setup)) "setup package not found"

        $seedBin = Join-Path $script:InstallDir "bin"
        New-Item -ItemType Directory -Force -Path $seedBin | Out-Null
        foreach ($pair in @(
                @("ffmpeg.exe", "ffmpeg.exe"),
                @("ffprobe.exe", "ffprobe.exe")
            )) {
            foreach ($sourceDir in @("C:\OEM", $script:Share)) {
                $seedSrc = Join-Path $sourceDir $pair[0]
                if (Test-Path -LiteralPath $seedSrc) {
                    Copy-Item -Force -LiteralPath $seedSrc -Destination (
                        Join-Path $seedBin $pair[1]
                    )
                    break
                }
            }
        }

        $localSetup = Join-Path $env:TEMP "sdw-generation-setup.exe"
        Copy-Item -Force -LiteralPath $Setup -Destination $localSetup
        Log "running silent installer"
        $installer = Start-Process -FilePath $localSetup -ArgumentList "/S" -PassThru
        if (-not $installer.WaitForExit($InstallerTimeoutSec * 1000)) {
            try { Stop-Process -Id $installer.Id -Force -ErrorAction SilentlyContinue } catch { }
            throw "installer timed out after $InstallerTimeoutSec seconds"
        }
        Assert ($installer.ExitCode -eq 0) "installer exit code $($installer.ExitCode)"
        Log "installer completed"
    }

    Assert (Test-Path -LiteralPath $defaultExe) "missing $defaultExe"
    Assert (Test-Path -LiteralPath $serviceExe) "missing $serviceExe"
    Assert (Wait-Until { (Test-Path -LiteralPath $ffmpeg) -and (Test-Path -LiteralPath $ffprobe) } 90 "ffmpeg/ffprobe") "ffmpeg/ffprobe missing after install"

    $installEnv = Join-Path $script:InstallDir ".env"
    [void](Import-KeyValueFile $installEnv $script:AllowedEnv)

    $script:KeyName = ""
    if (-not [string]::IsNullOrWhiteSpace($env:ARK_API_KEY)) {
        $script:KeyName = "ARK_API_KEY"
    } elseif (-not [string]::IsNullOrWhiteSpace($env:DOUBAO_API_KEY)) {
        $script:KeyName = "DOUBAO_API_KEY"
    }
    Assert ($script:KeyName -ne "") "no real Ark API key was provided (ARK_API_KEY or DOUBAO_API_KEY)"
    $script:ArkBase = Get-EnvOrDefault "ARK_BASE_URL" "https://ark.cn-beijing.volces.com/api/v3"
    Log "Ark credential detected via $($script:KeyName); value is not logged"

    $imageModel = Get-EnvOrDefault "SDW_GEN_IMAGE_MODEL" "doubao-seedream-5-0-pro-260628"
    $videoModel = Get-EnvOrDefault "SDW_GEN_VIDEO_MODEL" "doubao-seedance-2-0-fast-260128"
    $textModel = Get-EnvOrDefault "SDW_GEN_TEXT_MODEL" "doubao-seed-2-0-lite-260428"
    $seedEnv = Get-EnvOrDefault "SDW_GEN_SEED" ""
    if ($seedEnv) {
        $seedValue = [long]0
        if ([long]::TryParse($seedEnv, [ref]$seedValue)) { $Seed = $seedValue }
    }

    if ([string]::IsNullOrWhiteSpace($script:HomeDir)) {
        $script:HomeDir = "C:\Windows\Temp\sdw-generation-home"
    }
    Remove-Item -Recurse -Force $script:HomeDir -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Force -Path $script:HomeDir | Out-Null

    $env:SDW_HOME = $script:HomeDir
    $env:SDW_ADDR = "127.0.0.1:$Port"
    $env:SDW_DESKTOP_API = $script:Base
    $env:SDW_P2P = "0"
    $env:SDW_RELAY_ENROLL = "0"
    $env:SDW_UPDATE_URL = ""
    Remove-Item Env:SDW_DESKTOP_NO_SPAWN -ErrorAction SilentlyContinue

    $outLog = Join-Path $env:TEMP "sdw-gen-app-out.log"
    $errLog = Join-Path $env:TEMP "sdw-gen-app-err.log"
    Remove-Item -Force $outLog, $errLog -ErrorAction SilentlyContinue
    $script:App = Start-Process `
        -FilePath $defaultExe `
        -PassThru `
        -RedirectStandardOutput $outLog `
        -RedirectStandardError $errLog
    Log "started SDWorkflow.exe pid=$($script:App.Id)"

    $hwnd = [IntPtr]::Zero
    for ($i = 0; $i -lt 180; $i++) {
        Start-Sleep -Milliseconds 300
        $script:App.Refresh()
        if ($script:App.HasExited) { break }
        if ($script:App.MainWindowHandle -ne [IntPtr]::Zero -and $script:App.MainWindowTitle -eq "SDWorkflow") {
            $hwnd = $script:App.MainWindowHandle
            break
        }
    }
    Assert ($hwnd -ne [IntPtr]::Zero) "SDWorkflow window did not appear"
    $script:Hwnd = $hwnd
    [void][GenerationNative]::ShowWindow($script:Hwnd, 3)
    Start-Sleep -Milliseconds 600
    [void][GenerationNative]::SetForegroundWindow($script:Hwnd)
    Refresh-Root
    Assert ([string]$script:Root.Current.Name -eq "SDWorkflow") "UIA root window name mismatch"

    [void](Wait-Api "/api/v1/health" {
            param($d)
            return ($null -ne $d -and [string]$d.status -eq "ok")
        } $TimeoutSec "service health")
    Log "local service is healthy"

    Set-ModelRoute "text" $textModel 120
    Set-ModelRoute "image" $imageModel 300
    Set-ModelRoute "video" $videoModel 900
    Log "configured real Ark routes: text=$textModel image=$imageModel video=$videoModel"

    $script:Metrics["model_routes"] = [ordered]@{
        text  = $textModel
        image = $imageModel
        video = $videoModel
    }
    $script:Metrics["seed"] = $Seed

    $projectName = "EBK Real Generation"
    Invoke-Ui "tab-files" 10
    [void](Wait-UiId "new-project-name" 15)
    Set-UiText "new-project-name" $projectName
    Save-Screen "generation-01-files-ready.png"
    Invoke-Ui "create-project" 10
    $projects = @(Wait-Api "/api/v1/projects?limit=100" {
            param($d)
            return (@($d | Where-Object {
                        $null -ne $_ -and [string]$_.name -eq $projectName
                    }).Count -ge 1)
        } 25 "project creation")
    $project = @($projects | Where-Object { $_.name -eq $projectName }) | Select-Object -First 1
    Assert ($null -ne $project) "created project not found through API"
    $projectId = [string]$project.id
    $script:Metrics["project_id"] = $projectId
    Log "created project through Rune UI: $projectId"

    Start-Sleep -Milliseconds 500
    Invoke-Ui "project-select" 8
    [void](Wait-UiId ("project-option-" + $projectId) 8)
    Invoke-Ui ("project-option-" + $projectId) 8
    Save-Screen "generation-02-project-created.png"

    # Image generation through the Jobs desk.
    Invoke-Ui "tab-jobs" 10
    [void](Wait-UiId "job-kind-cycle" 12)
    Ensure-JobKind "image"
    Set-UiText "job-width" ([string]$ImageWidth)
    Set-UiText "job-height" ([string]$ImageHeight)
    Set-UiText "job-count" "1"
    Set-UiText "job-seed" ([string]$Seed)
    $imagePrompt = "A silver-haired courier in a dark teal raincoat stands on a wet neon rooftop at night, cinematic 35mm film, cold cyan and warm amber reflections, fine rain."
    Set-UiText "job-prompt" $imagePrompt

    Assert (Wait-Until {
            return ($null -ne (Get-UiElement "job-create" 1))
        } 8 "job form ready") "job create button not ready"
    $beforeImage = @(Get-JobIds)
    Invoke-Ui "job-create" 10
    Log "submitted image job through UI; waiting for real Ark generation"
    $imageResult = Wait-GenerationJob "image" $projectId $beforeImage $ImageTimeoutSec "generation-03-image-cost.png"
    $imageJob = $imageResult.Job
    $imageOutput = $imageJob.output
    Assert ($null -ne $imageOutput) "image job has no output"
    $imageAssetId = [string]$imageOutput.asset_id
    Assert ($imageAssetId -ne "") "image job has no asset id"

    $imageMime = [string]$imageOutput.mime
    $imageExt = "png"
    if ($imageMime -like "*jpeg*") { $imageExt = "jpg" }
    elseif ($imageMime -like "*webp*") { $imageExt = "webp" }
    $imagePath = Join-Path $script:Share ("generated-image." + $imageExt)
    $imageDownloadBytes = Download-ApiFile ("/api/v1/assets/" + $imageAssetId + "/file") $imagePath
    $imageFile = Assert-ImageFile $imagePath

    $imageExec = $imageOutput.execution
    Assert ($null -ne $imageExec) "image output has no execution metadata"
    Assert ([string]$imageExec.provider -eq "ark") "image provider mismatch"
    Assert ([string]$imageExec.model -eq $imageModel) "image model mismatch"
    Assert ([int64]$imageExec.width -eq [int64]$ImageWidth) "image width metadata mismatch"
    Assert ([int64]$imageExec.height -eq [int64]$ImageHeight) "image height metadata mismatch"
    Assert ([int64]$imageExec.seed -eq $Seed) "image seed metadata mismatch"
    Assert ([int64]$imageOutput.seed -eq $Seed) "image top-level seed mismatch"
    $imageFinalChars = [int]$imageExec.prompt.final_chars
    Assert ($imageFinalChars -gt 200) "image final prompt is not over 200 chars: $imageFinalChars"
    $imageSession = [string]$imageExec.prompt.session_id
    Assert ($imageSession -ne "") "image prompt session id is empty"
    Assert ([string]$imageExec.prompt.skill.id -eq "volcengine-seedream") "image prompt skill mismatch"
    Assert ([string]$imageExec.prompt.skill.source_kind -eq "official") "image prompt skill source kind mismatch"
    Assert ($null -ne $imageExec.prompt.refine -and [int]$imageExec.prompt.refine.rounds -ge 1) "image prompt refinement did not run"

    $imageUi = Assert-StructuredJobDetail ([string]$imageJob.id) $imageModel 10
    Save-Screen "generation-04-image-detail.png"

    $script:Metrics["image"] = [ordered]@{
        job_id            = [string]$imageJob.id
        asset_id          = $imageAssetId
        provider          = [string]$imageExec.provider
        model             = [string]$imageExec.model
        seed              = [int64]$imageExec.seed
        width             = [int]$imageExec.width
        height            = [int]$imageExec.height
        final_prompt_chars = $imageFinalChars
        skill_id          = [string]$imageExec.prompt.skill.id
        session_id        = $imageSession
        cost_approvals    = [int]$imageResult.CostApprovals
        download_bytes    = [int64]$imageDownloadBytes
        file              = $imageFile
        ui                = $imageUi
    }
    Log "image succeeded: model=$imageModel seed=$Seed chars=$imageFinalChars bytes=$imageDownloadBytes"

    # Refresh the project snapshot so the generated image is selectable as the video first frame.
    Invoke-Ui "tab-files" 10
    Start-Sleep -Milliseconds 900
    Invoke-Ui "tab-jobs" 10
    [void](Wait-UiId "job-kind-cycle" 10)
    Ensure-JobKind "video"
    Set-UiText "job-width" ([string]$VideoWidth)
    Set-UiText "job-height" ([string]$VideoHeight)
    Set-UiText "job-count" "1"
    Set-UiText "job-duration" ([string]$VideoDurationSec)
    Set-UiText "job-fps" ([string]$VideoFps)
    $videoSeed = $Seed + 1
    Set-UiText "job-seed" ([string]$videoSeed)
    Select-FirstGeneratedImage
    $videoPrompt = "The courier turns toward the skyline as neon signs shimmer in puddles, camera glides left, wind moves coat and hair, warm lights reflect through rain."
    Set-UiText "job-prompt" $videoPrompt

    $beforeVideo = @(Get-JobIds)
    Save-Screen "generation-05-video-ready.png"
    Invoke-Ui "job-create" 10
    Log "submitted video job through UI with generated image as first frame"
    $videoResult = Wait-GenerationJob "video" $projectId $beforeVideo $VideoTimeoutSec "generation-06-video-cost.png"
    $videoJob = $videoResult.Job
    $videoOutput = $videoJob.output
    Assert ($null -ne $videoOutput) "video job has no output"
    $videoAssetId = [string]$videoOutput.asset_id
    Assert ($videoAssetId -ne "") "video job has no asset id"

    $videoPath = Join-Path $script:Share "generated-video.mp4"
    $videoDownloadBytes = Download-ApiFile ("/api/v1/assets/" + $videoAssetId + "/file") $videoPath
    $videoFile = Assert-VideoFile $videoPath $ffprobe $ffmpeg

    $videoExec = $videoOutput.execution
    Assert ($null -ne $videoExec) "video output has no execution metadata"
    Assert ([string]$videoExec.provider -eq "ark") "video provider mismatch"
    Assert ([string]$videoExec.model -eq $videoModel) "video model mismatch"
    Assert ([int64]$videoExec.width -eq [int64]$VideoWidth) "video width metadata mismatch"
    Assert ([int64]$videoExec.height -eq [int64]$VideoHeight) "video height metadata mismatch"
    Assert ([int64]$videoExec.fps -eq [int64]$VideoFps) "video fps metadata mismatch"
    Assert ([double]$videoExec.duration_s -eq [double]$VideoDurationSec) "video duration metadata mismatch"
    Assert ([int64]$videoExec.seed -eq [int64]$videoSeed) "video seed metadata mismatch"
    Assert ([string]$videoExec.references.first_frame_asset_id -eq $imageAssetId) "video first frame mismatch"
    $videoFinalChars = [int]$videoExec.prompt.final_chars
    Assert ($videoFinalChars -gt 200) "video final prompt is not over 200 chars: $videoFinalChars"
    $videoSession = [string]$videoExec.prompt.session_id
    Assert ($videoSession -ne "") "video prompt session id is empty"
    Assert ($videoSession -ne $imageSession) "image and video must use separate prompt sessions"
    Assert ([string]$videoExec.prompt.skill.id -eq "volcengine-seedance") "video prompt skill mismatch"
    Assert ([string]$videoExec.prompt.skill.source_kind -eq "official") "video prompt skill source kind mismatch"
    Assert ($null -ne $videoExec.prompt.refine -and [int]$videoExec.prompt.refine.rounds -ge 1) "video prompt refinement did not run"

    $videoUi = Assert-StructuredJobDetail ([string]$videoJob.id) $videoModel 10
    Save-Screen "generation-07-video-detail.png"

    $script:Metrics["video"] = [ordered]@{
        job_id             = [string]$videoJob.id
        asset_id           = $videoAssetId
        first_frame_asset  = $imageAssetId
        provider           = [string]$videoExec.provider
        model              = [string]$videoExec.model
        seed               = [int64]$videoExec.seed
        width              = [int]$videoExec.width
        height             = [int]$videoExec.height
        fps                = [int]$videoExec.fps
        duration_s         = [double]$videoExec.duration_s
        final_prompt_chars = $videoFinalChars
        skill_id           = [string]$videoExec.prompt.skill.id
        session_id         = $videoSession
        cost_approvals     = [int]$videoResult.CostApprovals
        download_bytes     = [int64]$videoDownloadBytes
        file               = $videoFile
        ui                 = $videoUi
    }
    Log "video succeeded: model=$videoModel seed=$videoSeed chars=$videoFinalChars bytes=$videoDownloadBytes"

    Save-Screen "generation-08-complete.png"
    Copy-RunLogs
    if (-not $KeepHome -and (Test-Path -LiteralPath $script:HomeDir)) {
        # Keep the home directory until logs have been copied; cleanup is best effort.
        Remove-Item -Recurse -Force $script:HomeDir -ErrorAction SilentlyContinue
    }
    Save-Detail $true ""
    Save-Result $true ""
    Log "==== REAL GENERATION ACCEPTANCE PASS ===="
    $exitCode = 0
} catch {
    $fatalMessage = $_.Exception.Message + " (line=" + $_.InvocationInfo.ScriptLineNumber + ")"
    Log ("FATAL: " + $fatalMessage)
    try { Save-Screen "generation-fatal.png" } catch { }
    Copy-RunLogs
    Save-Detail $false $fatalMessage
    Save-Result $false $fatalMessage
    Log "==== REAL GENERATION ACCEPTANCE FAIL ===="
    $exitCode = 1
} finally {
    Stop-AppProcesses
}

exit $exitCode
