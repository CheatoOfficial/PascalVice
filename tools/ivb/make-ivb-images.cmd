@echo off
setlocal
rem Translates the game's own program files for a CPU without AVX2 (Intel before Haswell).
rem PascalVice.exe does this by itself; this is the way by hand. Once per game build. Reads your game folder, writes victory-ivb-*.dll into cache\images.
chcp 65001 >nul
set "ROOT=%~dp0..\.."
set "GAME=%~1"
set "OUT=%~2"
set "TARGET=%~3"
if "%TARGET%"=="" set "TARGET=ivb"
if /i not "%TARGET%"=="ivb" if /i not "%TARGET%"=="core2" (
  echo Unknown target "%TARGET%": use ivb (AVX1, 2011+ CPUs) or core2 (SSE4.1, Penryn 2008+).
  goto :failed
)
if "%OUT%"=="" set "OUT=%ROOT%\cache\images"
set "CONFIG=%ROOT%\PascalVice.ini"
if not exist "%CONFIG%" set "CONFIG=%ROOT%\PascalVODKA.ini"
if not exist "%CONFIG%" set "CONFIG=%ROOT%\vice.ini"
if "%GAME%"=="" if exist "%CONFIG%" for /f "usebackq tokens=1* delims==" %%a in (`findstr /b /c:"game = " "%CONFIG%"`) do for /f "tokens=* delims= " %%g in ("%%b") do set "GAME=%%g"
if "%GAME%"=="" set /p "GAME=Game folder (the one with game_scarlett_master.exe): "
if not exist "%GAME%\game_scarlett_master.exe" (
  echo There is no game_scarlett_master.exe in "%GAME%".
  goto :failed
)
if exist "%~dp0python\python.exe" (
  "%~dp0python\python.exe" -B "%~dp0aot_patch_pe.py" --target %TARGET% --game-dir "%GAME%" --out-dir "%OUT%" || goto :failed
  goto :done
)
py -3.12 -c "import sys" 2>nul
if errorlevel 1 (
  echo Python 3.12 is missing. Install the 64-bit version from python.org, then run this again.
  goto :failed
)
py -3.12 -c "import iced_x86, blake3" 2>nul
if errorlevel 1 (
  echo Installing the two Python packages the translator needs...
  py -3.12 -m pip install --user -r "%~dp0requirements.txt" || goto :failed
)
if not exist "%OUT%" mkdir "%OUT%"
echo Translating the files in "%GAME%". This can take several minutes...
py -3.12 "%~dp0aot_patch_pe.py" --target %TARGET% --game-dir "%GAME%" --out-dir "%OUT%" || goto :failed
:done
echo.
echo Done. Start the PascalVice launcher and press Play.
pause
exit /b 0
:failed
echo.
echo Nothing was finished. The game will not start on a CPU without AVX2 until this works.
pause
exit /b 1
