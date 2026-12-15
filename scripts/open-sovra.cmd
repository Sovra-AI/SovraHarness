@echo off
setlocal
cd /d "%~dp0.."
if /I "%~1"=="--explain" (
  echo cargo xtask setup
  echo cargo xtask dev
  exit /b 0
)
call cargo xtask setup
if errorlevel 1 exit /b 1
call cargo xtask dev
