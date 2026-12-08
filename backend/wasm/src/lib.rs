//! The Bevy + Rapier skirt cloth of `cloth_core`, compiled to WebAssembly.
//!
//! A thin wasm-bindgen wrapper over [`cloth_core::ClothSim`] (the same driver as the C static
//! library in `cloth_ffi`). The browser owns the clock: each animation frame it calls `pushPose`,
//! then `step(dt)`, then reads `positions()`. No server and no network are involved.
//!
//! Build (see start.sh / start.bat):
//!   cargo build -p elf_cloth_wasm --release --target wasm32-unknown-unknown
//!   wasm-bindgen --target web --out-dir ../frontend/wasm \
//!       target/wasm32-unknown-unknown/release/elf_cloth_wasm.wasm

use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub struct ClothSim(cloth_core::ClothSim);

#[wasm_bindgen]
impl ClothSim {
    /// `rig_json`: the content of `assets/skirt_rig.json`.
    #[wasm_bindgen(constructor)]
    pub fn new(rig_json: &str) -> Result<ClothSim, JsError> {
        cloth_core::ClothSim::from_json(rig_json).map(ClothSim).map_err(|e| JsError::new(&e))
    }

    #[wasm_bindgen(getter)]
    pub fn chains(&self) -> usize {
        self.0.chains()
    }

    #[wasm_bindgen(getter)]
    pub fn rings(&self) -> usize {
        self.0.rings()
    }

    /// Engine description shown by the page.
    #[wasm_bindgen(getter)]
    pub fn engine(&self) -> String {
        "Bevy 0.20 + bevy_rapier3d 0.37 (WASM)".into()
    }

    /// `targets`: `[x, y, z] * particles`, `capsules`: `[ax, ay, az, bx, by, bz, r] * capsules`.
    #[wasm_bindgen(js_name = pushPose)]
    pub fn push_pose(&mut self, targets: &[f32], capsules: &[f32]) {
        self.0.push_pose(targets, capsules);
    }

    /// Compact pose: `pin` = 16 floats, column-major matrix `hips_world * hips_inverse_bind`.
    #[wasm_bindgen(js_name = pushPoseMatrix)]
    pub fn push_pose_matrix(&mut self, pin: &[f32], capsules: &[f32]) -> Result<(), JsError> {
        let pin: &[f32; 16] = pin.try_into().map_err(|_| JsError::new("pin must have 16 floats"))?;
        self.0.push_pose_matrix(pin, capsules);
        Ok(())
    }

    /// Same JSON as the server's `config` message (without `type`).
    #[wasm_bindgen(js_name = setConfig)]
    pub fn set_config(&mut self, config_json: &str) -> Result<(), JsError> {
        self.0.set_config_json(config_json).map_err(|e| JsError::new(&e))
    }

    pub fn reset(&mut self) {
        self.0.reset();
    }

    /// Advance by `dt` seconds; true when new positions are ready.
    pub fn step(&mut self, dt: f32) -> bool {
        self.0.step(dt)
    }

    /// Latest particle positions `[x0, y0, z0, x1, ...]` (copied into a Float32Array).
    pub fn positions(&self) -> Vec<f32> {
        self.0.positions().to_vec()
    }

    #[wasm_bindgen(getter)]
    pub fn frame(&self) -> f64 {
        self.0.frame() as f64
    }
}
