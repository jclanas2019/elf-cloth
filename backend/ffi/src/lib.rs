//! C ABI over [`cloth_core::ClothSim`]: the elf's skirt cloth as a static or dynamic library.
//!
//! Every function is panic-safe (a Rust panic never unwinds into C) and checks its pointers.
//! On failure functions return a negative [`ElfClothStatus`] (or NULL) and
//! [`elf_cloth_last_error`] describes the problem.
//!
//! Typical frame loop:
//! ```c
//! ElfCloth *cloth = elf_cloth_new(rig_json);          // content of skirt_rig.json
//! elf_cloth_set_config(cloth, &config);              // optional (elf_cloth_default_config())
//! for (;;) {
//!     elf_cloth_push_pose(cloth, targets, n * 3, capsules, caps * 7);
//!     if (elf_cloth_step(cloth, dt) == 1)
//!         elf_cloth_positions(cloth, positions, n * 3);
//! }
//! elf_cloth_free(cloth);
//! ```

use std::cell::RefCell;
use std::ffi::{CStr, CString, c_char};
use std::panic::{AssertUnwindSafe, catch_unwind};

use cloth_core::{ClothConfig, ClothSim};

/// Opaque simulation handle.
pub struct ElfCloth {
    sim: ClothSim,
}

/// Result codes. Non-negative values mean success.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElfClothStatus {
    Ok = 0,
    /// A required pointer was NULL.
    NullPointer = -1,
    /// Bad length, bad JSON, wrong particle count...
    InvalidArgument = -2,
    /// Internal error (a Rust panic was caught). The handle should be freed.
    Internal = -3,
}

/// Cloth parameters (same meaning as the web panel / the server's `config` message).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ElfClothConfig {
    /// Wind acceleration (m/s²), world space.
    pub wind: [f32; 3],
    /// Gusts on top of the wind (m/s²).
    pub turbulence: f32,
    /// Gravity (m/s², positive = down).
    pub gravity: f32,
    /// Stretch stiffness (natural frequency, Hz).
    pub stretch_hz: f32,
    /// Bending stiffness (natural frequency, Hz).
    pub bend_hz: f32,
    /// Bending damping ratio.
    pub damping_ratio: f32,
    /// Damping of deformation modes (1/s).
    pub deformation_damping: f32,
    /// Linear air drag of the particles (1/s).
    pub air_drag: f32,
    /// Mass of one particle (kg).
    pub particle_mass: f32,
    /// Gentle pull toward the animated shape (1/s²).
    pub shape_stiffness: f32,
    /// Scale of the tether radii (1 = default; larger = looser cloth).
    pub tether_range: f32,
}

impl From<ClothConfig> for ElfClothConfig {
    fn from(c: ClothConfig) -> Self {
        Self {
            wind: c.wind,
            turbulence: c.turbulence,
            gravity: c.gravity,
            stretch_hz: c.stretch_hz,
            bend_hz: c.bend_hz,
            damping_ratio: c.damping_ratio,
            deformation_damping: c.deformation_damping,
            air_drag: c.air_drag,
            particle_mass: c.particle_mass,
            shape_stiffness: c.shape_stiffness,
            tether_range: c.tether_range,
        }
    }
}

impl From<ElfClothConfig> for ClothConfig {
    fn from(c: ElfClothConfig) -> Self {
        Self {
            wind: c.wind,
            turbulence: c.turbulence,
            gravity: c.gravity,
            stretch_hz: c.stretch_hz,
            bend_hz: c.bend_hz,
            damping_ratio: c.damping_ratio,
            deformation_damping: c.deformation_damping,
            air_drag: c.air_drag,
            particle_mass: c.particle_mass,
            shape_stiffness: c.shape_stiffness,
            tether_range: c.tether_range,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// error plumbing
// ---------------------------------------------------------------------------------------------

thread_local! {
    static LAST_ERROR: RefCell<Option<CString>> = const { RefCell::new(None) };
}

fn set_error(msg: impl Into<String>) {
    let msg = msg.into().replace('\0', " ");
    LAST_ERROR.with(|e| *e.borrow_mut() = CString::new(msg).ok());
}

fn clear_error() {
    LAST_ERROR.with(|e| *e.borrow_mut() = None);
}

/// Runs `f`, converting panics into `ElfClothStatus::Internal`.
fn guard(f: impl FnOnce() -> Result<i32, (ElfClothStatus, String)>) -> i32 {
    clear_error();
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(v)) => v,
        Ok(Err((status, msg))) => {
            set_error(msg);
            status as i32
        }
        Err(p) => {
            let msg = p
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| p.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown panic".into());
            set_error(format!("internal error: {msg}"));
            ElfClothStatus::Internal as i32
        }
    }
}

fn null(what: &str) -> (ElfClothStatus, String) {
    (ElfClothStatus::NullPointer, format!("{what} is NULL"))
}

fn invalid(msg: impl Into<String>) -> (ElfClothStatus, String) {
    (ElfClothStatus::InvalidArgument, msg.into())
}

unsafe fn sim_mut<'a>(cloth: *mut ElfCloth) -> Result<&'a mut ClothSim, (ElfClothStatus, String)> {
    unsafe { cloth.as_mut() }.map(|c| &mut c.sim).ok_or_else(|| null("cloth"))
}

unsafe fn sim_ref<'a>(cloth: *const ElfCloth) -> Option<&'a ClothSim> {
    unsafe { cloth.as_ref() }.map(|c| &c.sim)
}

unsafe fn c_str<'a>(s: *const c_char, what: &str) -> Result<&'a str, (ElfClothStatus, String)> {
    if s.is_null() {
        return Err(null(what));
    }
    unsafe { CStr::from_ptr(s) }.to_str().map_err(|_| invalid(format!("{what} is not valid UTF-8")))
}

/// Copies up to `capacity` floats of `src` into `out` (if not NULL); returns `src.len()`.
unsafe fn copy_out(src: &[f32], out: *mut f32, capacity: usize) -> usize {
    if !out.is_null() {
        let n = src.len().min(capacity);
        unsafe { std::ptr::copy_nonoverlapping(src.as_ptr(), out, n) };
    }
    src.len()
}

// ---------------------------------------------------------------------------------------------
// API
// ---------------------------------------------------------------------------------------------

/// Library version, e.g. "0.1.0 (Bevy 0.20, bevy_rapier3d 0.37)". Static string, do not free.
#[unsafe(no_mangle)]
pub extern "C" fn elf_cloth_version() -> *const c_char {
    concat!(env!("CARGO_PKG_VERSION"), " (Bevy 0.20, bevy_rapier3d 0.37)\0").as_ptr().cast()
}

/// Message of the last error on this thread, or NULL. Valid until the next call on this thread.
#[unsafe(no_mangle)]
pub extern "C" fn elf_cloth_last_error() -> *const c_char {
    LAST_ERROR.with(|e| e.borrow().as_ref().map_or(std::ptr::null(), |s| s.as_ptr()))
}

/// Default parameters (the values used by the web viewer).
#[unsafe(no_mangle)]
pub extern "C" fn elf_cloth_default_config() -> ElfClothConfig {
    ClothConfig::default().into()
}

/// Creates a simulation from the content of `skirt_rig.json` (UTF-8, NUL-terminated).
/// Returns NULL on error (see elf_cloth_last_error). Free with elf_cloth_free.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn elf_cloth_new(rig_json: *const c_char) -> *mut ElfCloth {
    let mut out: *mut ElfCloth = std::ptr::null_mut();
    guard(|| {
        let json = unsafe { c_str(rig_json, "rig_json") }?;
        let sim = ClothSim::from_json(json).map_err(invalid)?;
        out = Box::into_raw(Box::new(ElfCloth { sim }));
        Ok(0)
    });
    out
}

/// Destroys a simulation. NULL is ignored.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn elf_cloth_free(cloth: *mut ElfCloth) {
    if !cloth.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| drop(unsafe { Box::from_raw(cloth) })));
    }
}

/// Chains around the hips (0 if cloth is NULL).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn elf_cloth_chains(cloth: *const ElfCloth) -> usize {
    unsafe { sim_ref(cloth) }.map_or(0, |s| s.chains())
}

/// Rings from the waist to the hem (0 if cloth is NULL).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn elf_cloth_rings(cloth: *const ElfCloth) -> usize {
    unsafe { sim_ref(cloth) }.map_or(0, |s| s.rings())
}

/// chains * rings. Particle i = chain * rings + ring; ring 0 is pinned to the hips.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn elf_cloth_particle_count(cloth: *const ElfCloth) -> usize {
    unsafe { sim_ref(cloth) }.map_or(0, |s| s.particle_count())
}

/// Copies the bind-pose particle positions (model space, metres, `x,y,z` per particle) into
/// `out` (up to `capacity` floats; `out` may be NULL). Returns the number of floats available.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn elf_cloth_rest_positions(cloth: *const ElfCloth, out: *mut f32, capacity: usize) -> usize {
    let Some(sim) = (unsafe { sim_ref(cloth) }) else { return 0 };
    unsafe { copy_out(sim.rest_positions().as_flattened(), out, capacity) }
}

/// Sets the cloth parameters.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn elf_cloth_set_config(cloth: *mut ElfCloth, config: *const ElfClothConfig) -> i32 {
    guard(|| {
        let sim = unsafe { sim_mut(cloth) }?;
        let cfg = *unsafe { config.as_ref() }.ok_or_else(|| null("config"))?;
        sim.set_config(cfg.into());
        Ok(0)
    })
}

/// Sets the cloth parameters from JSON (same keys as the web viewer: "bendHz", "tetherRange"...).
/// Missing keys take their default value.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn elf_cloth_set_config_json(cloth: *mut ElfCloth, json: *const c_char) -> i32 {
    guard(|| {
        let sim = unsafe { sim_mut(cloth) }?;
        let json = unsafe { c_str(json, "json") }?;
        sim.set_config_json(json).map_err(invalid)?;
        Ok(0)
    })
}

/// Animated pose of this frame (world space, metres, Y up).
/// `targets`: `x,y,z` of every particle as if the skirt were rigid on the hips (particle_count*3
/// floats). `capsules`: `ax,ay,az, bx,by,bz, radius` per body capsule (legs), may be NULL if
/// `capsules_len` is 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn elf_cloth_push_pose(
    cloth: *mut ElfCloth,
    targets: *const f32,
    targets_len: usize,
    capsules: *const f32,
    capsules_len: usize,
) -> i32 {
    guard(|| {
        let sim = unsafe { sim_mut(cloth) }?;
        if targets.is_null() {
            return Err(null("targets"));
        }
        let expected = sim.particle_count() * 3;
        if targets_len != expected {
            return Err(invalid(format!("targets_len is {targets_len}, expected {expected}")));
        }
        if capsules_len % 7 != 0 {
            return Err(invalid("capsules_len must be a multiple of 7"));
        }
        if capsules_len > 0 && capsules.is_null() {
            return Err(null("capsules"));
        }
        let t = unsafe { std::slice::from_raw_parts(targets, targets_len) };
        let c = if capsules_len == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(capsules, capsules_len) } };
        if !t.iter().chain(c).all(|v| v.is_finite()) {
            return Err(invalid("pose contains NaN or infinity"));
        }
        sim.push_pose(t, c);
        Ok(0)
    })
}

/// Compact alternative to elf_cloth_push_pose: `pin` is the column-major 4x4 matrix (16 floats)
/// mapping the rig's rest positions to world space (hips_world * hips_inverse_bind); the library
/// computes the targets. `capsules` as in elf_cloth_push_pose.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn elf_cloth_push_pose_matrix(
    cloth: *mut ElfCloth,
    pin: *const f32,
    capsules: *const f32,
    capsules_len: usize,
) -> i32 {
    guard(|| {
        let sim = unsafe { sim_mut(cloth) }?;
        if pin.is_null() {
            return Err(null("pin"));
        }
        if sim.rest_positions().is_empty() {
            return Err(invalid("the rig has no restPositions: use elf_cloth_push_pose"));
        }
        if capsules_len % 7 != 0 {
            return Err(invalid("capsules_len must be a multiple of 7"));
        }
        if capsules_len > 0 && capsules.is_null() {
            return Err(null("capsules"));
        }
        let m: [f32; 16] = unsafe { std::slice::from_raw_parts(pin, 16) }.try_into().unwrap();
        let c = if capsules_len == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(capsules, capsules_len) } };
        if !m.iter().chain(c).all(|v| v.is_finite()) {
            return Err(invalid("pose contains NaN or infinity"));
        }
        sim.push_pose_matrix(&m, c);
        Ok(0)
    })
}

/// Rebuilds the cloth in the current pose (e.g. after teleporting the character).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn elf_cloth_reset(cloth: *mut ElfCloth) -> i32 {
    guard(|| {
        unsafe { sim_mut(cloth) }?.reset();
        Ok(0)
    })
}

/// Advances by `dt` seconds (fixed 60 Hz steps inside, at most 4 per call).
/// Returns 1 if new positions are ready, 0 if not, or a negative ElfClothStatus.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn elf_cloth_step(cloth: *mut ElfCloth, dt: f32) -> i32 {
    guard(|| Ok(unsafe { sim_mut(cloth) }?.step(dt) as i32))
}

/// Copies the simulated particle positions (world space, `x,y,z` per particle) into `out`
/// (up to `capacity` floats; `out` may be NULL to query the size). Returns the number of floats
/// available: 0 before the first pose, then particle_count * 3.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn elf_cloth_positions(cloth: *const ElfCloth, out: *mut f32, capacity: usize) -> usize {
    let Some(sim) = (unsafe { sim_ref(cloth) }) else { return 0 };
    unsafe { copy_out(sim.positions(), out, capacity) }
}

/// Number of physics updates published so far.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn elf_cloth_frame(cloth: *const ElfCloth) -> u64 {
    unsafe { sim_ref(cloth) }.map_or(0, |s| s.frame())
}
