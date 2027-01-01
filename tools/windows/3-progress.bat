@echo off
chcp 65001 >nul
cd /d "%~dp0"
if not exist bot.pzh.log.tsv (
  echo Данных пока нет, подождите пару минут.
  pause
  exit /b
)
set T=0
set V=0
for /f "usebackq skip=1 tokens=1,3" %%a in ("bot.pzh.log.tsv") do (
  set T=%%a
  set V=%%b
)
if "%V%"=="0" (
  echo Данных пока нет, подождите пару минут.
  pause
  exit /b
)
set /a P=T/15000000
set /a H=(1500000000-T)/V/3600
echo Готово: %P%%%  (раздач: %T% из 1500000000)
echo Скорость: %V% раздач в секунду
echo Осталось примерно часов: %H%
pause
