@echo off
chcp 65001 >nul
cd /d "%~dp0"
tasklist 2>nul | find /i "pz-train.exe" >nul
if not errorlevel 1 (
  echo Обучение уже идёт. Второй раз запускать нельзя.
  pause
  exit /b
)
if exist bot.pzh.stop del bot.pzh.stop
set R=
if exist bot.pzh set R=--resume true
echo Обучение Poker Zero идёт. Это окно не закрывайте.
echo Сколько готово: 3-progress.bat
echo Остановить с сохранением: 2-stop.bat
echo.
pz-train.exe --tables tables --out bot.pzh %R% --threads 6 --iters 1500000000 --save-every 600 >> train.txt 2>&1
if errorlevel 1 (echo Программа остановилась с ошибкой. Пришлите файл train.txt.) else (echo Готово: работа сохранена в bot.pzh.)
pause
