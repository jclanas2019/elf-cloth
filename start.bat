@echo off
REM Elf Cloth: compila el servidor Rust (Bevy + Rapier) y abre el frontend web.
REM Uso:  start.bat            (puerto 8080)
REM       set PORT=9000 ^& start.bat
REM       set SKIP_WASM=1 ^& start.bat   (no compilar la version WebAssembly)
setlocal EnableExtensions
cd /d "%~dp0"
set "ROOT=%~dp0"
if "%PORT%"=="" set "PORT=8080"

REM --- Rust ------------------------------------------------------------------------------
where cargo >nul 2>nul
if errorlevel 1 (
  if exist "%USERPROFILE%\.cargo\bin\cargo.exe" set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
)
where cargo >nul 2>nul
if errorlevel 1 (
  echo ==^> Rust no esta instalado. Descargando rustup-init.exe ...
  powershell -NoProfile -ExecutionPolicy Bypass -Command "Invoke-WebRequest https://win.rustup.rs/x86_64 -OutFile $env:TEMP\rustup-init.exe" || goto :fail
  "%TEMP%\rustup-init.exe" -y --profile minimal || goto :fail
  set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
)

REM Bevy 0.20 necesita rustc >= 1.97.1
powershell -NoProfile -Command "$v=(rustc --version).Split(' ')[1]; if ([version]$v -lt [version]'1.97.1') { exit 1 } else { exit 0 }"
if errorlevel 1 (
  echo ==^> Actualizando Rust ...
  rustup update stable || goto :fail
)

REM --- build -----------------------------------------------------------------------------
echo ==^> Compilando el servidor (la primera vez tarda unos minutos) ...
pushd backend
cargo build --release
if errorlevel 1 (
  popd
  echo.
  echo Si el error menciona "link.exe" instala "Build Tools for Visual Studio" con la carga
  echo "Desarrollo para el escritorio con C++":  https://visualstudio.microsoft.com/visual-cpp-build-tools/
  goto :fail
)

REM --- WebAssembly: the same Bevy + Rapier cloth, running inside the browser ----------------
if "%SKIP_WASM%"=="1" goto :afterwasm
echo ==^> Compilando la version WebAssembly ...
rustup target add wasm32-unknown-unknown >nul 2>nul
set "WBG_WANT="
for /f "usebackq delims=" %%v in (`powershell -NoProfile -Command "(Select-String -Path Cargo.lock -Pattern '^name = .wasm-bindgen.$' -Context 0,1).Context.PostContext[0].Split([char]34)[1]"`) do set "WBG_WANT=%%v"
set "WBG_HAVE="
for /f "tokens=2" %%v in ('wasm-bindgen --version 2^>nul') do set "WBG_HAVE=%%v"
if not "%WBG_HAVE%"=="%WBG_WANT%" (
  echo ==^> Instalando wasm-bindgen-cli %WBG_WANT% ...
  cargo install wasm-bindgen-cli --version %WBG_WANT% --locked || goto :wasmfail
)
cargo build -p elf_cloth_wasm --release --target wasm32-unknown-unknown || goto :wasmfail
wasm-bindgen --target web --no-typescript --out-dir "%ROOT%frontend\wasm" target\wasm32-unknown-unknown\release\elf_cloth_wasm.wasm || goto :wasmfail
echo ==^> WASM listo en frontend\wasm\
goto :afterwasm
:wasmfail
echo Aviso: no se pudo compilar el WASM; la pagina usara el servidor nativo.
:afterwasm
popd

REM --- run -------------------------------------------------------------------------------
echo ==^> Servidor en http://127.0.0.1:%PORT%   (Ctrl+C para salir)
start "" powershell -NoProfile -WindowStyle Hidden -Command "for($i=0;$i -lt 60;$i++){try{(New-Object Net.Sockets.TcpClient('127.0.0.1',%PORT%)).Close();break}catch{Start-Sleep -Milliseconds 500}}; Start-Process 'http://127.0.0.1:%PORT%'"
set "ELF_ROOT=%ROOT%"
"%ROOT%backend\target\release\elf_cloth_server.exe"
goto :eof

:fail
echo.
echo Algo fallo. Revisa los mensajes de arriba.
pause
exit /b 1
