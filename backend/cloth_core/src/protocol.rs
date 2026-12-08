//! JSON messages exchanged with the browser over the WebSocket.
use serde::{Deserialize, Serialize};

#[derive(Deserialize, Debug)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ClientMsg {
    /// Animated pose of the character for this frame.
    Pose {
        /// Rigid-follow world position of every skirt particle (index = chain * rings + ring).
        /// May be empty when `pin` is given.
        #[serde(default)]
        targets: Vec<[f32; 3]>,
        /// Leg capsules `[ax, ay, az, bx, by, bz, radius]` in world space.
        #[serde(default)]
        capsules: Vec<[f32; 7]>,
        /// Compact alternative to `targets`: the column-major 4x4 matrix that maps the rig's rest
        /// positions (model space) to world space, i.e. `hips_world * hips_inverse_bind`.
        /// 16 floats instead of 3 per particle; the simulation computes the targets itself.
        #[serde(default)]
        pin: Option<[f32; 16]>,
    },
    /// Cloth / world parameters from the control panel.
    Config(ClothConfig),
    /// Throw the cloth away and rebuild it in the current pose.
    Reset,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(default, rename_all = "camelCase")]
pub struct ClothConfig {
    pub wind: [f32; 3],
    pub turbulence: f32,
    pub gravity: f32,
    pub stretch_hz: f32,
    pub bend_hz: f32,
    pub damping_ratio: f32,
    pub deformation_damping: f32,
    pub air_drag: f32,
    pub particle_mass: f32,
    /// Gentle pull (1/s²) of every particle toward the animated skirt shape.
    pub shape_stiffness: f32,
    /// Scale of the tether radii (how far the cloth may leave the animated shape).
    pub tether_range: f32,
}

impl Default for ClothConfig {
    fn default() -> Self {
        Self {
            wind: [0.0, 0.0, 0.0],
            turbulence: 0.0,
            gravity: 9.81,
            stretch_hz: 60.0,
            bend_hz: 6.0,
            damping_ratio: 0.6,
            deformation_damping: 0.5,
            air_drag: 0.8,
            particle_mass: 0.03,
            shape_stiffness: 3.0,
            tether_range: 1.0,
        }
    }
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ServerMsg {
    Hello { chains: usize, rings: usize, engine: String },
    Cloth { frame: u64, p: Vec<f32> },
}

/// The part of `frontend/assets/skirt_rig.json` the simulation needs.
#[derive(Deserialize, Clone, Debug)]
pub struct RigFile {
    pub chains: usize,
    pub rings: usize,
    pub pinned: Vec<u32>,
    /// Bind-pose particle positions in model space (metres). Hosts transform them by the hips
    /// bone to build the per-frame targets.
    #[serde(default, rename = "restPositions")]
    pub rest_positions: Vec<[f32; 3]>,
}
