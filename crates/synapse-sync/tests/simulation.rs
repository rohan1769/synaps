//! Multi-device simulation: random user actions, sync steps, crashes and remote faults, then the
//! invariants (convergence, idempotence, termination, no lost edit). On failure, the seed is
//! printed; replay it with `synapse sync-sim --seed <n>`.

use synapse_sync::testkit::sim::{SimConfig, run};

fn sweep(cfg: &SimConfig, seeds: std::ops::Range<u64>) {
    let mut conflicts = 0;
    let mut merges = 0;
    let mut crashes = 0;
    for seed in seeds {
        match run(seed, cfg) {
            Ok(s) => {
                conflicts += s.conflicts;
                merges += s.merges;
                crashes += s.crashes;
            }
            Err(f) => panic!("{f}"),
        }
    }
    // the sweep must actually exercise the interesting paths
    assert!(conflicts > 0, "no conflicts happened; the simulation is too tame");
    assert!(merges > 0, "no automatic merges happened");
    if cfg.crashes {
        assert!(crashes > 0, "no crashes happened");
    }
}

#[test]
fn drive_semantics_with_faults_and_crashes() {
    sweep(&SimConfig::default(), 0..300);
}

#[test]
fn cas_provider_with_faults_and_crashes() {
    sweep(&SimConfig { remote_cas: true, ..SimConfig::default() }, 1_000..1_100);
}

#[test]
fn two_case_insensitive_devices() {
    sweep(&SimConfig { devices: 2, case_insensitive: vec![0, 1], ..SimConfig::default() }, 2_000..2_100);
}

#[test]
fn calm_network_long_runs() {
    sweep(&SimConfig { steps: 1_000, faults: false, crashes: false, ..SimConfig::default() }, 3_000..3_030);
}

#[test]
fn same_seed_same_run() {
    let cfg = SimConfig::default();
    for seed in [7, 42, 1234] {
        let a = run(seed, &cfg).unwrap_or_else(|f| panic!("{f}"));
        let b = run(seed, &cfg).unwrap_or_else(|f| panic!("{f}"));
        assert_eq!(a, b, "seed {seed} is not deterministic");
    }
}
