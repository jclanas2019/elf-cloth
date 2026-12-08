//! cargo run -p cloth_core --release --example bench
use cloth_core::{ClothConfig, ClothSim, STEP_DT};
use std::time::Instant;

fn main() {
    let txt = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../frontend/assets/skirt_rig.json")).unwrap();
    let v: serde_json::Value = serde_json::from_str(&txt).unwrap();
    let rest: Vec<[f32; 3]> = serde_json::from_value(v["restPositions"].clone()).unwrap();
    let caps0 = [0.08f32, 0.86, 0.03, 0.099, 0.541, 0.085, 0.075, -0.08, 0.86, 0.03, -0.099, 0.541, 0.085, 0.075,
                 0.099, 0.541, 0.085, 0.105, 0.135, 0.018, 0.055, -0.099, 0.541, 0.085, -0.105, 0.135, 0.018, 0.055];

    // 1) Bevy app with no cloth: scheduling overhead only
    let mut empty = ClothSim::from_json(&txt).unwrap();
    let t = Instant::now();
    for _ in 0..3000 { empty.step(STEP_DT); }
    let bevy_only = t.elapsed().as_secs_f64() / 3000.0;

    // variants: which part costs what
    for (name, use_caps, swing_on, moving) in [("cloth only, still", false, false, false), ("cloth, moving, no capsules", false, false, true),
                                                ("cloth + capsules, rigid legs", true, false, true)] {
        let mut sim = ClothSim::from_json(&txt).unwrap();
        let mut tot = 0.0; let mut n = 0;
        for f in 0..1800 {
            let t = f as f32 * STEP_DT;
            let a = if moving { t * 1.3 } else { 0.0 };
            let off = [2.4 * a.cos() - 2.4, 0.0, 2.4 * a.sin()];
            let targets: Vec<f32> = rest.iter().flat_map(|p| [p[0] + off[0], p[1], p[2] + off[2]]).collect();
            let mut caps = caps0;
            for k in 0..4 { caps[k*7] += off[0]; caps[k*7+3] += off[0]; caps[k*7+2] += off[2]; caps[k*7+5] += off[2] + if swing_on { 0.1 } else { 0.0 }; }
            sim.push_pose(&targets, if use_caps { &caps[..] } else { &[] });
            let t0 = Instant::now(); sim.step(STEP_DT);
            if f > 60 { tot += t0.elapsed().as_secs_f64(); n += 1; }
        }
        println!("{name:30}: {:7.1} us / step", tot / n as f64 * 1e6);
    }

    // 2) full cloth: running in a circle with swinging legs
    let mut sim = ClothSim::from_json(&txt).unwrap();
    sim.set_config(ClothConfig::default());
    let mut samples = Vec::new();
    for f in 0..3600 {
        let t = f as f32 * STEP_DT;
        let a = t * 1.3;
        let (s, c) = a.sin_cos();
        let off = [2.4 * c - 2.4, 0.0, 2.4 * s];
        let targets: Vec<f32> = rest.iter().flat_map(|p| [p[0] + off[0], p[1], p[2] + off[2]]).collect();
        let swing = (t * 9.0).sin() * 0.25;
        let mut caps = caps0;
        for k in 0..4 { caps[k * 7] += off[0]; caps[k * 7 + 2] += off[2]; caps[k * 7 + 5] += off[2] + if k % 2 == 0 { swing } else { -swing }; caps[k * 7 + 3] += off[0]; }
        sim.push_pose(&targets, &caps);
        let t0 = Instant::now();
        sim.step(STEP_DT);
        if f > 60 { samples.push(t0.elapsed().as_secs_f64()); }
    }
    samples.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mean = samples.iter().sum::<f64>() / samples.len() as f64;
    let p99 = samples[samples.len() * 99 / 100];
    println!("bevy only (no cloth)  : {:7.1} us / step", bevy_only * 1e6);
    println!("cloth + 4 capsules    : {:7.1} us / step (mean)   p99 {:7.1} us", mean * 1e6, p99 * 1e6);
    println!("budget used at 60 Hz  : {:5.2} % of one core", mean / STEP_DT as f64 * 100.0);
    println!("frames: {}", sim.frame());
}
