//! `run_with_plugins`: a fight whose AI runs from its plugin (native code compiled ahead of
//! time) gives the same result as with the interpreter: record, logs and operations.

#![cfg(not(target_arch = "wasm32"))]

use std::fs;
use std::path::Path;

use leekwars_engine::catalog::Catalog;
use leekwars_ls::AiPlugins;
use leekwars_scenario::{RunOptions, Scenario, catalog_from_json, run, run_with_plugins};
use serde_json::json;

fn catalog() -> Catalog {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../leekwars-replay/tests/fixtures/game-data.json");
    catalog_from_json(&fs::read(path).unwrap()).unwrap()
}

/// Walks to the nearest enemy and shoots; logs its operations.
const LEEK: &str = r#"
var e = getNearestEnemy();
setWeapon(WEAPON_PISTOL);
moveToward(e);
while (useWeapon(e) > 0) {}
debug("ops " + getOperations());
"#;

fn solo(seed: i32) -> Scenario {
    let leek = json!({"level": 100, "life": 1200, "tp": 10, "mp": 4, "strength": 150,
                      "weapons": [37], "ai": {"code": LEEK}});
    Scenario::from_json(
        &json!({
            "type": "solo",
            "seed": seed,
            "teams": [{"entities": [leek]}, {"entities": [leek]}]
        })
        .to_string(),
    )
    .unwrap()
}

#[test]
fn plugins_give_the_same_fight() {
    let catalog = catalog();
    let scenario = solo(7);
    let reference = run(&scenario, &catalog, &RunOptions { jit: false }).unwrap();

    let source = scenario.teams[0].entities[0]
        .ai
        .as_ref()
        .unwrap()
        .source()
        .unwrap();
    let dir = std::env::temp_dir().join(format!("leekwars-scenario-test-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(leekwars_ls::plugin_file_name(&source));
    leekwars_ls::compile_plugin(&source, &path).unwrap();
    // A plugin that cannot load: its AI does not play, so the fight shows the plugins are used
    let broken = dir.join("broken.plugin");
    fs::write(&broken, b"not a library").unwrap();
    let mut refused = AiPlugins::new();
    refused.insert(source.clone(), broken);
    let mut plugins = AiPlugins::new();
    plugins.insert(source, path);

    let options = RunOptions { jit: false };
    let got = run_with_plugins(&scenario, &catalog, &options, Some(&plugins));
    let without = run_with_plugins(&scenario, &catalog, &options, Some(&refused));
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(got.unwrap(), reference);
    assert_ne!(without.unwrap(), reference);
}
