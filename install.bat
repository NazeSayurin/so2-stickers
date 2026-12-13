@echo off
cd /d "%~dp0"
if not exist .venv\Scripts\python.exe (
  py -3.13 -m venv .venv || py -3.12 -m venv .venv || py -3.11 -m venv .venv || goto err
)
.venv\Scripts\python.exe -m pip install --upgrade pip || goto err
.venv\Scripts\python.exe -m pip install -r requirements.txt || goto err
.venv\Scripts\python.exe -c "from windows_capture import WindowsCapture; import inspect; assert 'window_hwnd' in inspect.signature(WindowsCapture).parameters; import cv2, win32gui, psutil, tkinter" || goto err
echo Installation complete. Start launch.bat.
pause
exit /b 0
:err
echo Installation failed. Check error above. Use 64-bit Python 3.13 or 3.12.
pause
exit /b 1
