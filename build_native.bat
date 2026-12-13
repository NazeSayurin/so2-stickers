@echo off
cd /d "%~dp0native"
set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
where cargo >nul 2>&1 || goto missing
cargo build --release || goto fail
echo Native capture built successfully.
pause
exit /b 0
:missing
echo Rust is missing. Install stable Rust MSVC x64 from https://rustup.rs/
echo Also install Visual Studio Build Tools with Desktop development with C++ and Windows SDK.
pause
exit /b 1
:fail
echo Build failed. Check the output above. Update rustup and verify MSVC and Windows SDK.
pause
exit /b 1
