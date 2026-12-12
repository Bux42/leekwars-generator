//! Golden results shared with the bindings' tests (`leekwars-capi`, `leekwars-py`,
//! `leekwars-wasm`): each binding must produce exactly these bytes. `UPDATE_GOLDEN=1`
//! rewrites them after a deliberate engine change.
//!
//! - `fixtures/duel.json`: a short fight (summon, chips, weapon, logs, marks, registers);
//!   `duel.result.json` is its result.
//! - `fixtures/verdant.json`: the public AI verdant against itself, its files read from
//!   `$LEEKWARS_VERDANT` (default `../leekwars-verdant` next to the repository; skipped when
//!   absent); `verdant.result.sha256` is the SHA-256 of its result and `verdant.files.sha256`
//!   the fingerprint of the files it was computed with (see [`files_hash`]). verdant evolves:
//!   when its files no longer match the fingerprint, the check is skipped with a message
//!   (`UPDATE_GOLDEN=1` records the new version).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use leekwars_engine::catalog::Catalog;
use leekwars_fightlog::FightRecord;
use leekwars_scenario::{
    Error, RunOptions, Scenario, catalog_from_json, replay_check, run, run_json, to_json,
};
use sha2::{Digest, Sha256};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn catalog() -> Catalog {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../leekwars-replay/tests/fixtures/game-data.json");
    catalog_from_json(&fs::read(path).unwrap()).unwrap()
}

fn update() -> bool {
    std::env::var_os("UPDATE_GOLDEN").is_some()
}

/// Fingerprint of an AI's files: SHA-256 over each `.ls` file in name order, as
/// `name NUL content NUL` (the bindings' tests compute the same).
fn files_hash(files: &BTreeMap<String, String>) -> String {
    let mut h = Sha256::new();
    for (name, content) in files {
        h.update(name.as_bytes());
        h.update([0]);
        h.update(content.as_bytes());
        h.update([0]);
    }
    format!("{:x}\n", h.finalize())
}

/// The verdant scenario with its files and their fingerprint, when the AI is available.
fn verdant() -> Option<(Scenario, String)> {
    let dir = std::env::var_os("LEEKWARS_VERDANT")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../leekwars-verdant")
        });
    let mut files = BTreeMap::new();
    for entry in fs::read_dir(dir).ok()?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".ls") {
            files.insert(name, fs::read_to_string(entry.path()).ok()?);
        }
    }
    let mut scenario =
        Scenario::from_json(&fs::read_to_string(fixture("verdant.json")).unwrap()).unwrap();
    for team in &mut scenario.teams {
        for e in &mut team.entities {
            if let Some(ai) = &mut e.ai {
                ai.files = files.clone();
            }
        }
    }
    Some((scenario, files_hash(&files)))
}

#[test]
fn duel_matches_its_golden_result() {
    let catalog = catalog();
    let scenario = fs::read_to_string(fixture("duel.json")).unwrap();
    let result = run_json(&scenario, &catalog, &RunOptions::default()).unwrap();
    let text = to_json(&result);
    if update() {
        fs::write(fixture("duel.result.json"), &text).unwrap();
    }
    assert_eq!(
        text,
        fs::read_to_string(fixture("duel.result.json")).unwrap()
    );

    // A summon, logs and registers are covered.
    assert!(result.record.data.leeks.iter().any(|e| e.summon));
    assert!(!result.ai_logs.is_empty());
    assert!(result.registers.contains_key("22"));
    // The record round-trips and replays.
    let record = FightRecord::from_json(to_json(&result.record).as_bytes()).unwrap();
    assert_eq!(record, result.record);
    let check = replay_check(&record, &catalog);
    assert!(check.ok, "{check:?}");
    // The JIT plays the same fight.
    let jit = run_json(&scenario, &catalog, &RunOptions { jit: true }).unwrap();
    assert_eq!(to_json(&jit), text);
}

#[test]
fn verdant_matches_its_golden_hash() {
    let Some((scenario, files)) = verdant() else {
        eprintln!("skipped: verdant not found");
        return;
    };
    let recorded = fs::read_to_string(fixture("verdant.files.sha256")).unwrap_or_default();
    if files != recorded && !update() {
        eprintln!(
            "skipped: verdant's files changed since the golden was recorded \
             (fingerprint {} instead of {}); UPDATE_GOLDEN=1 records the new version",
            files.trim(),
            recorded.trim()
        );
        return;
    }
    let catalog = catalog();
    let result = run(&scenario, &catalog, &RunOptions::default()).unwrap();
    let hash = format!("{:x}\n", Sha256::digest(to_json(&result)));
    if update() {
        fs::write(fixture("verdant.result.sha256"), &hash).unwrap();
        fs::write(fixture("verdant.files.sha256"), &files).unwrap();
    }
    assert_eq!(
        hash,
        fs::read_to_string(fixture("verdant.result.sha256")).unwrap()
    );
    assert!(result.turn_ops.len() > 10);
    let check = replay_check(&result.record, &catalog);
    assert!(check.ok, "{check:?}");
}

#[test]
fn bad_requests_are_reported() {
    let catalog = catalog();
    let bad = |text: &str| match run_json(text, &catalog, &RunOptions::default()) {
        Err(Error::BadRequest(m)) => m,
        other => panic!("{text}: {other:?}"),
    };
    let team = r#"{"entities": [{}]}"#;
    assert!(bad("{").contains("scenario"));
    assert!(bad(r#"{"teams": []}"#).contains("teams"));
    assert!(bad(&format!(r#"{{"typo": 1, "teams": [{team}]}}"#)).contains("typo"));
    assert!(bad(&format!(r#"{{"type": "duel", "teams": [{team}]}}"#)).contains("duel"));
    assert!(bad(&format!(r#"{{"map": {{"id": 1}}, "teams": [{team}]}}"#)).contains("map"));
    assert!(
        bad(r#"{"teams": [{"entities": [{"ai": {"entry": "x.leek", "files": {"b.leek": ""}}}]}]}"#)
            .contains("x.leek")
    );
    assert!(
        bad(r#"{"teams": [{"entities": [{"farmer": 1, "ai": {"code": "1"}}, {"farmer": 1, "ai": {"code": "2"}}]}]}"#)
            .contains("two different files")
    );
    assert!(replay_check_bad(&catalog).contains("record"));
}

fn replay_check_bad(catalog: &Catalog) -> String {
    match leekwars_scenario::replay_check_json("{}", catalog) {
        Err(Error::BadRequest(m)) => m,
        other => panic!("{other:?}"),
    }
}
