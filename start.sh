#!/usr/bin/env bash
# Elf Cloth: compila el servidor Rust (Bevy + Rapier) y abre el frontend web.
# Uso:  ./start.sh            (puerto 8080)
#       PORT=9000 ./start.sh
#       SKIP_WASM=1 ./start.sh  (no compilar la versión WebAssembly)
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PORT="${PORT:-8080}"
MIN_RUST="1.97.1"   # bevy 0.20.1

say() { printf '\033[1;32m==>\033[0m %s\n' "$*"; }
die() { printf '\033[1;31mError:\033[0m %s\n' "$*" >&2; exit 1; }

# --- Rust -----------------------------------------------------------------------------
if ! command -v cargo >/dev/null 2>&1; then
  [ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
fi
if ! command -v cargo >/dev/null 2>&1; then
  say "Rust no está instalado. Instalando rustup (https://rustup.rs)…"
  command -v curl >/dev/null 2>&1 || die "se necesita curl para instalar Rust"
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
  . "$HOME/.cargo/env"
fi

RUST_VER="$(rustc --version | awk '{print $2}')"
if [ "$(printf '%s\n%s\n' "$MIN_RUST" "$RUST_VER" | sort -V | head -n1)" != "$MIN_RUST" ]; then
  if command -v rustup >/dev/null 2>&1; then
    say "Rust $RUST_VER es antiguo (Bevy 0.20 pide >= $MIN_RUST). Actualizando…"
    rustup update stable
  else
    die "Rust $RUST_VER es antiguo; Bevy 0.20 necesita >= $MIN_RUST"
  fi
fi

# --- build ----------------------------------------------------------------------------
say "Compilando el servidor (la primera vez tarda unos minutos)…"
cd "$ROOT/backend"
cargo build --release

# --- WebAssembly: the same Bevy + Rapier cloth, running inside the browser ---------------
build_wasm() {
  command -v rustup >/dev/null 2>&1 && rustup target add wasm32-unknown-unknown >/dev/null
  # the CLI must match the wasm-bindgen crate version in Cargo.lock
  local want have
  want="$(awk '/^name = "wasm-bindgen"$/{getline; gsub(/version = |"/,""); print; exit}' Cargo.lock)"
  have="$(wasm-bindgen --version 2>/dev/null | awk '{print $2}')"
  if [ "$have" != "$want" ]; then
    say "Instalando wasm-bindgen-cli $want…"
    cargo install wasm-bindgen-cli --version "$want" --locked
  fi
  cargo build -p elf_cloth_wasm --release --target wasm32-unknown-unknown
  wasm-bindgen --target web --no-typescript --out-dir "$ROOT/frontend/wasm" \
    target/wasm32-unknown-unknown/release/elf_cloth_wasm.wasm
}
if [ "${SKIP_WASM:-0}" != "1" ]; then
  say "Compilando la versión WebAssembly…"
  if build_wasm; then
    say "WASM listo en frontend/wasm/"
  else
    printf '\033[1;33mAviso:\033[0m no se pudo compilar el WASM; la página usará el servidor nativo.\n'
  fi
fi

BIN="$ROOT/backend/target/release/elf_cloth_server"
URL="http://127.0.0.1:$PORT"

# --- open the browser once the server answers -----------------------------------------
(
  for _ in $(seq 1 60); do
    if (exec 3<>"/dev/tcp/127.0.0.1/$PORT") 2>/dev/null; then break; fi
    sleep 0.5
  done
  if command -v xdg-open >/dev/null 2>&1; then xdg-open "$URL" >/dev/null 2>&1 || true
  elif command -v open >/dev/null 2>&1; then open "$URL" || true
  else echo "Abre $URL en tu navegador"; fi
) &

say "Servidor en $URL  (Ctrl+C para salir)"
ELF_ROOT="$ROOT" PORT="$PORT" exec "$BIN"
