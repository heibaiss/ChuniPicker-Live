@echo off
set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
if "%CARGO_TARGET_DIR%"=="" set "CARGO_TARGET_DIR=%TEMP%\chuni-picker-live-target"
set "CPL_LINKER_FLAGS="

where as.exe >nul 2>&1
if errorlevel 1 (
    where zig.exe >nul 2>&1
    if not errorlevel 1 (
        if not exist "%TEMP%\chuni-picker-live-tools" mkdir "%TEMP%\chuni-picker-live-tools"
        if not exist "%TEMP%\chuni-picker-live-tools\dlltool.exe" (
            zig cc -O2 "%~dp0zig_dlltool_shim.c" -o "%TEMP%\chuni-picker-live-tools\dlltool.exe"
            if errorlevel 1 exit /b 1
        )
        set "PATH=%TEMP%\chuni-picker-live-tools;%PATH%"
        set "CPL_LINKER_FLAGS=-C linker=rust-lld"
    )
)
exit /b 0
