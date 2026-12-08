@echo off
REM Builds the elf cloth as a C library (static elf_cloth.lib + elf_cloth.dll) into dist\.
REM   build_libs.bat                         -> dist\host\
REM   build_libs.bat x86_64-pc-windows-gnu   -> dist\x86_64-pc-windows-gnu\
REM   set PROFILE=release ^& build_libs.bat  -> faster build, bigger library (default: dist = LTO)
setlocal EnableExtensions
cd /d "%~dp0"
set "ROOT=%~dp0"
set "TARGET=%~1"
if "%PROFILE%"=="" set "PROFILE=dist"
if exist "%USERPROFILE%\.cargo\bin\cargo.exe" set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
where cargo >nul 2>nul || (echo Rust no esta instalado: ejecuta start.bat una vez & exit /b 1)

pushd backend
set "NAME=host"
set "TARGET_ARGS="
set "OUTDIR=target\%PROFILE%"
if not "%TARGET%"=="" (
  rustup target add %TARGET%
  set "TARGET_ARGS=--target %TARGET%"
  set "NAME=%TARGET%"
  set "OUTDIR=target\%TARGET%\%PROFILE%"
)

echo ==^> Compilando cloth_ffi (%PROFILE%) ...
cargo build -p cloth_ffi --profile %PROFILE% %TARGET_ARGS% || goto :fail

echo ==^> Consultando las bibliotecas del sistema que necesita la version estatica ...
set "NATIVE="
for /f "tokens=1,* delims=:" %%a in ('cargo rustc -p cloth_ffi --profile %PROFILE% %TARGET_ARGS% --crate-type staticlib -- --print native-static-libs 2^>^&1 ^| findstr /c:"native-static-libs:"') do set "NATIVE=%%b"
if defined NATIVE set "NATIVE=%NATIVE:~1%"

set "DEST=%ROOT%dist\%NAME%"
if exist "%DEST%" rmdir /s /q "%DEST%"
mkdir "%DEST%\include" "%DEST%\lib" "%DEST%\examples\c"
copy /y ffi\include\elf_cloth.h "%DEST%\include\" >nul
for %%f in (elf_cloth.lib elf_cloth.dll elf_cloth.dll.lib libelf_cloth.a) do if exist "%OUTDIR%\%%f" copy /y "%OUTDIR%\%%f" "%DEST%\lib\" >nul
> "%DEST%\native-static-libs.txt" echo %NATIVE%
copy /y "%ROOT%frontend\assets\skirt_rig.json" "%DEST%\" >nul
copy /y ffi\examples\c\main.c "%DEST%\examples\c\" >nul
copy /y ffi\examples\c\Makefile "%DEST%\examples\c\" >nul
powershell -NoProfile -Command "(Get-Content ffi\examples\c\CMakeLists.txt) -replace '\$\{CMAKE_CURRENT_LIST_DIR\}/../../../../dist/host', '${CMAKE_CURRENT_LIST_DIR}/../..' | Set-Content '%DEST%\examples\c\CMakeLists.txt'"
popd

echo ==^> Listo: dist\%NAME%
dir /b "%DEST%\lib"
echo Ejemplo:  cmake -S dist\%NAME%\examples\c -B build ^&^& cmake --build build --config Release
exit /b 0

:fail
popd
echo Algo fallo. Revisa los mensajes de arriba.
exit /b 1
