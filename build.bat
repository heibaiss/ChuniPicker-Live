@echo off
setlocal
call "%~dp0scripts\setup_env.bat"
if errorlevel 1 exit /b 1
pushd "%~dp0"
set "RUSTFLAGS=%CPL_LINKER_FLAGS% --remap-path-prefix=%USERPROFILE%\.cargo=/cargo --remap-path-prefix=%USERPROFILE%=~ --remap-path-prefix=%CD%=."
cargo build --release
if errorlevel 1 (
    popd
    exit /b 1
)
if not exist "dist" mkdir "dist"
copy /y "%CARGO_TARGET_DIR%\release\chuni-picker-live.exe" "dist\chuni-picker-live.exe" >nul
if errorlevel 1 (
    echo [ERROR] Failed to copy dist\chuni-picker-live.exe - please close any running instance and retry.
    popd
    exit /b 1
)
echo Built dist\chuni-picker-live.exe
popd
