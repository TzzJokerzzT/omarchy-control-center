//! Integration tests for the headless surface.
//!
//! These run the real binary with a scratch XDG state directory, so nothing is
//! written to the developer's home and no system state is modified. The inventory
//! and plan exports are read-only by construction.

use std::process::Command;

fn binary() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_omarchy-control-center"));
    let scratch = std::env::temp_dir().join(format!("occ-it-{}", std::process::id()));
    command
        .env("XDG_CONFIG_HOME", scratch.join("config"))
        .env("XDG_STATE_HOME", scratch.join("state"));
    command
}

#[test]
fn print_inventory_emits_parseable_json_with_an_adapter_for_every_integration() {
    let output = binary().arg("--print-inventory").output().expect("run");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let json: serde_json::Value = serde_json::from_slice(&output.stdout).expect("valid JSON");
    let adapters = json["adapters"].as_array().expect("adapters array");
    let ids: Vec<&str> = adapters
        .iter()
        .filter_map(|adapter| adapter["id"].as_str())
        .collect();
    assert!(
        ids.contains(&"pacman"),
        "pacman must be registered: {ids:?}"
    );
    assert!(ids.contains(&"aur"), "aur must be registered: {ids:?}");
    assert!(
        ids.contains(&"flatpak"),
        "flatpak must be registered: {ids:?}"
    );

    // Every component carries the provenance the interface displays.
    for component in json["components"].as_array().expect("components array") {
        assert!(component["id"]["adapter"].is_string());
        assert!(component["id"]["native_id"].is_string());
        assert!(component["detection"]["program"].is_string());
        assert!(component["confidence"].is_string());
    }
}

#[test]
fn print_updates_emits_parseable_json_that_never_fakes_an_empty_answer() {
    let output = binary().arg("--print-updates").output().expect("run");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let json: serde_json::Value = serde_json::from_slice(&output.stdout).expect("valid JSON");
    let reports = json["reports"].as_array().expect("reports array");
    json["failures"].as_array().expect("failures array");

    // Every source that answered names itself and states, in its own words, whatever it
    // could not determine. `pending` is not asserted: it depends on the host.
    for report in reports {
        assert!(
            report["adapter"].is_string(),
            "a report without an adapter cannot be attributed: {report}"
        );
        assert!(
            report["undetermined"].is_array(),
            "a report without an undetermined list could be read as a clean answer: {report}"
        );
    }
}

#[test]
fn printing_a_plan_for_an_unknown_component_fails_without_touching_anything() {
    let output = binary()
        .args(["--print-plan", "occ-package-that-does-not-exist"])
        .output()
        .expect("run");
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("not installed"),
        "unexpected stderr: {stderr}"
    );
    assert!(
        output.stdout.is_empty(),
        "no plan may be printed for a missing component"
    );
}

#[test]
fn read_only_refuses_to_build_a_plan() {
    let output = binary()
        .args(["--read-only", "--print-plan", "bash"])
        .output()
        .expect("run");
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("read-only"), "unexpected stderr: {stderr}");
}

#[test]
fn print_updates_honours_the_adapter_filter_it_advertises() {
    let output = binary()
        .args(["--print-updates", "--adapter", "cargo"])
        .output()
        .expect("run");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).expect("valid JSON");

    let reports = json["reports"].as_array().expect("reports array");
    assert!(!reports.is_empty(), "cargo is always registered");
    for report in reports {
        assert_eq!(
            report["adapter"].as_str(),
            Some("cargo"),
            "a filtered export must not report another source"
        );
    }
    assert_eq!(
        json["pending"], 0,
        "another source's pending count may not leak into a filtered answer"
    );
    assert_eq!(
        json["up_to_date"], false,
        "cargo never checks for updates, so a filtered answer cannot call it current"
    );
}

#[test]
fn print_updates_refuses_an_adapter_it_does_not_have() {
    let output = binary()
        .args(["--print-updates", "--adapter", "nope"])
        .output()
        .expect("run");
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("no integration with the id 'nope'"),
        "unexpected stderr: {stderr}"
    );
    assert!(
        output.stdout.is_empty(),
        "an unanswerable scope must not print an up-to-date answer"
    );
}

#[test]
fn conflicting_print_modes_are_refused_instead_of_silently_dropping_one() {
    let output = binary()
        .args(["--print-inventory", "--print-updates"])
        .output()
        .expect("run");
    assert!(!output.status.success());
    assert!(
        output.stdout.is_empty(),
        "neither export may print when the request is ambiguous"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("cannot be used with"),
        "unexpected stderr: {stderr}"
    );
}
