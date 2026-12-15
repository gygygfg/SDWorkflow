@echo off
rem SDWorkflow Windows acceptance OEM hook.
rem dockur/windows runs C:\OEM\install.bat at first logon (UAC disabled in the image).
rem Keep this file ASCII-only: cmd.exe uses the OEM code page here.
setlocal EnableExtensions
set "SHARE=\\host.lan\Data"
if not exist "%SHARE%" set "SHARE=Z:"
if not exist "%SHARE%" set "SHARE=\\host.lan\shared"
if not exist "%SHARE%" exit /b 1

set "RESULT=%SHARE%\RESULT_winaccept.json"
set "LOG=%SHARE%\windows-oem.log"
echo === SDWorkflow acceptance OEM %DATE% %TIME% === > "%LOG%"

if not exist "C:\OEM\sdw-acceptance.ps1" (
  echo missing C:\OEM\sdw-acceptance.ps1 >> "%LOG%"
  echo {"status":"fail","error":"missing acceptance.ps1"} > "%RESULT%"
  exit /b 1
)
if not exist "C:\OEM\SDWorkflow-setup.exe" (
  echo missing C:\OEM\SDWorkflow-setup.exe >> "%LOG%"
  echo {"status":"fail","error":"missing setup.exe"} > "%RESULT%"
  exit /b 1
)

rem WebView2 Runtime: Windows 11 ships it; some Windows 10 images only have Edge.
set "WV2=0"
reg query "HKLM\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" /v pv >nul 2>&1 && set "WV2=1"
if "%WV2%"=="0" reg query "HKCU\Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" /v pv >nul 2>&1 && set "WV2=1"
if "%WV2%"=="0" (
  if exist "C:\OEM\MicrosoftEdgeWebview2Setup.exe" (
    echo installing WebView2 runtime... >> "%LOG%"
    "C:\OEM\MicrosoftEdgeWebview2Setup.exe" /silent /install >> "%LOG%" 2>&1
  ) else (
    echo WARNING: WebView2 runtime not found and no installer bundled >> "%LOG%"
  )
) else (
  echo WebView2 runtime already present >> "%LOG%"
)

rem Give the VNC capture a head start so it is connected before the UI test ends.
timeout /t 45 /nobreak >nul

powershell.exe -NoProfile -ExecutionPolicy Bypass -File "C:\OEM\sdw-acceptance.ps1" -Setup "C:\OEM\SDWorkflow-setup.exe" -Artifacts "%SHARE%" -ResultPath "%RESULT%" -TimeoutSec 240 > "%TEMP%\sdw-acceptance-ps.log" 2>&1
copy /Y "%TEMP%\sdw-acceptance-ps.log" "%SHARE%\windows-ps.log" >nul 2>&1
set "CODE=%ERRORLEVEL%"
if not exist "%RESULT%" echo {"status":"fail","error":"acceptance produced no result"} > "%RESULT%"
echo acceptance-exit=%CODE% >> "%LOG%"
exit /b %CODE%
