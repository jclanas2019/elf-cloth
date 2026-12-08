# Elfa Guerrera: tela con Rust + Bevy + Rapier (nativo y WASM) y visor web

La falda de la elfa es una **tela física de Rapier** simulada con Bevy. El mismo código Rust
(`backend/cloth_core`) corre de dos formas, y se cambia de una a otra desde el panel ("Motor de física"):

* **WASM:** compilado a WebAssembly, corre dentro de la página sin servidor y sin retardo de red.
  Es el modo por defecto.
* **Servidor nativo:** un servidor Rust (axum) que corre la física y habla con la página por WebSocket.

El navegador (Three.js + TailwindCSS) dibuja el personaje animado, entrega la pose en cada fotograma
y recibe las partículas de la tela, que mueven los **huesos de falda** añadidos al modelo.

```
┌──────────── navegador ─────────────┐     WebSocket /ws      ┌────────── servidor Rust ───────────┐
│ Three.js: GLB, animaciones, luces  │ ── pose (pines +   ──▶ │ Bevy 0.20 sin ventana, 60 Hz        │
│ Tailwind: panel de control         │    cápsulas piernas)   │ bevy_rapier3d 0.37:                 │
│ 84 huesos de falda ← partículas    │ ◀── partículas tela ── │   SoftBody::cloth 12×7 partículas   │
└────────────────────────────────────┘                        │   anillo superior fijado a la cadera│
                                                              │   piernas = cápsulas cinemáticas    │
                                                              │ axum: sirve frontend/ y el socket   │
                                                              └─────────────────────────────────────┘
```

## Rendimiento

Optimizaciones aplicadas. Medidas en una VM con Xeon de 2,3 GHz y 2 núcleos, en release; el benchmark
está en `backend/cloth_core/examples/bench.rs` y se ejecuta con
`cargo run -p cloth_core --release --example bench`.

| | Antes | Ahora |
|---|---|---|
| Descarga del modelo (GLB) | 36,2 MB (texturas PNG 4096²) | **2,5 MB** (WebP 2048/1024, `EXT_texture_webp`) |
| Memoria de GPU de las texturas | ~192 MiB | **~48 MiB** |
| Mensaje de pose (navegador → servidor) | ~1 044 B (84 posiciones) | **68 B** (matriz de cadera + cápsulas) |
| Física por paso (corriendo, piernas oscilando) | 1,82 ms (4 subpasos) | **1,23 ms** (2 subpasos) |
| CPU a 60 Hz por tela | 11 % de un núcleo | **7,4 %** |
| Varios visores en el servidor | compartían una sola tela | **una tela por conexión** (máx. 16) |
| Física WASM | en el hilo de render | **en un Web Worker** |

## Arrancar

| Sistema | Comando |
|---|---|
| Linux / macOS | `./start.sh` |
| Windows | doble clic en `start.bat` |

El script instala Rust si falta (rustup), lo actualiza si es anterior a 1.97.1 (lo pide Bevy 0.20),
compila el servidor y la versión WASM en modo release y abre `http://127.0.0.1:8080`. La primera compilación tarda unos minutos;
las siguientes son inmediatas. Otro puerto: `PORT=9000 ./start.sh` o `set PORT=9000` antes de `start.bat`.

En Windows hace falta el enlazador de MSVC ("Build Tools for Visual Studio", carga *Desarrollo para el
escritorio con C++*). El servidor no abre ventanas ni usa audio o GPU, así que en Linux no necesita
`libasound`, `libudev` ni Vulkan.

El frontend no depende de ningún CDN: Three.js r187 está en `frontend/vendor/` y el CSS de Tailwind 4
ya viene compilado en `frontend/css/tailwind.css`. Funciona sin internet una vez compilado el servidor.

## WebAssembly

`start.sh` / `start.bat` hacen esto (también puedes correrlo a mano desde `backend/`):

```bash
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked   # igual a la versión de Cargo.lock
cargo build -p elf_cloth_wasm --release --target wasm32-unknown-unknown
wasm-bindgen --target web --no-typescript --out-dir ../frontend/wasm \
  target/wasm32-unknown-unknown/release/elf_cloth_wasm.wasm
```

* La primera vez instala `wasm-bindgen-cli` (un par de minutos). Para saltarte este paso usa
  `SKIP_WASM=1 ./start.sh` (o `set SKIP_WASM=1` en Windows).
* Si el WASM no compila, el script avisa y sigue: la página detecta que falta y usa el servidor nativo.
* Con el WASM compilado, `frontend/` funciona en cualquier hosting estático (GitHub Pages, Netlify…),
  sin el servidor Rust. Para forzar un motor desde la URL: `?engine=server` o `?engine=wasm`.
* En WASM la página es dueña del reloj: cada fotograma llama a `pushPose`, `step(dt)` (que hace los
  pasos fijos de 60 Hz necesarios, máximo 4) y `positions()`. El chip "tela" muestra los Hz de la
  física y los milisegundos por paso.

## Biblioteca estática para C / C++ / motores

La misma simulación se compila como **biblioteca estática** (`libelf_cloth.a`, `elf_cloth.lib`) y
**dinámica** (`.so`, `.dylib`, `.dll`), con una API en C. Sirve para enlazar la tela en un programa en
C/C++, en Unreal, en un plugin de Godot o Unity, o para usarla desde Python con `ctypes`.

```bash
./build_libs.sh                      # Windows: build_libs.bat   ->  dist/host/
./build_libs.sh aarch64-apple-ios    # otro target (iOS y Android usan la estática)
```

`dist/<target>/` contiene `include/elf_cloth.h` (generado por cbindgen en cada compilación),
`lib/` (estática y dinámica), `native-static-libs.txt` (bibliotecas del sistema que pide el enlazador
para la estática; en Linux `-lgcc_s -lutil -lrt -lpthread -lm -ldl -lc`), `skirt_rig.json` y un
ejemplo en `examples/c` (CMake y Makefile):

```bash
cmake -S dist/host/examples/c -B build && cmake --build build --config Release
./build/cloth_demo dist/host/skirt_rig.json
```

```c
ElfCloth *cloth = elf_cloth_new(rig_json);              // contenido de skirt_rig.json
ElfClothConfig cfg = elf_cloth_default_config();
elf_cloth_set_config(cloth, &cfg);
// cada fotograma: pin = hueso cadera (mundo) * su inversa de bind, 16 floats column-major
elf_cloth_push_pose_matrix(cloth, pin, capsules, caps * 7);   // o elf_cloth_push_pose(targets...)
if (elf_cloth_step(cloth, dt) == 1) elf_cloth_positions(cloth, positions, n * 3);
elf_cloth_free(cloth);
```

Ninguna función deja que un `panic` de Rust cruce a C. Todas validan punteros y longitudes, devuelven
un `ElfClothStatus` negativo si algo falla y `elf_cloth_last_error()` describe el problema. Un mismo
`ElfCloth` no debe usarse desde dos hilos a la vez. El perfil `dist` (LTO completo) deja la estática en
~28 MB y un ejecutable que la enlaza en ~14 MB en Linux x86_64. `PROFILE=release` compila más rápido.

### Qué tipo de biblioteca produce cada crate

| Crate | `crate-type` | Por qué |
|---|---|---|
| `cloth_core` | `rlib` | API Rust (Bevy/Rapier). La usan los demás; exportarla como C no tendría sentido |
| `proto` (`cloth_proto`) | `rlib` | Formato de red del servidor; solo lo enlaza el binario |
| `ffi` (`elf_cloth`) | `staticlib`, `cdylib`, `rlib` | API en C para enlazar en estático o dinámico |
| `wasm` (`elf_cloth_wasm`) | `cdylib`, `rlib` | wasm-bindgen necesita el módulo enlazado; una estática no aplica |
| `elf_cloth_server` | binario | El servidor nativo |

`cloth_core::ClothSim` es el único "driver" de la simulación: lo envuelven tanto la API en C como el
WASM, así que las tres formas de uso (servidor, navegador y biblioteca) simulan exactamente lo mismo.
`cargo test -p cloth_core` prueba ese comportamiento compartido.

## Huesos añadidos al personaje

El modelo original de Meshy traía 24 huesos Mixamo y 2 animaciones (Running, Walking).
`frontend/assets/elf_warrior_rigged.glb` tiene ahora **110 huesos** y **7 animaciones**:

* **84 huesos de falda** (`Skirt_cXX_rY`): 12 cadenas alrededor de la cadera × 7 anillos, hijos de `Hips`.
  Los 2 130 vértices de la falda se volvieron a pesar con interpolación bilineal entre las 4 partículas
  vecinas, con una transición suave donde la falda toca las piernas.
* **2 huesos de orejas** (`Ear_L`, `Ear_R`), pesados a las orejas de elfa (se mueven en Reposo, Saludar,
  Atacar, Saltar y Girar).
* **5 animaciones nuevas**: Idle (Reposo, respiración y orejas), Wave (Saludar), Attack (Atacar),
  Spin (Girar, la falda se abre) y Jump (Saltar).

Todo lo genera `tools/add_bones.py` a partir del GLB original, por si quieres cambiar la densidad de la
tela o las animaciones:

```bash
pip install numpy pillow
python3 tools/add_bones.py MODELO_ORIGINAL.glb /tmp/rigged.glb frontend/assets/skirt_rig.json
python3 tools/optimize_textures.py /tmp/rigged.glb frontend/assets/elf_warrior_rigged.glb   # WebP + compactar
```

`optimize_textures.py` acepta `--base`, `--normal` y `--mr` (tamaño de cada textura; por defecto
2048, 2048 y 1024).

`skirt_rig.json` describe la rejilla (posiciones de reposo, pines y cápsulas de colisión); lo leen tanto
el servidor como el navegador. Si cambias `NA`/`NV` en el script, reinicia el servidor.

## Controles

* **Animación**: 7 clips con fundido, velocidad y desplazamiento en círculo al caminar o correr.
  Al correr, el aire empuja la falda hacia atrás.
* **Tela de la falda**: rigidez de flexión (Hz), amortiguación, arrastre del aire, gravedad,
  libertad de la tela (cuánto puede alejarse de la forma animada) y reiniciar.
* **Viento**: fuerza, dirección y turbulencia.
* **Huesos**: ver esqueleto, partículas de la tela y cápsulas de colisión; posar a mano cualquier hueso
  del cuerpo u orejas con 3 deslizadores (se suma a la animación).

Si el servidor se cae o no está corriendo, el visor sigue funcionando con la falda rígida y se reconecta solo.

## Cómo funciona la tela

1. Cada fotograma, el navegador aplica la animación y envía la **matriz de la cadera**
   (`hips_world * hips_inverse_bind`, 16 floats) más las cápsulas de muslos, piernas y pies. La
   simulación multiplica esa matriz por las posiciones de reposo del rig para saber dónde estaría cada
   partícula si la falda fuera rígida (los `targets`).
2. La simulación interpola esas poses a 60 Hz (el navegador puede ir a 30 o 144 fps) y mueve el anillo
   superior con `SoftBodyKinematicTargets`; el resto de partículas cae, choca con las cápsulas y recibe el viento
   (`SoftBodyExternalForce`). Usa 2 subpasos de Rapier: las ataduras la mantienen estable.
   En el servidor, **cada conexión tiene su propia simulación** en un hilo a 60 Hz (hasta 16).
   En modo WASM corre en un **Web Worker** (`js/cloth-worker.js`) que devuelve las posiciones como
   `Float32Array` transferido, sin copias.
   Cada partícula está **atada** a su posición animada con un radio máximo que crece hacia el ruedo
   (3 cm cerca de la cadera, unos 60 cm en el borde). Si lo supera, un resorte amortiguado la devuelve.
   Esto es lo que usan los juegos ("max distance constraints") y evita que la falda quede invertida
   sobre la cadera o enrollada en las piernas después de correr. Las cápsulas de las piernas no tienen
   fricción, así que la tela resbala por las botas en vez de quedarse pegada.
   Dos casos especiales que la atadura sola no resuelve:
   * **Tramo doblado hacia arriba** (al correr, las rodillas levantan la falda): tirar hacia abajo solo
     comprime el tramo, como empujar un péndulo invertido por su eje. Se detecta y se empuja de lado,
     hacia afuera del cuerpo, para que se dé vuelta y caiga. Si con el cuerpo quieto sigue doblado más
     de 1 s, la tela se reconstruye en su forma.
   * **Tela trabada detrás de una pierna:** si una partícula queda lejos de su lugar más de 0,25 s, las
     cápsulas de las piernas dejan de colisionar 0,35 s para que la tela vuelva al lado correcto.
3. El navegador recibe las partículas, corrige el retardo de un fotograma desplazando cada cadena para que
   su punta coincida con la cadera actual y escribe la matriz mundial de cada hueso de falda. La
   orientación sale del marco animado girado hacia la dirección simulada de la cadena, de modo que un
   pliegue nunca voltea un hueso sobre sí mismo (lo que rompía la malla en esquirlas). El skinning normal de Three.js hace el resto.

## Estructura

```
start.sh / start.bat         arranque
proto/elf_cloth.proto        esquema Protocol Buffers del WebSocket (fuente única Rust + JS)
build_libs.sh / .bat         biblioteca estática/dinámica en C -> dist/
backend/                     workspace Rust
  cloth_core/                la simulación: mundo Rapier, tela, ataduras, cápsulas, ClothSim
  proto/                     cloth_proto: tipos prost de proto/elf_cloth.proto + conversiones
  src/main.rs                servidor nativo: axum + una ClothSim por conexión (WebSocket protobuf/JSON)
  wasm/                      ClothSim para el navegador (wasm-bindgen)
  ffi/                       ClothSim con API en C (staticlib + cdylib), cabecera y ejemplo
frontend/
  index.html                 interfaz (Tailwind)
  js/main.js                 escena, animación, UI
  js/skirt.js                partículas → huesos de falda
  js/physics.js              motor "servidor": WebSocket con protobuf (o JSON) y reconexión
  js/wasm-physics.js         motor "WASM": arranca el worker y le pasa poses
  js/cloth-worker.js         Web Worker que corre frontend/wasm/ a 60 Hz
  wasm/                      (se genera al compilar) elf_cloth_wasm.js + .wasm
  assets/                    GLB con huesos y skirt_rig.json
  src/input.css              fuente de Tailwind (npm i && npm run build:css para recompilar)
  vendor/three/              Three.js r187 (MIT)
  vendor/protobufjs/         protobufjs 8.8 (BSD-3)
tools/
  add_bones.py, glb.py       generador de huesos, pesos y animaciones
  optimize_textures.py       texturas a WebP y compactación del GLB
```

## Protocolo WebSocket (`/ws`): Protocol Buffers

El esquema está en **`proto/elf_cloth.proto`** y es la única fuente de verdad:

* **Rust:** el crate `backend/proto` (`cloth_proto`) lo compila al construir, con `prost` + `protox`.
  `protox` es un compilador de `.proto` escrito en Rust, así que **no hace falta instalar `protoc`**.
* **Navegador:** `protobufjs` (incluido en `frontend/vendor/protobufjs/`) lo carga al conectar desde
  `/proto/elf_cloth.proto`, que sirve el propio servidor.

El formato se negocia con el *subprotocolo* WebSocket:

| El cliente pide | Recibe | Frames |
|---|---|---|
| `elf-cloth.v1.proto` (lo que hace el visor) | Protobuf | binarios, un mensaje por frame |
| `elf-cloth.v1.json` o nada | JSON | texto (compatible con versiones anteriores) |

```proto
message ClientMessage { oneof msg { Pose pose = 1; Config config = 2; Reset reset = 3; } }
message Pose   { repeated float targets = 1; repeated float capsules = 2; repeated float pin = 3; }
message ServerMessage { oneof msg { Hello hello = 1; Cloth cloth = 2; } }
message Cloth  { uint32 frame = 1; repeated float positions = 2; }
```

El visor manda la pose compacta (`pin`: la matriz de cadera, 16 floats); `targets` (84 × 3 floats)
sigue aceptándose para clientes antiguos. Los campos de `Config` son `optional`: si no se envían, conservan su valor por defecto (igual que en
JSON). Con 84 partículas, cada mensaje `Cloth` ocupa ~1 KB en protobuf frente a ~1,8 KB en JSON, y cada
`Pose` con matriz 68 B. Con `?wire=json` en la URL se fuerza JSON para comparar. La etiqueta de
estado muestra el formato negociado ("servidor nativo · protobuf").

Ejemplo JSON (mismo contenido):
```json
{"type":"pose","pin":[m0, ..., m15],"capsules":[[ax,ay,az,bx,by,bz,r], ...]}
{"type":"pose","targets":[[x,y,z], ...84],"capsules":[...]}        // forma explícita
{"type":"config","wind":[x,y,z],"bendHz":6,"tetherRange":1, ...}
{"type":"reset"}
{"type":"hello","chains":12,"rings":7,"engine":"..."}   {"type":"cloth","frame":1234,"p":[...]}
```
