Unicode true

; SDWorkflow 安装程序 —— Windows 11 风格（浅色、圆角按钮、单页向导）
;
; 默认入口 SDWorkflow.exe = Rune 原生桌面端；sdwd.exe = 后台服务 / CLI / WebView2 回退。
; 同时安装 UI（Web 回退与服务端 /ui/）+ 配置；运行内核由用户在界面里按需下载。
; 静默安装：setup.exe /S
; 自动更新静默安装：setup.exe /S /SDWAUTOSTART（装完自动拉起新版本）

!include "MUI2.nsh"
!include "nsDialogs.nsh"
!include "LogicLib.nsh"
!include "FileFunc.nsh"

!ifndef APP_VERSION
  !define APP_VERSION "2.0.0-alpha.1"
!endif
; 文件属性里的版本号必须是四段纯数字；预发布后缀放在 ProductVersion 文本里。
!ifndef APP_VERSION_QUAD
  !define APP_VERSION_QUAD "2.0.0.0"
!endif
!ifndef SRCDIR
  !define SRCDIR "."
!endif
!ifndef OUTDIR
  !define OUTDIR "."
!endif

!define APP_NAME "SDWorkflow"
!define APP_EXE "SDWorkflow.exe"
!define SERVICE_EXE "sdwd.exe"
!define APP_ID "SDWorkflow"
!define UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP_ID}"
!define WEBVIEW2_KEY "SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"

Name "${APP_NAME}"
Caption "SDWorkflow 安装程序"
OutFile "${OUTDIR}\SDWorkflow-${APP_VERSION}-setup.exe"
InstallDir "$LOCALAPPDATA\Programs\${APP_NAME}"
InstallDirRegKey HKCU "Software\${APP_ID}" "InstallDir"
RequestExecutionLevel user
SetCompressor /SOLID lzma
SetCompressorDictSize 32
XPStyle on
ShowInstDetails nevershow
ShowUninstDetails nevershow
BrandingText " "
; setup.exe 的“属性 → 详细信息”里显示版本与产品名（支持与报毒排查都要看这些）。
VIProductVersion "${APP_VERSION_QUAD}"
VIAddVersionKey /LANG=2052 "ProductName" "SDWorkflow"
VIAddVersionKey /LANG=2052 "FileDescription" "SDWorkflow 安装程序"
VIAddVersionKey /LANG=2052 "FileVersion" "${APP_VERSION}"
VIAddVersionKey /LANG=2052 "ProductVersion" "${APP_VERSION}"
VIAddVersionKey /LANG=2052 "CompanyName" "SDWorkflow"
VIAddVersionKey /LANG=2052 "LegalCopyright" "SDWorkflow"

Icon "${SRCDIR}\app.ico"
UninstallIcon "${SRCDIR}\app.ico"
; MUI2 默认用 modern-install.ico 覆盖上面的 Icon；显式指定后安装包/欢迎页/完成页
; 和卸载程序都显示原来的 SDWorkflow 图标。
!define MUI_ICON "${SRCDIR}\app.ico"
!define MUI_UNICON "${SRCDIR}\app.ico"

Var Dialog
Var FontTitle
Var FontHead
Var FontBody
Var FontSmall
Var ChkDesktop
Var ChkLaunch
Var DoDesktop
Var DoLaunch
Var AutoStart
Var ProgressText
; 自定义页面的动态布局基准（像素）：左右边距、内容宽度、当前 Y、100u 的宽高、底部边界
Var PgX
Var PgW
Var PgY
Var PgUX
Var PgUY
Var PgBottom
Var PgLimit

; 页面：欢迎页（选项）→ instfiles（解压，会动）→ 完成页。
Page custom WelcomeCreate WelcomeLeave
Page instfiles "" InstFilesShow
Page custom FinishCreate FinishLeave
!define MUI_ABORTWARNING
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "SimpChinese"

Function .onInit
  ; 静默安装没有欢迎/完成页，用这里的默认值：建桌面快捷方式，不自动启动。
  StrCpy $DoDesktop "1"
  StrCpy $DoLaunch "0"
  StrCpy $AutoStart "0"
  ${GetParameters} $R0
  ClearErrors
  ${GetOptions} $R0 "/SDWAUTOSTART" $R1
  ${IfNot} ${Errors}
    StrCpy $AutoStart "1"
  ${EndIf}
FunctionEnd

; 自动更新由安装器负责重启：旧 sdwd/SDWorkflow 进程会在覆盖前被关闭，
; 因此不能在旧进程里另起线程等待；静默安装成功后再由安装器拉起新版本。
Function .onInstSuccess
  ${If} $AutoStart == "1"
    ExecShell "open" '"$INSTDIR\${APP_EXE}"' "" SW_SHOWNORMAL
  ${EndIf}
FunctionEnd

; ---------- 欢迎页 ----------
; 动态文本测量：用当前字体和可用宽度实测自动换行后的像素高度，避免长路径/不同 DPI
; 下文字互相覆盖或把可选组件挤出页面。
; 输入：$R0 文本、$R1 宽度 px、$R2 字体句柄、$R3 对话框句柄；输出：$R4 高度 px。
Function MeasureTextHeight
  StrCpy $0 $R0
  StrCpy $1 $R1
  StrCpy $2 $R2
  StrCpy $3 $R3
  System::Call 'user32::GetDC(p r3) p .r4'
  ${If} $4 == 0
    StrCpy $R4 0
    Return
  ${EndIf}
  System::Call 'gdi32::SelectObject(p r4, p r2) p .r5'
  ; RECT {0, 0, width, 0}
  System::Call '*(i 0, i 0, i r1, i 0) p .r6'
  ; DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX | DT_EDITCONTROL
  System::Call 'user32::DrawTextW(p r4, w r0, i -1, p r6, i 0x2C10) i .r7'
  ; 读取 RECT：left=$8、top=$9、right=$7、bottom=$0，高度 = bottom - top。
  System::Call '*$6(i .r8, i .r9, i .r7, i .r0)'
  IntOp $R4 $0 - $9
  System::Call 'gdi32::SelectObject(p r4, p r5) p .r7'
  System::Call 'user32::ReleaseDC(p r3, p r4)'
  System::Free $6
FunctionEnd

; 初始化当前页面的像素化布局基准。
; 设置：$PgX 左右边距、$PgW 内容宽度、$PgY 当前 Y、$PgUX/$PgUY 100u 的宽高、
; $PgBottom 页面底边。
Function InitPageMetrics
  ; 对话框单位换算：MapDialogRect(100u x 100u)，失败时按 1.75px/u 兜底。
  System::Call '*(i 0, i 0, i 100, i 100) p .r0'
  System::Call 'user32::MapDialogRect(p $Dialog, p r0) i .r1'
  System::Call '*$0(i .r2, i .r3, i .r4, i .r5)'
  System::Free $0
  StrCpy $PgUX 172
  StrCpy $PgUY 175
  ${If} $4 > $2
    IntOp $PgUX $4 - $2
  ${EndIf}
  ${If} $5 > $3
    IntOp $PgUY $5 - $3
  ${EndIf}
  ; 页面客户区大小（像素）；取不到时按 Modern UI 的 300u x 140u 兜底。
  System::Call '*(i 0, i 0, i 0, i 0) p .r0'
  System::Call 'user32::GetClientRect(p $Dialog, p r0) i .r1'
  System::Call '*$0(i .r2, i .r3, i .r4, i .r5)'
  System::Free $0
  StrCpy $PgBottom $5
  ${If} $4 <= 0
    IntOp $4 $PgUX * 3
  ${EndIf}
  ${If} $PgBottom <= 0
    IntOp $PgBottom $PgUY * 140
    IntOp $PgBottom $PgBottom / 100
  ${EndIf}
  IntOp $PgX $4 * 16
  IntOp $PgX $PgX / 100
  IntOp $PgW $4 - $PgX
  IntOp $PgW $PgW - $PgX
  ; 顶部留 4u
  IntOp $PgY $PgUY * 4
  IntOp $PgY $PgY / 100
FunctionEnd

; 添加一个自动高度、自动换行的标签并推进 $PgY。
; 输入：$R0 文本、$R1 字体句柄、$R2 文本颜色；输出控件句柄 $R9。
Function PageLabel
  StrCpy $R5 $R0
  StrCpy $R6 $R1
  StrCpy $R7 $R2
  StrCpy $R1 $PgW
  StrCpy $R2 $R6
  StrCpy $R3 $Dialog
  Call MeasureTextHeight
  ; 留 2px 余量，并保证不小于 10u 行高；底部控件占用区域优先，超出时裁剪高度。
  IntOp $R4 $R4 + 2
  IntOp $R8 $PgUY / 10
  ${If} $R4 < $R8
    StrCpy $R4 $R8
  ${EndIf}
  IntOp $R8 $PgLimit - $PgY
  ${If} $R8 < $R4
    StrCpy $R4 $R8
  ${EndIf}
  ${If} $R4 < 1
    StrCpy $R4 1
  ${EndIf}
  ${NSD_CreateLabel} $PgX $PgY $PgW $R4 "$R5"
  Pop $R9
  SendMessage $R9 ${WM_SETFONT} $R6 1
  SetCtlColors $R9 $R7 0xf6f7fb
  IntOp $PgY $PgY + $R4
  ; 段后间距 3u
  IntOp $R8 $PgUY * 3
  IntOp $R8 $R8 / 100
  IntOp $PgY $PgY + $R8
FunctionEnd

; 把一组底部控件（标题 + 复选框）锚定在页面底部，保证可选项始终可见。
; 输入：$R0 区块标题、$R1 标题字体、$R2 复选框文案、$R3 复选框字体；
; 输出：$R8 复选框 HWND。
Function PageBottomOption
  StrCpy $R5 $R0
  StrCpy $R6 $R1
  StrCpy $R7 $R2
  StrCpy $R4 $R3
  ; 底部留 6u，复选框/标题各 11u，中间隔 3u。
  IntOp $R8 $PgUY * 6
  IntOp $R8 $R8 / 100
  IntOp $R9 $PgUY * 11
  IntOp $R9 $R9 / 100
  IntOp $R3 $PgBottom - $R8
  IntOp $R3 $R3 - $R9
  IntOp $R0 $PgUY * 3
  IntOp $R0 $R0 / 100
  IntOp $R2 $R3 - $R0
  IntOp $R2 $R2 - $R9
  ; 上方文本最多排到这里，保证可选项区域不被占用。
  IntOp $PgLimit $R2 - $R0
  ; 区块标题
  ${NSD_CreateLabel} $PgX $R2 $PgW $R9 "$R5"
  Pop $R8
  SendMessage $R8 ${WM_SETFONT} $R6 1
  SetCtlColors $R8 0x111319 0xf6f7fb
  ; 复选框
  ${NSD_CreateCheckbox} $PgX $R3 $PgW $R9 "$R7"
  Pop $R8
  SendMessage $R8 ${WM_SETFONT} $R4 1
FunctionEnd

Function WelcomeCreate
  nsDialogs::Create 1018
  Pop $Dialog
  ${If} $Dialog == error
    Abort
  ${EndIf}
  SetCtlColors $Dialog 0x1a1a1a 0xf6f7fb
  Call InitPageMetrics

  CreateFont $FontTitle "Segoe UI Semibold" "16" "700"
  CreateFont $FontHead "Segoe UI Semibold" "9" "600"
  CreateFont $FontBody "Segoe UI" "9" "400"
  CreateFont $FontSmall "Segoe UI" "8" "400"

  ; 可选组件先按页面底部锚定，记录可用上限；上方文字再多也不会盖住选项。
  StrCpy $R0 "可选组件"
  StrCpy $R1 $FontHead
  StrCpy $R2 "创建桌面快捷方式"
  StrCpy $R3 $FontBody
  Call PageBottomOption
  StrCpy $ChkDesktop $R8

  StrCpy $R0 "SDWorkflow · 视频工作流"
  StrCpy $R1 $FontSmall
  StrCpy $R2 0x6b7280
  Call PageLabel

  StrCpy $R0 "安装 SDWorkflow"
  StrCpy $R1 $FontTitle
  StrCpy $R2 0x111319
  Call PageLabel

  StrCpy $R0 "Rune 原生桌面界面：素材、审阅、时间轴、3D 白模与多平台发布。安装到当前用户，不需要管理员权限。"
  StrCpy $R1 $FontBody
  StrCpy $R2 0x4b5563
  Call PageLabel

  StrCpy $R0 "版本 ${APP_VERSION}$\r$\n安装到 $INSTDIR$\r$\n首次安装会补装 ffmpeg/ffprobe 与 WebView2 运行时"
  StrCpy $R1 $FontSmall
  StrCpy $R2 0x6b7280
  Call PageLabel

  ${If} $DoDesktop == "1"
    ${NSD_Check} $ChkDesktop
  ${EndIf}

  ; 主按钮改成「安装」；上一页用不到
  GetDlgItem $0 $HWNDPARENT 1
  SendMessage $0 ${WM_SETTEXT} 0 "STR:安装"
  GetDlgItem $0 $HWNDPARENT 2
  SendMessage $0 ${WM_SETTEXT} 0 "STR:取消"
  GetDlgItem $0 $HWNDPARENT 3
  ShowWindow $0 ${SW_HIDE}

  nsDialogs::Show
FunctionEnd

Function WelcomeLeave
  ${NSD_GetState} $ChkDesktop $0
  ${If} $0 == ${BST_CHECKED}
    StrCpy $DoDesktop "1"
  ${Else}
    StrCpy $DoDesktop "0"
  ${EndIf}
FunctionEnd

; ---------- 安装进度页 ----------
; NSIS 内置 instfiles 页默认是英文（Installing / Show details）。这里只改文案和按钮，
; 进度条还是 NSIS 自己按 File 的字节数推进，解压 50MB 时用户能看出在干活。
Function InstFilesShow
  FindWindow $0 "#32770" "" $HWNDPARENT
  ${If} $0 != 0
    GetDlgItem $1 $0 1006
    ${If} $1 != 0
      SendMessage $1 ${WM_SETTEXT} 0 "STR:正在准备安装文件，请稍候…"
    ${EndIf}
    GetDlgItem $1 $0 1027
    ${If} $1 != 0
      ShowWindow $1 ${SW_HIDE}
    ${EndIf}
  ${EndIf}
FunctionEnd

; ---------- 完成页 ----------
Function FinishCreate
  nsDialogs::Create 1018
  Pop $Dialog
  ${If} $Dialog == error
    Abort
  ${EndIf}
  SetCtlColors $Dialog 0x1a1a1a 0xf6f7fb
  Call InitPageMetrics

  CreateFont $FontTitle "Segoe UI Semibold" "16" "700"
  CreateFont $FontBody "Segoe UI" "9" "400"
  CreateFont $FontSmall "Segoe UI" "8" "400"

  StrCpy $R0 "下一步"
  StrCpy $R1 $FontBody
  StrCpy $R2 "立即启动 SDWorkflow"
  StrCpy $R3 $FontBody
  Call PageBottomOption
  StrCpy $ChkLaunch $R8
  ${NSD_Check} $ChkLaunch

  StrCpy $R0 "SDWorkflow"
  StrCpy $R1 $FontSmall
  StrCpy $R2 0x6b7280
  Call PageLabel

  StrCpy $R0 "安装完成"
  StrCpy $R1 $FontTitle
  StrCpy $R2 0x111319
  Call PageLabel

  StrCpy $R0 "已经装到：$INSTDIR"
  StrCpy $R1 $FontBody
  StrCpy $R2 0x4b5563
  Call PageLabel

  StrCpy $R0 "工程、素材、日志都在 $LOCALAPPDATA\SDWorkflow。默认使用 Rune 原生桌面界面；WebView2 回退壳仍保留在同目录的 sdwd.exe --desktop。"
  StrCpy $R1 $FontSmall
  StrCpy $R2 0x8b93a1
  Call PageLabel

  GetDlgItem $0 $HWNDPARENT 1
  SendMessage $0 ${WM_SETTEXT} 0 "STR:完成"
  GetDlgItem $0 $HWNDPARENT 2
  ShowWindow $0 ${SW_HIDE}
  GetDlgItem $0 $HWNDPARENT 3
  ShowWindow $0 ${SW_HIDE}

  nsDialogs::Show
FunctionEnd

Function FinishLeave
  ${NSD_GetState} $ChkLaunch $0
  ${If} $0 == ${BST_CHECKED}
    StrCpy $DoLaunch "1"
  ${Else}
    StrCpy $DoLaunch "0"
  ${EndIf}
  ; 点「完成」时才启动，避免安装程序还没退出就先弹窗口。
  ; 默认入口是 Rune 原生桌面端 SDWorkflow.exe（GUI 子系统），不需要 --desktop。
  ${If} $DoLaunch == "1"
    ExecShell "open" '"$INSTDIR\${APP_EXE}"' "" SW_SHOWNORMAL
  ${EndIf}
FunctionEnd

Section "Install"
  ; 升级时旧版本可能还在运行：NSIS 在静默模式下会跳过被占用的 exe，
  ; 退出码仍是 0，结果“装完还是旧版本”。先让旧进程退出再覆盖。
  Call CloseRunningApp
  ; 进程杀不掉（跨会话/权限）时不能静默装个旧版本：确认 exe 可写，否则直接失败。
  ; taskkill 返回后 Windows 可能还短暂持有镜像，所以重试几秒再判定，避免误报。
  Call EnsureExeWritable
  SetOverwrite on

  SetOutPath "$INSTDIR"
  File "${SRCDIR}\SDWorkflow.exe"
  File "${SRCDIR}\sdwd.exe"
  File "${SRCDIR}\WebView2Loader.dll"
  ; 公网中转客户端；没有它只是中转不可用，P2P/局域网不受影响。
  File /nonfatal "${SRCDIR}\frpc.exe"
  File "${SRCDIR}\app.ico"
  File /nonfatal "${SRCDIR}\.env"
  ; 先清掉旧版前端资源：带 hash 的 js/css 文件名会变，直接覆盖会越装越大。
  RMDir /r "$INSTDIR\ui"
  File /r "${SRCDIR}\ui"
  File /r "${SRCDIR}\config"
  File "${SRCDIR}\install-deps.ps1"

  ; 环境依赖：WebView2（缺就联网补）+ ffmpeg/ffprobe（导出和视频体检要用）。
  ; 静默安装同样执行；失败不阻塞安装，应用仍可启动。
  ; nsExec 的超时是兜底：网络卡死时不能让安装程序永远停在进度页。
  StrCpy $ProgressText "正在检查 WebView2 运行时（已安装会跳过）…"
  Call SetProgressText
  Call EnsureWebView2
  StrCpy $ProgressText "正在下载运行依赖 ffmpeg/ffprobe（首次约 58MB，请稍候）…"
  Call SetProgressText
  Call EnsureFfmpeg

  WriteUninstaller "$INSTDIR\Uninstall.exe"

  CreateDirectory "$SMPROGRAMS\${APP_NAME}"
  CreateShortcut "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\app.ico" 0
  ${If} $DoDesktop == "1"
    CreateShortcut "$DESKTOP\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\app.ico" 0
  ${EndIf}

  WriteRegStr HKCU "Software\${APP_ID}" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayName" "${APP_NAME}"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayVersion" "${APP_VERSION}"
  WriteRegStr HKCU "${UNINST_KEY}" "Publisher" "SDWorkflow"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayIcon" "$INSTDIR\app.ico"
  WriteRegStr HKCU "${UNINST_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINST_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoRepair" 1
  ; 约 22MB sdwd + 48MB 原生入口 + 17MB frpc + 150MB ffmpeg/ffprobe（仅影响“应用和功能”里的显示）
  WriteRegDWORD HKCU "${UNINST_KEY}" "EstimatedSize" 240000

  ReadRegStr $0 HKLM "${WEBVIEW2_KEY}" "pv"
  ReadRegStr $1 HKCU "Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
  ${If} $0 == ""
  ${AndIf} $1 == ""
    MessageBox MB_ICONEXCLAMATION|MB_OK "没有检测到 Microsoft Edge WebView2 Runtime。Windows 11 一般自带；如果应用打不开，请到微软官网安装 WebView2 Runtime。"
  ${EndIf}
SectionEnd

; 关掉正在运行的 SDWorkflow，避免升级覆盖 exe 时被静默跳过。
!macro CloseRunningAppBody
  System::Call 'user32::FindWindowW(w "SDWorkflowTray", w "SDWorkflowTray") i .r1'
  ${If} $1 == 0
    System::Call 'user32::FindWindowW(p 0, w "SDWorkflow") i .r1'
  ${EndIf}
  ${If} $1 != 0
    ${IfNot} ${Silent}
      MessageBox MB_OKCANCEL|MB_ICONINFORMATION "SDWorkflow 正在运行，继续安装会先关闭它。" IDOK +2
      Abort
    ${EndIf}
    ; 托盘“退出”命令（ID 1002）走正常关闭流程。
    System::Call 'user32::PostMessageW(i r1, i 0x0111, i 1002, i 0) i .r2'
    Sleep 1200
  ${EndIf}
  ; 原生窗口按配置的关闭行为处理（默认收进托盘）：再发 WM_CLOSE，随后对两个进程名兜底强杀。
  System::Call 'user32::FindWindowW(p 0, w "SDWorkflow") i .r2'
  ${If} $2 != 0
    System::Call 'user32::PostMessageW(i r2, i 0x0010, i 0, i 0) i .r2'
    Sleep 800
  ${EndIf}
  nsExec::Exec 'taskkill /IM SDWorkflow.exe /F'
  Pop $0
  nsExec::Exec 'taskkill /IM sdwd.exe /F'
  Pop $0
  Sleep 800
!macroend

; 安装进度页的说明文字（静默安装没有窗口，直接跳过）。
Function SetProgressText
  ${If} $HWNDPARENT != 0
    FindWindow $0 "#32770" "" $HWNDPARENT
    ${If} $0 != 0
      GetDlgItem $1 $0 1006
      ${If} $1 != 0
        SendMessage $1 ${WM_SETTEXT} 0 "STR:$ProgressText"
      ${EndIf}
    ${EndIf}
  ${EndIf}
FunctionEnd

; ---------- WebView2 运行时 ----------
; Windows 11 自带；Win10 精简版 / 没装过 Edge 的机器可能没有。
; 缺的时候用微软官方 Evergreen 引导器补装（约 2MB，运行时本体由它下载）。
; 非管理员运行时默认装到当前用户，不需要提权；装不上不阻塞安装。
Function HasWebView2
  StrCpy $0 ""
  ReadRegStr $0 HKLM "SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
  ${If} $0 == ""
    ReadRegStr $0 HKCU "Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
  ${EndIf}
  ${If} $0 == "0.0.0.0"
    StrCpy $0 ""
  ${EndIf}
  ${If} $0 == ""
    IfFileExists "$LOCALAPPDATA\Microsoft\EdgeWebView\Application\*\msedgewebview2.exe" 0 no_wv2_file
    StrCpy $0 "per-user"
    no_wv2_file:
  ${EndIf}
FunctionEnd

Function EnsureWebView2
  Call HasWebView2
  ${If} $0 != ""
    DetailPrint "WebView2 运行时：已安装（$0）"
    Return
  ${EndIf}

  DetailPrint "WebView2 运行时：未安装，正在下载微软官方引导器（约 2MB）…"
  ; $$ 是 NSIS 的转义：交给 PowerShell 的是 $ErrorActionPreference / $dst 这些变量。
  nsExec::ExecToLog /TIMEOUT=480000 `powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "$$ErrorActionPreference='Stop'; $$ProgressPreference='SilentlyContinue'; $$log=Join-Path $$env:TEMP 'sdw-webview2.log'; function Note($$m){ $$m | Tee-Object -FilePath $$log -Append }; $$dst=Join-Path $$env:TEMP 'MicrosoftEdgeWebview2Setup.exe'; try { Invoke-WebRequest -UseBasicParsing -TimeoutSec 60 -Uri 'https://go.microsoft.com/fwlink/p/?LinkId=2124703' -OutFile $$dst } catch { Note ('download_failed: ' + $$_.Exception.Message); exit 2 }; try { $$p=Start-Process -FilePath $$dst -ArgumentList '/silent','/install' -PassThru -ErrorAction Stop; if (-not $$p.WaitForExit(360000)) { $$p.Kill(); Note 'setup_timeout' } else { Note ('setup_exit=' + $$p.ExitCode) } } catch { Note ('setup_failed: ' + $$_.Exception.Message); exit 3 }"`
  Pop $0
  Call HasWebView2
  ${If} $0 != ""
    DetailPrint "WebView2 运行时：安装完成（$0）"
  ${Else}
    DetailPrint "WebView2 运行时：没有装上（$TEMP\sdw-webview2.log）；应用会先回退到浏览器"
  ${EndIf}
FunctionEnd

; ---------- 运行依赖（ffmpeg / ffprobe） ----------
Function EnsureFfmpeg
  ${IfNot} ${FileExists} "$INSTDIR\install-deps.ps1"
    Return
  ${EndIf}
  DetailPrint "正在检查运行依赖（ffmpeg/ffprobe）…"
  ; 15 分钟：npmmirror 两个文件并行最多 10 分钟，gyan.dev 兜底最多 15 分钟，
  ; 再加解压余量；超时视为失败，安装继续。
  nsExec::ExecToLog /TIMEOUT=1800000 `powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$INSTDIR\install-deps.ps1" -InstallDir "$INSTDIR"`
  Pop $0
  ${If} $0 == 0
    DetailPrint "运行依赖：ffmpeg/ffprobe 已就绪"
  ${Else}
    DetailPrint "运行依赖没有装好（退出码 $0）；应用仍可启动，导出 MP4 会提示缺少 ffmpeg"
  ${EndIf}
  Delete "$INSTDIR\install-deps.ps1"
FunctionEnd

; 覆盖安装时旧 exe 可能还在运行（Windows 允许打开运行中的 exe 做追加，
; 但 NSIS 的 File 写入会失败并静默跳过）。所以不猜“可不可写”，
; 直接把旧 exe 改名让位（运行中的镜像也能改名），再写新文件。
Function EnsureExeWritable
  StrCpy $R0 "${APP_EXE}"
  Call EnsureOneExeWritable
  StrCpy $R0 "${SERVICE_EXE}"
  Call EnsureOneExeWritable
FunctionEnd

Function EnsureOneExeWritable
  ${IfNot} ${FileExists} "$INSTDIR\$R0"
    Return
  ${EndIf}
  Delete "$INSTDIR\$R0.old"
  ClearErrors
  Rename "$INSTDIR\$R0" "$INSTDIR\$R0.old"
  ${If} ${Errors}
    ; 可能刚被 taskkill，镜像还没释放：等一会儿再试一次。
    Sleep 1500
    ClearErrors
    Delete "$INSTDIR\$R0.old"
    Rename "$INSTDIR\$R0" "$INSTDIR\$R0.old"
  ${EndIf}
  ${If} ${Errors}
    ${If} ${Silent}
      SetErrorLevel 2
      Abort
    ${Else}
      MessageBox MB_ICONSTOP|MB_OK "$R0 被占用，关闭 ${APP_NAME} 后重新运行安装程序。"
      Abort
    ${EndIf}
  ${EndIf}
FunctionEnd

Function CloseRunningApp
  !insertmacro CloseRunningAppBody
FunctionEnd

Function un.CloseRunningApp
  !insertmacro CloseRunningAppBody
FunctionEnd

Section "Uninstall"
  ; 卸载时也先关闭运行中的实例，否则 exe 被占用，RMDir /r 会留下文件。
  Call un.CloseRunningApp

  ; 升级时改名让位留下的旧 exe
  Delete "$INSTDIR\${APP_EXE}.old"
  Delete "$INSTDIR\${SERVICE_EXE}.old"

  Delete "$DESKTOP\${APP_NAME}.lnk"
  Delete "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk"
  RMDir "$SMPROGRAMS\${APP_NAME}"

  DeleteRegKey HKCU "${UNINST_KEY}"
  DeleteRegKey HKCU "Software\${APP_ID}"

  RMDir /r "$INSTDIR"
SectionEnd
