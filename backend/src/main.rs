//! Elf Cloth server
//!
//! * Every WebSocket connection gets its **own** cloth simulation (`cloth_core::ClothSim`, the
//!   same Bevy + Rapier driver as the WASM build and the C library) on its own thread at 60 Hz,
//!   so several viewers never fight over one skirt.
//! * The browser sends the animated pose (the hips "pin" matrix + leg capsules) and receives the
//!   simulated particle positions, which drive the skirt bones of the GLB.
//!   Wire format: Protocol Buffers (`proto/elf_cloth.proto`, subprotocol `elf-cloth.v1.proto`),
//!   or JSON for clients that do not negotiate it.
//! * axum also serves the web frontend (Three.js + TailwindCSS) and the `.proto` schema.

use std::{
    net::SocketAddr,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use axum::{
    Router,
    extract::{
        State,
        ws::{Message as WsMessage, WebSocket, WebSocketUpgrade},
    },
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
};
use cloth_core::{
    ClothSim, STEP_DT,
    protocol::{ClientMsg, RigFile, ServerMsg},
};
use cloth_proto::{SUBPROTOCOL_JSON, SUBPROTOCOL_PROTOBUF};
use crossbeam_channel::{Receiver, TryRecvError};
use futures_util::{SinkExt, StreamExt};
use log::{info, warn};
use tokio::sync::mpsc;
use tower_http::services::ServeDir;

/// Each client costs one thread and ~1.3 ms of CPU per physics step (60 Hz).
const MAX_CLIENTS: usize = 16;

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let root = std::env::var("ELF_ROOT").map(PathBuf::from).unwrap_or_else(|_| {
        // started from backend/ with `cargo run` or from the project root
        let cwd = std::env::current_dir().unwrap();
        if cwd.join("frontend").exists() { cwd } else { cwd.join("..") }
    });
    let frontend = root.join("frontend");
    let port: u16 = std::env::var("PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(8080);

    let rig_path = frontend.join("assets").join("skirt_rig.json");
    let rig_json = std::fs::read_to_string(&rig_path)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", rig_path.display()));
    let rig: RigFile = serde_json::from_str(&rig_json).expect("invalid skirt_rig.json");
    ClothSim::from_json(&rig_json).expect("skirt_rig.json cannot build a simulation");

    let shared = Shared {
        rig_json: Arc::new(rig_json),
        info: ServerInfo {
            chains: rig.chains,
            rings: rig.rings,
            engine: "Bevy 0.20 + bevy_rapier3d 0.37 (servidor nativo)".into(),
        },
        clients: Arc::new(AtomicUsize::new(0)),
    };

    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(serve(frontend, root.join("proto"), port, shared));
}

// --------------------------------------------------------------------------------------------
// web server
// --------------------------------------------------------------------------------------------

/// What every client learns on connection.
#[derive(Clone)]
struct ServerInfo {
    chains: usize,
    rings: usize,
    engine: String,
}

#[derive(Clone)]
struct Shared {
    rig_json: Arc<String>,
    info: ServerInfo,
    clients: Arc<AtomicUsize>,
}

/// One simulation result.
struct ClothFrame {
    frame: u64,
    positions: Vec<f32>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Encoding {
    Protobuf,
    Json,
}

impl Encoding {
    fn hello(self, i: &ServerInfo) -> WsMessage {
        match self {
            Encoding::Protobuf => WsMessage::Binary(cloth_proto::encode_hello(i.chains, i.rings, &i.engine).into()),
            Encoding::Json => WsMessage::Text(
                serde_json::to_string(&ServerMsg::Hello { chains: i.chains, rings: i.rings, engine: i.engine.clone() })
                    .unwrap()
                    .into(),
            ),
        }
    }

    fn cloth(self, f: &ClothFrame) -> WsMessage {
        match self {
            Encoding::Protobuf => WsMessage::Binary(cloth_proto::encode_cloth(f.frame, &f.positions).into()),
            Encoding::Json => {
                let p = f.positions.iter().map(|x| (x * 10000.0).round() / 10000.0).collect();
                WsMessage::Text(serde_json::to_string(&ServerMsg::Cloth { frame: f.frame, p }).unwrap().into())
            }
        }
    }
}

async fn serve(frontend: PathBuf, proto_dir: PathBuf, port: u16, shared: Shared) {
    let app = Router::new()
        .route("/ws", get(ws_handler))
        .with_state(shared)
        // the schema the browser loads (single source of truth with the Rust build)
        .nest_service("/proto", ServeDir::new(&proto_dir))
        .fallback_service(ServeDir::new(&frontend));

    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .unwrap_or_else(|e| panic!("cannot bind {addr}: {e}"));
    println!("\n  Elf Cloth listo en  http://{addr}  (frontend: {})\n", frontend.display());
    axum::serve(listener, app).await.unwrap();
}

async fn ws_handler(ws: WebSocketUpgrade, State(s): State<Shared>) -> Response {
    if s.clients.load(Ordering::Relaxed) >= MAX_CLIENTS {
        warn!("refusing connection: {MAX_CLIENTS} clients already connected");
        return (StatusCode::SERVICE_UNAVAILABLE, "too many clients").into_response();
    }
    // the browser offers "elf-cloth.v1.proto"; anything else (or nothing) gets JSON
    let ws = ws.protocols([SUBPROTOCOL_PROTOBUF, SUBPROTOCOL_JSON]);
    let enc = match ws.selected_protocol().and_then(|p| p.to_str().ok()) {
        Some(SUBPROTOCOL_PROTOBUF) => Encoding::Protobuf,
        _ => Encoding::Json,
    };
    ws.on_upgrade(move |socket| client(socket, s, enc)).into_response()
}

/// Decrements the client counter however the connection ends.
struct ClientSlot(Arc<AtomicUsize>);

impl Drop for ClientSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

async fn client(socket: WebSocket, s: Shared, enc: Encoding) {
    let n = s.clients.fetch_add(1, Ordering::Relaxed) + 1;
    let _slot = ClientSlot(s.clients.clone());
    info!("browser connected ({enc:?}), {n} client(s)");

    // this connection's own simulation
    let (in_tx, in_rx) = crossbeam_channel::unbounded::<ClientMsg>();
    let (out_tx, mut out_rx) = mpsc::channel::<ClothFrame>(2);
    let rig = s.rig_json.clone();
    let sim_thread = std::thread::Builder::new()
        .name("cloth-sim".into())
        .spawn(move || simulate(&rig, in_rx, out_tx))
        .expect("cannot start simulation thread");

    let (mut sink, mut stream) = socket.split();
    if sink.send(enc.hello(&s.info)).await.is_err() {
        return;
    }
    let send = tokio::spawn(async move {
        while let Some(frame) = out_rx.recv().await {
            if sink.send(enc.cloth(&frame)).await.is_err() {
                break;
            }
        }
    });

    while let Some(Ok(msg)) = stream.next().await {
        let decoded = match msg {
            WsMessage::Binary(b) => cloth_proto::decode_client(&b),
            WsMessage::Text(t) => serde_json::from_str::<ClientMsg>(&t).map_err(|e| e.to_string()),
            _ => continue,
        };
        match decoded {
            Ok(m) => {
                if in_tx.send(m).is_err() {
                    break; // simulation thread ended
                }
            }
            Err(e) => warn!("bad message: {e}"),
        }
    }
    drop(in_tx); // stops the simulation thread
    send.abort();
    let _ = tokio::task::spawn_blocking(move || sim_thread.join()).await;
    info!("browser disconnected");
}

/// Runs one client's cloth at 60 Hz until the connection's sender is dropped.
fn simulate(rig_json: &str, inbox: Receiver<ClientMsg>, outbox: mpsc::Sender<ClothFrame>) {
    let mut sim = ClothSim::from_json(rig_json).expect("rig validated at startup");
    let period = Duration::from_secs_f32(STEP_DT);
    let mut last = Instant::now();
    let mut next = last + period;
    loop {
        loop {
            match inbox.try_recv() {
                Ok(m) => sim.push_message(m),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        let now = Instant::now();
        let fresh = sim.step((now - last).as_secs_f32());
        last = now;
        if fresh {
            // a slow client just skips frames instead of queueing them
            let _ = outbox.try_send(ClothFrame { frame: sim.frame(), positions: sim.positions().to_vec() });
        }
        let now = Instant::now();
        if next > now {
            std::thread::sleep(next - now);
            next += period;
        } else {
            next = now + period; // fell behind: don't try to catch up
        }
    }
}
