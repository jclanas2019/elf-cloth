//! Behaviour shared by every in-process binding (WASM, C static library).
use cloth_core::{ClothConfig, ClothSim};

fn rig_text() -> String {
    std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../frontend/assets/skirt_rig.json")).unwrap()
}

fn rest() -> Vec<[f32; 3]> {
    let v: serde_json::Value = serde_json::from_str(&rig_text()).unwrap();
    serde_json::from_value(v["restPositions"].clone()).unwrap()
}

fn max_dev(sim: &ClothSim, rest: &[[f32; 3]], z: f32) -> f32 {
    let p = sim.positions();
    rest.iter().enumerate().map(|(i, r)| {
        ((p[3 * i] - r[0]).powi(2) + (p[3 * i + 1] - r[1]).powi(2) + (p[3 * i + 2] - r[2] - z).powi(2)).sqrt()
    }).fold(0.0, f32::max)
}

#[test]
fn hangs_runs_and_recovers() {
    let rest = rest();
    let mut sim = ClothSim::from_json(&rig_text()).unwrap();
    assert_eq!(sim.particle_count(), rest.len());
    sim.set_config(ClothConfig::default());
    let flat = |z: f32| rest.iter().flat_map(|p| [p[0], p[1], p[2] + z]).collect::<Vec<f32>>();

    for _ in 0..120 {
        sim.push_pose(&flat(0.0), &[]);
        sim.step(1.0 / 60.0);
    }
    assert_eq!(sim.positions().len(), rest.len() * 3);
    let still = max_dev(&sim, &rest, 0.0);

    // run at 3 m/s with a 144 Hz caller, then stop
    let mut z = 0.0;
    for _ in 0..288 {
        z += 3.0 / 144.0;
        sim.push_pose(&flat(z), &[]);
        sim.step(1.0 / 144.0);
    }
    let running = max_dev(&sim, &rest, z);
    for _ in 0..180 {
        sim.push_pose(&flat(z), &[]);
        sim.step(1.0 / 60.0);
    }
    let after = max_dev(&sim, &rest, z);
    println!("max deviation: still {still:.3}  running {running:.3}  after stop {after:.3}  frames {}", sim.frame());
    assert!(sim.positions().iter().all(|v| v.is_finite()));
    assert!(still < 0.3 && after < 0.3, "cloth did not settle");
    assert!(running > 0.05, "cloth should trail while running");
}

#[test]
fn bad_input_is_an_error_not_a_panic() {
    assert!(ClothSim::from_json("{").is_err());
    let mut sim = ClothSim::from_json(&rig_text()).unwrap();
    assert!(sim.set_config_json("{\"gravity\": \"x\"}").is_err());
    assert!(sim.set_config_json("{\"gravity\": 3.0}").is_ok());
    // wrong particle count is ignored by the simulation
    sim.push_pose(&[0.0; 6], &[]);
    sim.step(0.1);
    assert!(sim.positions().is_empty());
    sim.step(f32::NAN);
}

#[test]
fn pin_matrix_matches_explicit_targets() {
    let rest = rest();
    let (mut a, mut b) = (ClothSim::from_json(&rig_text()).unwrap(), ClothSim::from_json(&rig_text()).unwrap());
    // translate 1 m along x and rotate 90 degrees around y
    let m = [0.0, 0.0, -1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0f32];
    let flat: Vec<f32> = rest.iter().flat_map(|p| [p[2] + 1.0, p[1], -p[0]]).collect();
    for _ in 0..90 {
        a.push_pose(&flat, &[]);
        b.push_pose_matrix(&m, &[]);
        a.step(1.0 / 60.0);
        b.step(1.0 / 60.0);
    }
    let d = a.positions().iter().zip(b.positions()).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max);
    assert!(!a.positions().is_empty());
    assert!(d < 1e-3, "matrix pose differs from explicit targets by {d}");
}
