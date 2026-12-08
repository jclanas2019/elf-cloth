//! Skirt cloth simulation shared by the native server and the WebAssembly build.
//!
//! * The skirt of the elf is a Rapier soft-body cloth (`SoftBody::cloth`) whose top ring is pinned
//!   to the hips; the legs are kinematic capsules so the skirt reacts to the animation.
//! * Every particle is tethered to its animated position, so the cloth can never stay inverted or
//!   wrapped around a leg.
//! * Input: push [`ClientMsg`]s into [`ClothInbox`]. Output: [`ClothOutput`] after each update.
//!   The host decides how messages travel (WebSocket in the server, direct calls in WASM).

pub mod protocol;

use bevy::prelude::*;
use bevy_rapier3d::prelude::*;
use bevy_rapier3d::rapier::dynamics::SpringCoefficients;
pub use protocol::{ClientMsg, ClothConfig, RigFile, ServerMsg};

/// Physics rate of the cloth (one Rapier step of [`SUBSTEPS`] substeps per Bevy update).
pub const STEP_DT: f32 = 1.0 / 60.0;
/// Rapier substeps per step. 2 instead of 4 costs ~31 % less CPU; the tethers keep the cloth
/// stable (see examples/bench.rs and tests/driver.rs).
pub const SUBSTEPS: usize = 2;

mod driver;
pub use driver::ClothSim;

/// Adds the Rapier world and the skirt cloth. The host must add `TimePlugin` and `TransformPlugin`
/// (or `MinimalPlugins`) and run one `App::update` per [`STEP_DT`].
pub struct ClothPlugin {
    pub rig: RigFile,
}

impl Plugin for ClothPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(RapierPhysicsPlugin::<NoUserData>::default())
            .insert_resource(TimestepMode::Fixed { dt: STEP_DT, substeps: SUBSTEPS })
            .insert_resource(Rig {
                chains: self.rig.chains,
                rings: self.rig.rings,
                pinned: self.rig.pinned.clone(),
                rest: self.rig.rest_positions.iter().map(|p| Vec3::from_array(*p)).collect(),
            })
            .insert_resource(Sim { config_dirty: true, ..default() })
            .init_resource::<ClothInbox>()
            .init_resource::<ClothOutput>()
            .add_systems(Startup, setup_world)
            .add_systems(Update, (ingest_messages, apply_config, manage_cloth, update_capsules).chain())
            .add_systems(PostUpdate, publish_cloth.after(PhysicsSet::Writeback));
    }
}

/// Messages waiting to be applied on the next update.
#[derive(Resource, Default)]
pub struct ClothInbox(pub Vec<ClientMsg>);

/// World-space particle positions `[x0, y0, z0, x1, ...]` (index = chain * rings + ring).
#[derive(Resource, Default)]
pub struct ClothOutput {
    pub positions: Vec<f32>,
    pub frame: u64,
    /// Set when `positions` changed; the host clears it once sent.
    pub fresh: bool,
}

// --------------------------------------------------------------------------------------------
// state
// --------------------------------------------------------------------------------------------

#[derive(Resource, Clone)]
struct Rig {
    chains: usize,
    rings: usize,
    pinned: Vec<u32>,
    /// Rest positions (model space) used to expand a `pin` matrix into targets.
    rest: Vec<Vec3>,
}

/// One animated pose of the character, as sent by the browser.
#[derive(Clone, Default)]
struct Pose {
    /// Rigid-follow position of every skirt particle (world space).
    targets: Vec<Vec3>,
    /// Leg capsules: (a, b, radius) in world space.
    capsules: Vec<(Vec3, Vec3, f32)>,
}

impl Pose {
    fn lerp(&self, other: &Pose, t: f32) -> Pose {
        if self.targets.len() != other.targets.len() || self.capsules.len() != other.capsules.len() {
            return other.clone();
        }
        Pose {
            targets: self.targets.iter().zip(&other.targets).map(|(a, b)| a.lerp(*b, t)).collect(),
            capsules: self
                .capsules
                .iter()
                .zip(&other.capsules)
                .map(|(a, b)| (a.0.lerp(b.0, t), a.1.lerp(b.1, t), b.2))
                .collect(),
        }
    }
}

#[derive(Resource, Default)]
struct Sim {
    /// The browser renders at its own frame rate (30, 60, 144 Hz...). Poses are interpolated
    /// between the last two messages so the pinned ring and the leg capsules move smoothly at the
    /// 60 Hz physics rate instead of jumping (which would whip the cloth).
    from: Option<Pose>,
    to: Option<Pose>,
    since_pose: f32,
    pose_interval: f32,
    /// Interpolated pose used by this physics tick.
    targets: Option<Vec<Vec3>>,
    /// Targets of the previous tick (to know how fast the body moves).
    prev_targets: Option<Vec<Vec3>>,
    capsules: Vec<(Vec3, Vec3, f32)>,
    config: ClothConfig,
    config_dirty: bool,
    reset: bool,
    frame: u64,
    time: f32,
    /// How long part of the cloth has been held far outside its tether (trapped behind a leg).
    trapped_for: f32,
    /// Leg collisions are switched off until this time so a trapped cloth can pass back.
    ghost_until: f32,
    /// How long part of the cloth has been folded upside down.
    inverted_for: f32,
}

#[derive(Component)]
struct Skirt;

#[derive(Component)]
struct BodyCapsule {
    index: usize,
    half_height: f32,
    radius: f32,
}

// --------------------------------------------------------------------------------------------
// systems
// --------------------------------------------------------------------------------------------

fn setup_world(mut commands: Commands) {
    // ground (top face at y = 0)
    commands.spawn((
        RigidBody::Fixed,
        Collider::cuboid(20.0, 0.1, 20.0),
        Transform::from_xyz(0.0, -0.1, 0.0),
        Friction::coefficient(0.6),
    ));
}

fn ingest_messages(mut inbox: ResMut<ClothInbox>, mut sim: ResMut<Sim>, rig: Res<Rig>, time: Res<Time>) {
    sim.since_pose += time.delta_secs();
    for msg in inbox.0.drain(..) {
        match msg {
            ClientMsg::Pose { targets, capsules, pin } => {
                let targets: Vec<Vec3> = match pin {
                    // compact form: targets = pin * rest
                    Some(m) if targets.is_empty() && !rig.rest.is_empty() => {
                        let m = Mat4::from_cols_array(&m);
                        if !m.is_finite() {
                            continue;
                        }
                        rig.rest.iter().map(|r| m.transform_point3(*r)).collect()
                    }
                    _ => targets.iter().map(|p| Vec3::from_array(*p)).collect(),
                };
                let pose = Pose {
                    targets,
                    capsules: capsules
                        .iter()
                        .map(|c| (Vec3::new(c[0], c[1], c[2]), Vec3::new(c[3], c[4], c[5]), c[6]))
                        .collect(),
                };
                // big jump (teleport, locomotion toggled): rebuild the cloth there
                let jumped = sim.to.as_ref().is_some_and(|old| {
                    old.targets.len() == pose.targets.len()
                        && old.targets.iter().zip(&pose.targets).any(|(a, b)| a.distance(*b) > 0.6)
                });
                if jumped {
                    sim.reset = true;
                    sim.from = None;
                }
                // start the next segment from where the interpolation currently is
                let current = sim.current_pose();
                let dt = sim.since_pose.clamp(1.0 / 240.0, 0.25);
                sim.pose_interval = if sim.pose_interval == 0.0 { dt } else { sim.pose_interval * 0.8 + dt * 0.2 };
                sim.since_pose = 0.0;
                sim.from = current.or(Some(pose.clone()));
                sim.to = Some(pose);
            }
            ClientMsg::Config(cfg) => {
                sim.config = cfg;
                sim.config_dirty = true;
            }
            ClientMsg::Reset => sim.reset = true,
        }
    }
    if let Some(p) = sim.current_pose() {
        sim.prev_targets = sim.targets.take();
        sim.targets = Some(p.targets);
        sim.capsules = p.capsules;
    }
}

impl Sim {
    fn current_pose(&self) -> Option<Pose> {
        let to = self.to.as_ref()?;
        let Some(from) = self.from.as_ref() else { return Some(to.clone()) };
        let t = if self.pose_interval > 0.0 { (self.since_pose / self.pose_interval).clamp(0.0, 1.0) } else { 1.0 };
        Some(from.lerp(to, t))
    }
}

fn material(cfg: &ClothConfig) -> SoftBodyMaterial {
    let mut m = SoftBodyMaterial::uniform(60.0, 1.0);
    m.edge_softness = SpringCoefficients::new(cfg.stretch_hz, 1.0);
    m.bend_softness = SpringCoefficients::new(cfg.bend_hz, cfg.damping_ratio);
    m.deformation_damping = cfg.deformation_damping;
    m
}

fn apply_config(mut sim: ResMut<Sim>, mut cfg_q: Query<&mut RapierConfiguration>, mut skirts: Query<&mut SoftBodyMaterial, With<Skirt>>) {
    if !sim.config_dirty {
        return;
    }
    sim.config_dirty = false;
    for mut c in &mut cfg_q {
        c.gravity = Vec3::new(0.0, -sim.config.gravity, 0.0);
    }
    for mut m in &mut skirts {
        *m = material(&sim.config);
    }
}

fn manage_cloth(
    mut commands: Commands,
    mut sim: ResMut<Sim>,
    rig: Res<Rig>,
    time: Res<Time>,
    ctx: ReadRapierContext,
    mut skirts: Query<(Entity, &mut SoftBodyKinematicTargets, &mut SoftBodyExternalForce), With<Skirt>>,
) {
    sim.time += time.delta_secs();
    if sim.reset {
        sim.reset = false;
        for (e, ..) in &skirts {
            commands.entity(e).despawn();
        }
        return;
    }
    let Some(targets) = sim.targets.clone() else { return };
    if targets.len() != rig.chains * rig.rings {
        log::warn!("pose has {} targets, rig expects {}", targets.len(), rig.chains * rig.rings);
        sim.targets = None;
        return;
    }

    match skirts.single_mut() {
        Err(_) => {
            // spawn the cloth in the current pose
            let cfg = &sim.config;
            let builder = SoftBodyBuilder::cloth(Vec3::ZERO, Vec3::X, Vec3::NEG_Y, rig.chains, rig.rings)
                .positions(targets.clone())
                .pinned_particles(rig.pinned.iter().copied())
                .particle_mass(cfg.particle_mass)
                .particle_radius(0.03)
                .linear_damping(cfg.air_drag)
                .can_sleep(false);
            commands.spawn((
                Skirt,
                SoftBody::new(builder),
                material(cfg),
                Transform::IDENTITY,
                SoftBodyKinematicTargets(pin_targets(&rig, &targets)),
                SoftBodyExternalForce::default(),
                Friction { coefficient: 0.05, combine_rule: CoefficientCombineRule::Min },
            ));
            log::info!("skirt cloth spawned: {} x {} particles", rig.chains, rig.rings);
        }
        Ok((entity, mut kin, mut force)) => {
            kin.0 = pin_targets(&rig, &targets);
            let cfg = sim.config.clone();
            let t = sim.time;
            let dt = time.delta_secs().max(1e-3);
            let w = Vec3::from_array(cfg.wind);
            force.force = w * cfg.particle_mass;
            force.particle_forces.clear();

            let Ok(ctx) = ctx.single() else { return };
            let (Some(pos), Some(vel)) =
                (ctx.soft_body_particle_positions(entity), ctx.soft_body_particle_velocities(entity))
            else {
                return;
            };
            let pos: Vec<Vec3> = pos.collect();
            let vel: Vec<Vec3> = vel.collect();
            if pos.len() != targets.len() {
                return;
            }
            let prev = sim.prev_targets.as_ref().filter(|p| p.len() == targets.len());
            let dir = if w.length_squared() > 1e-6 { w.normalize() } else { Vec3::X };
            let side = Vec3::new(-dir.z, 0.35, dir.x);
            let mut trapped = 0usize;
            let mut inverted = 0usize;
            // body axis: centre of the pinned (waist) ring
            let center = rig.pinned.iter().map(|&i| targets[i as usize]).sum::<Vec3>() / rig.pinned.len().max(1) as f32;

            for c in 0..rig.chains {
                for k in 1..rig.rings {
                    let i = c * rig.rings + k;
                    let mut acc = Vec3::ZERO;

                    // Tether ("max distance" constraint, as in game cloth): every particle stays
                    // within a radius of where the animated skirt would be. The radius grows down
                    // the skirt, so the hem swings freely but the cloth can never stay inverted
                    // (folded up over the hips) or wrapped around a leg.
                    let d = targets[i] - pos[i];
                    let dist = d.length();
                    acc += d * cfg.shape_stiffness;
                    let radius = (0.03 + 0.10 * k as f32) * cfg.tether_range;
                    if dist > radius * TRAPPED_FACTOR + 0.05 {
                        trapped += 1;
                    }

                    // Folded upside down: the segment from the previous ring points the opposite
                    // way to the animated one. Pulling along the segment only compresses it (an
                    // inverted pendulum pushed along its axis), so push the tip sideways, outward
                    // from the body, and let it tip over and fall back into place.
                    let seg = pos[i] - pos[i - 1];
                    let target_seg = targets[i] - targets[i - 1];
                    if seg.dot(target_seg) < 0.2 * target_seg.length_squared() {
                        inverted += 1;
                        let mut out = targets[i] - center;
                        out.y = 0.0;
                        let out = out.normalize_or(Vec3::X);
                        let side = out - seg.normalize_or_zero() * out.dot(seg.normalize_or_zero());
                        acc += side.normalize_or(out) * FLIP_ACC;
                    }
                    if dist > radius {
                        let n = d / dist;
                        let v_target = prev.map(|p| (targets[i] - p[i]) / dt).unwrap_or(Vec3::ZERO);
                        let v_rel = (vel[i] - v_target).dot(n);
                        acc += n * ((dist - radius) * TETHER_K - v_rel.min(0.0) * TETHER_DAMP);
                    }

                    if cfg.turbulence > 0.0 {
                        let n = ((t * 2.3 + c as f32 * 0.9).sin() * (t * 1.7 + k as f32 * 1.3).cos()
                            + (t * 4.1 + (c * 7 + k) as f32).sin() * 0.5)
                            * cfg.turbulence;
                        acc += dir * n + side * n * 0.5;
                    }
                    if acc != Vec3::ZERO {
                        let acc = acc.clamp_length_max(MAX_ACC);
                        force.particle_forces.push((i as u32, acc * cfg.particle_mass));
                    }
                }
            }

            // The tether pulls a trapped particle toward its place, but a leg capsule in between
            // can hold it there (cloth "stuck to the legs/boots" after running). If that lasts,
            // let the cloth pass through the legs for a moment so it returns to the right side.
            // Last resort: a fold that does not open within a second rebuilds the cloth in shape,
            // but only once the body is nearly still (while running the knees keep lifting the
            // front of the skirt and the sideways push opens it; a rebuild there would pop).
            let body_speed = prev.map_or(0.0, |p| {
                rig.pinned.iter().map(|&i| targets[i as usize].distance(p[i as usize]) / dt).fold(0.0, f32::max)
            });
            sim.inverted_for = if inverted > 0 && body_speed < STILL_SPEED { sim.inverted_for + dt } else { 0.0 };
            if sim.inverted_for > INVERTED_RESET_TIME {
                log::info!("{inverted} cloth segments still folded upside down: rebuilding the cloth");
                sim.inverted_for = 0.0;
                sim.reset = true;
            }

            sim.trapped_for = if trapped > 0 { sim.trapped_for + dt } else { 0.0 };
            if sim.trapped_for > TRAPPED_TIME && sim.time >= sim.ghost_until {
                sim.ghost_until = sim.time + GHOST_TIME;
                sim.trapped_for = 0.0;
                log::info!("{trapped} cloth particles trapped behind the legs: releasing");
            }
        }
    }
}

/// Sideways push (m/s²) that tips a folded-up segment back over.
const FLIP_ACC: f32 = 60.0;
/// Waist speed (m/s) under which the body counts as still.
const STILL_SPEED: f32 = 0.8;
/// A fold that lasts longer than this (s) with the body still rebuilds the cloth.
const INVERTED_RESET_TIME: f32 = 1.0;
/// A particle farther than this many tether radii from its place counts as trapped.
const TRAPPED_FACTOR: f32 = 1.4;
/// How long particles must stay trapped before the legs let the cloth through (s).
const TRAPPED_TIME: f32 = 0.25;
/// How long the legs stop colliding with the cloth (s).
const GHOST_TIME: f32 = 0.35;

/// Stiffness (1/s²) and damping (1/s) of the tether once a particle leaves its radius.
const TETHER_K: f32 = 350.0;
const TETHER_DAMP: f32 = 18.0;
/// Safety cap on the corrective acceleration (m/s²).
const MAX_ACC: f32 = 200.0;

fn pin_targets(rig: &Rig, targets: &[Vec3]) -> Vec<(u32, Vec3)> {
    rig.pinned.iter().map(|&i| (i, targets[i as usize])).collect()
}

fn update_capsules(
    mut commands: Commands,
    sim: Res<Sim>,
    mut caps: Query<(Entity, &mut BodyCapsule, &mut Transform, &mut Collider, Has<ColliderDisabled>)>,
) {
    let ghost = sim.time < sim.ghost_until;
    let mut seen = vec![false; sim.capsules.len()];
    for (e, mut cap, mut tf, mut col, disabled) in &mut caps {
        if ghost && !disabled {
            commands.entity(e).insert(ColliderDisabled);
        } else if !ghost && disabled {
            commands.entity(e).remove::<ColliderDisabled>();
        }
        let Some(&(a, b, r)) = sim.capsules.get(cap.index) else {
            commands.entity(e).despawn();
            continue;
        };
        seen[cap.index] = true;
        let (pos, rot, half) = capsule_pose(a, b);
        tf.translation = pos;
        tf.rotation = rot;
        if (half - cap.half_height).abs() > 0.01 || (r - cap.radius).abs() > 0.005 {
            *col = Collider::capsule_y(half, r);
            cap.half_height = half;
            cap.radius = r;
        }
    }
    for (i, &(a, b, r)) in sim.capsules.iter().enumerate() {
        if !seen[i] {
            let (pos, rot, half) = capsule_pose(a, b);
            commands.spawn((
                BodyCapsule { index: i, half_height: half, radius: r },
                RigidBody::KinematicPositionBased,
                Collider::capsule_y(half, r),
                Transform::from_translation(pos).with_rotation(rot),
                // frictionless legs: the skirt slides off the boots instead of sticking to them
                Friction { coefficient: 0.0, combine_rule: CoefficientCombineRule::Min },
            ));
        }
    }
}

fn capsule_pose(a: Vec3, b: Vec3) -> (Vec3, Quat, f32) {
    let d = b - a;
    let len = d.length().max(1e-4);
    (a + d * 0.5, Quat::from_rotation_arc(Vec3::Y, d / len), len * 0.5)
}

fn publish_cloth(
    ctx: ReadRapierContext,
    mut out: ResMut<ClothOutput>,
    mut sim: ResMut<Sim>,
    skirts: Query<Entity, With<Skirt>>,
) {
    let Ok(skirt) = skirts.single() else { return };
    let Ok(ctx) = ctx.single() else { return };
    let Some(iter) = ctx.soft_body_particle_positions(skirt) else { return };
    out.positions.clear();
    for v in iter {
        if !v.is_finite() {
            sim.reset = true; // blown up: respawn from the current pose
            out.positions.clear();
            return;
        }
        out.positions.extend([v.x, v.y, v.z]);
    }
    sim.frame += 1;
    out.frame = sim.frame;
    out.fresh = true;
}
