@echo off
rem SDWorkflow real image/video generation OEM hook for EBK.
rem Keep this file ASCII-only: cmd.exe uses the OEM code page here.
setlocal EnableExtensions
set "SHARE=\\host.lan\Data"
if not exist "%SHARE%" set "SHARE=Z:"
if not exist "%SHARE%" set "SHARE=\\host.lan\shared"
if not exist "%SHARE%" exit /b 1

set "RUN_ID=generation"
if exist "C:\OEM\run-id.txt" set /p RUN_ID=<"C:\OEM\run-id.txt"
if not defined RUN_ID set "RUN_ID=generation"
set "RESULT=%SHARE%\RESULT_%RUN_ID%.json"
set "LOG=%SHARE%\generation-oem.log"
echo === SDWorkflow generation OEM %DATE% %TIME% === > "%LOG%"

if not exist "C:\OEM\sdw-generation.ps1" (
  echo missing C:\OEM\sdw-generation.ps1 >> "%LOG%"
  echo {"status":"fail","error":"missing generation script"} > "%RESULT%"
  exit /b 1
)
if not exist "C:\OEM\SDWorkflow-setup.exe" (
  echo missing C:\OEM\SDWorkflow-setup.exe >> "%LOG%"
  echo {"status":"fail","error":"missing setup package"} > "%RESULT%"
  exit /b 1
)

rem Let the noVNC capture connect before the UI run starts.
timeout /t 30 /nobreak >nul

powershell.exe -NoProfile -ExecutionPolicy Bypass -File "C:\OEM\sdw-generation.ps1" ^
  -Setup "C:\OEM\SDWorkflow-setup.exe" ^
  -Artifacts "%SHARE%" ^
  -ResultPath "%RESULT%" ^
  -EnvFile "C:\OEM\generation.env" ^
  -TimeoutSec 90 > "%TEMP%\sdw-generation-ps.log" 2>&1
copy /Y "%TEMP%\sdw-generation-ps.log" "%SHARE%\generation-ps.log" >nul 2>&1
set "CODE=%ERRORLEVEL%"
if not exist "%RESULT%" echo {"status":"fail","error":"generation produced no result"} > "%RESULT%"
echo generation-exit=%CODE% >> "%LOG%"
exit /b %CODE%
