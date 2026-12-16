//! Shadow play: an AI shadowing a fight it played itself must take every turn's decisions
//! exactly as it did (same state, same memory, same `say`s heard, same random draws).

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use leekwars_engine::catalog::Catalog;
use leekwars_fightlog::Action;
use leekwars_ls::AiSource;
use leekwars_scenario::shadow::{ShadowOptions, shadow};
use leekwars_scenario::{RunOptions, Scenario, catalog_from_json, run};

fn catalog() -> Catalog {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../leekwars-replay/tests/fixtures/game-data.json");
    catalog_from_json(&fs::read(path).unwrap()).unwrap()
}

/// Remembers (a global), listens, speaks and draws random numbers.
const AI: &str = r#"
global turns = 0;
turns++;
var e = getNearestEnemy();
if (getWeapon() == null) setWeapon(WEAPON_MAGNUM);
if (rand() < 0.5) moveToward(e, 2); else moveToward(e);
while (useWeapon(e) > 0) {}
useChip(CHIP_SPARK, e);
if (turns % 2 == 0) moveAwayFrom(e, 1);
say("t" + turns + " " + count(listen()));
"#;

fn source() -> AiSource {
    AiSource {
        files: BTreeMap::from([("ai.ls".to_owned(), AI.to_owned())]),
        entry: "ai.ls".to_owned(),
        version: 4,
        strict: false,
    }
}

fn leek(name: &str, farmer: i64) -> serde_json::Value {
    serde_json::json!({
        "name": name, "level": 301, "life": 3000, "tp": 20, "mp": 6,
        "strength": 600, "resistance": 200, "wisdom": 200, "frequency": 150,
        "weapons": [45], "chips": [18], "farmer": farmer,
        "ai": {"code": AI}
    })
}

fn check(
    scenario: serde_json::Value,
    playouts: Vec<i32>,
) -> leekwars_scenario::shadow::ShadowResult {
    let catalog = catalog();
    let s = Scenario::from_json(&scenario.to_string()).unwrap();
    let result = run(&s, &catalog, &RunOptions::default()).unwrap();
    let opts = ShadowOptions {
        ai: source(),
        plugins: None,
        jit: false,
        playouts,
        entities: None,
        positions: true,
    };
    // The AI works: the fight has moves and hits.
    let actions = &result.record.data.actions;
    assert!(actions.iter().any(|a| matches!(a, Action::Move { .. })));
    assert!(actions.iter().any(|a| matches!(a, Action::Damage { .. })));
    let shadowed = shadow(&result.record, &catalog, &opts);
    assert_eq!(shadowed.divergence, None);
    assert!(!shadowed.turns.is_empty());
    for t in &shadowed.turns {
        assert_eq!(t.ours, t.real, "turn {} entity {}", t.turn, t.entity);
        assert_eq!(
            t.ours_end, t.real_end,
            "turn {} entity {}",
            t.turn, t.entity
        );
        let start = t.start.as_ref().unwrap();
        assert!(start.cell.is_some() && start.life > 0);
    }
    // The leeks were hit between their turns, and the measure saw it coming.
    let hit: Vec<_> = shadowed
        .turns
        .iter()
        .filter(|t| t.taken_after.is_some_and(|x| x > 0))
        .collect();
    assert!(!hit.is_empty());
    assert!(hit.iter().any(|t| t.real_end.as_ref().unwrap().threats > 0));
    shadowed
}

#[test]
fn an_ai_shadowing_its_own_solo_fight_repeats_it() {
    let r = check(
        serde_json::json!({"seed": 7, "teams": [
            {"entities": [leek("A", 1)]}, {"entities": [leek("B", 2)]}
        ]}),
        vec![],
    );
    // Both sides are shadowed.
    let entities: std::collections::BTreeSet<i32> = r.turns.iter().map(|t| t.entity).collect();
    assert_eq!(entities.len(), 2);
    assert!(r.playouts.is_empty());
}

#[test]
fn an_ai_shadowing_its_own_team_fight_repeats_it() {
    check(
        serde_json::json!({"seed": 11, "teams": [
            {"entities": [leek("A", 1), leek("B", 1), leek("C", 1)]},
            {"entities": [leek("D", 2), leek("E", 2), leek("F", 2)]}
        ]}),
        vec![],
    );
}

#[test]
fn boss_fights_shadow_and_play_out() {
    let entities: Vec<serde_json::Value> = (0..4).map(|i| leek(&format!("L{i}"), 1)).collect();
    let r = check(
        serde_json::json!({"boss": "evil_pumpkin", "seed": 5, "teams": [{"entities": entities}]}),
        vec![1, 4],
    );
    assert_eq!(r.playouts.len(), 2);
    for p in &r.playouts {
        assert!((0..=2).contains(&p.winner));
        assert!(p.turns >= p.from_turn);
    }
}

#[test]
fn another_ai_decides_otherwise() {
    let catalog = catalog();
    let s = Scenario::from_json(
        &serde_json::json!({"seed": 7, "teams": [
            {"entities": [leek("A", 1)]}, {"entities": [leek("B", 2)]}
        ]})
        .to_string(),
    )
    .unwrap();
    let result = run(&s, &catalog, &RunOptions::default()).unwrap();
    let mut other = source();
    other.files.insert(
        "ai.ls".to_owned(),
        "var e = getNearestEnemy(); moveAwayFrom(e); say(\"bye\");".to_owned(),
    );
    let opts = ShadowOptions {
        ai: other,
        plugins: None,
        jit: false,
        playouts: vec![],
        entities: None,
        positions: true,
    };
    let shadowed = shadow(&result.record, &catalog, &opts);
    assert_eq!(shadowed.divergence, None);
    assert!(!shadowed.turns.is_empty());
    assert!(shadowed.turns.iter().all(|t| t.ours != t.real));
    // The real fight goes on as recorded: the shadow does not change it.
    assert_eq!(shadowed.real_winner, result.record.winner);
}
