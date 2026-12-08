//! [`ClothSim`]: a self-contained cloth simulation driven by the caller's clock.
//!
//! This is the one entry point shared by every binding that runs the simulation in-process:
//! the WebAssembly build (`elf_cloth_wasm`) and the C static/dynamic library (`cloth_ffi`).
//! The native server runs the same [`ClothPlugin`] inside its own Bevy loop instead.

use std::time::Duration;

use bevy::{
    prelude::*,
    time::{TimePlugin, TimeUpdateStrategy},
};

use crate::{ClientMsg, ClothConfig, ClothInbox, ClothOutput, ClothPlugin, RigFile, STEP_DT};

/// Most physics updates run in one [`ClothSim::step`] call: after a long pause the cloth skips
/// time instead of trying to catch up.
pub const MAX_STEPS_PER_CALL: u32 = 4;

pub struct ClothSim {
    app: App,
    rig: RigFile,
    accumulator: f32,
}

impl ClothSim {
    pub fn from_rig(rig: RigFile) -> Self {
        let mut app = App::new();
        app.add_plugins((TimePlugin, TransformPlugin, ClothPlugin { rig: rig.clone() }))
            // physics time comes from the fixed step, not from a wall clock
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(STEP_DT)));
        app.finish();
        app.cleanup();
        app.update(); // run Startup (ground)
        Self { app, rig, accumulator: 0.0 }
    }

    /// `rig_json`: the content of `frontend/assets/skirt_rig.json`.
    pub fn from_json(rig_json: &str) -> Result<Self, String> {
        let rig: RigFile = serde_json::from_str(rig_json).map_err(|e| format!("invalid rig JSON: {e}"))?;
        if rig.chains < 2 || rig.rings < 2 {
            return Err("rig needs at least 2 chains and 2 rings".into());
        }
        Ok(Self::from_rig(rig))
    }

    pub fn chains(&self) -> usize {
        self.rig.chains
    }

    pub fn rings(&self) -> usize {
        self.rig.rings
    }

    /// Bind-pose particle positions `[x, y, z] * particles` in model space (empty if the rig file
    /// has none).
    pub fn rest_positions(&self) -> &[[f32; 3]] {
        &self.rig.rest_positions
    }

    pub fn particle_count(&self) -> usize {
        self.rig.chains * self.rig.rings
    }

    /// Animated pose of this frame. `targets`: `[x, y, z] * particles` (rigid-follow positions),
    /// `capsules`: `[ax, ay, az, bx, by, bz, r] * capsules`, all in world space (metres, Y up).
    pub fn push_pose(&mut self, targets: &[f32], capsules: &[f32]) {
        let msg = ClientMsg::Pose {
            targets: targets.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect(),
            capsules: capsules
                .chunks_exact(7)
                .map(|c| [c[0], c[1], c[2], c[3], c[4], c[5], c[6]])
                .collect(),
            pin: None,
        };
        self.inbox().push(msg);
    }

    /// Compact pose: `pin` is the column-major 4x4 matrix mapping the rig's rest positions to
    /// world space (`hips_world * hips_inverse_bind`); the targets are computed from it.
    /// Needs a rig with `restPositions`.
    pub fn push_pose_matrix(&mut self, pin: &[f32; 16], capsules: &[f32]) {
        let msg = ClientMsg::Pose {
            targets: Vec::new(),
            capsules: capsules
                .chunks_exact(7)
                .map(|c| [c[0], c[1], c[2], c[3], c[4], c[5], c[6]])
                .collect(),
            pin: Some(*pin),
        };
        self.inbox().push(msg);
    }

    pub fn set_config(&mut self, config: ClothConfig) {
        self.inbox().push(ClientMsg::Config(config));
    }

    /// Same JSON as the server's `config` message (without `type`); missing fields keep defaults.
    pub fn set_config_json(&mut self, json: &str) -> Result<(), String> {
        let cfg: ClothConfig = serde_json::from_str(json).map_err(|e| format!("invalid config JSON: {e}"))?;
        self.set_config(cfg);
        Ok(())
    }

    /// Queue any protocol message (pose, config or reset) for the next step.
    pub fn push_message(&mut self, msg: ClientMsg) {
        self.inbox().push(msg);
    }

    /// Rebuild the cloth in the current pose.
    pub fn reset(&mut self) {
        self.inbox().push(ClientMsg::Reset);
    }

    /// Advance by `dt` seconds of wall time (fixed 60 Hz steps, at most [`MAX_STEPS_PER_CALL`]).
    /// Returns true when new positions are ready.
    pub fn step(&mut self, dt: f32) -> bool {
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        self.accumulator = (self.accumulator + dt).min(STEP_DT * MAX_STEPS_PER_CALL as f32);
        let mut steps = 0;
        while self.accumulator >= STEP_DT && steps < MAX_STEPS_PER_CALL {
            self.app.update();
            self.accumulator -= STEP_DT;
            steps += 1;
        }
        let mut out = self.app.world_mut().resource_mut::<ClothOutput>();
        std::mem::take(&mut out.fresh)
    }

    /// Latest particle positions `[x0, y0, z0, x1, ...]` (empty until the first pose).
    pub fn positions(&self) -> &[f32] {
        &self.app.world().resource::<ClothOutput>().positions
    }

    /// Number of physics updates published so far.
    pub fn frame(&self) -> u64 {
        self.app.world().resource::<ClothOutput>().frame
    }

    fn inbox(&mut self) -> &mut Vec<ClientMsg> {
        &mut self.app.world_mut().resource_mut::<ClothInbox>().into_inner().0
    }
}
