//! Chests: scenario entities of type `chest` (characteristics, AI, placement, rewards), checked
//! against real chest fights (`fixtures/chests/`: anonymised `fight/get` records with chests,
//! replayed exactly by the engine).

use std::fs;
use std::path::Path;

use leekwars_engine::catalog::Catalog;
use leekwars_engine::grid::Grid;
use leekwars_fightlog::{Action, EffectType, FightRecord};
use leekwars_scenario::{Error, RunOptions, Scenario, catalog_from_json, replay_check, run};
use serde_json::{Value, json};

fn catalog() -> Catalog {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../leekwars-replay/tests/fixtures/game-data.json");
    catalog_from_json(&fs::read(path).unwrap()).unwrap()
}

/// Real fights with chests: a wood chest killed in a garden solo fight, two iron chests killed
/// by the same leek (the power stacks), an iron chest killed by a bulb in a challenge (no
/// loot), a diamond chest that kills a leek of a 4v4 farmer fight.
const REAL: &[(&str, &str)] = &[
    ("wood", include_str!("fixtures/chests/chest-wood.json")),
    (
        "iron, twice",
        include_str!("fixtures/chests/chest-iron-twice.json"),
    ),
    (
        "challenge",
        include_str!("fixtures/chests/chest-challenge.json"),
    ),
    (
        "diamond",
        include_str!("fixtures/chests/chest-diamond-farmer.json"),
    ),
];

fn real(name: &str) -> FightRecord {
    let json = REAL.iter().find(|(n, _)| *n == name).unwrap().1;
    FightRecord::from_json(json.as_bytes()).unwrap()
}

#[test]
fn real_chest_fights_replay_exactly() {
    let catalog = catalog();
    for (name, json) in REAL {
        let record = FightRecord::from_json(json.as_bytes()).unwrap();
        let check = replay_check(&record, &catalog);
        assert!(check.ok, "{name}: {:?}", check.divergence);
    }
}

/// Replays every fight of a JSON-lines file of `fight/get` records (`LEEKWARS_CHEST_FIGHTS`,
/// e.g. the chest research's `combined.jsonl`); skipped without it.
#[test]
#[ignore = "needs LEEKWARS_CHEST_FIGHTS"]
fn chest_fights_of_a_file_replay_exactly() {
    let Some(path) = std::env::var_os("LEEKWARS_CHEST_FIGHTS") else {
        return;
    };
    let catalog = catalog();
    let text = fs::read_to_string(path).unwrap();
    let mut seen = std::collections::BTreeSet::new();
    let (mut ok, mut failed) = (0, Vec::new());
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let mut value: Value = serde_json::from_str(line).unwrap();
        if let Some(fight) = value.get_mut("fight") {
            value = fight.take();
        }
        let record = FightRecord::from_json(value.to_string().as_bytes()).unwrap();
        if !seen.insert(record.id) {
            continue;
        }
        let check = replay_check(&record, &catalog);
        if check.ok {
            ok += 1;
        } else {
            failed.push(format!(
                "{} ({:?}): {:?}",
                record.id, record.fight_type, check.divergence
            ));
        }
    }
    eprintln!("{ok} fights replayed exactly, {} diverged", failed.len());
    for f in &failed {
        eprintln!("{f}");
    }
    assert!(failed.is_empty());
}

/// A chest's entry in a record, as JSON (common fields only).
fn chest_entry(record: &FightRecord) -> Vec<Value> {
    record
        .data
        .leeks
        .iter()
        .filter(|e| e.kind == 3)
        .map(|e| {
            let v = serde_json::to_value(e).unwrap();
            let keys = [
                "type",
                "name",
                "farmer",
                "level",
                "skin",
                "summon",
                "life",
                "strength",
                "wisdom",
                "agility",
                "resistance",
                "science",
                "magic",
                "frequency",
                "cores",
                "ram",
                "tp",
                "mp",
            ];
            keys.iter()
                .map(|k| ((*k).to_owned(), v[*k].clone()))
                .collect::<serde_json::Map<_, _>>()
                .into()
        })
        .collect()
}

fn solo_with_chest(kind: &str, seed: i32, context: &str, hunter: Option<&str>) -> Scenario {
    let hunter_ai = hunter.map(|code| json!({ "code": code }));
    Scenario::from_json(
        &json!({
            "type": "solo",
            "context": context,
            "seed": seed,
            "max_turns": 64,
            "teams": [
                {"entities": [{"name": "Hunter", "level": 301, "life": 6000, "tp": 20, "mp": 8,
                               "strength": 1500, "frequency": 200, "cores": 20, "ram": 20,
                               "weapons": [37], "ai": hunter_ai}]},
                {"entities": [{"name": "Idle", "level": 301, "life": 6000}]},
                {"entities": [{"type": "chest", "chest": kind, "loot": {"1": 2}}]}
            ]
        })
        .to_string(),
    )
    .unwrap()
}

/// Walks to the chest and shoots it with the pistol.
const HUNT: &str = r#"
var chest = null;
for (var e in getAliveEnemies()) if (getType(e) == ENTITY_CHEST) chest = e;
if (chest !== null) {
    setWeapon(WEAPON_PISTOL);
    moveToward(chest);
    while (useWeapon(chest) > 0) {}
}
"#;

#[test]
fn chests_have_the_characteristics_of_real_records() {
    let catalog = catalog();
    for (kind, fight) in [
        ("wood", "wood"),
        ("iron", "iron, twice"),
        ("diamond", "diamond"),
    ] {
        let expected = chest_entry(&real(fight));
        let result = run(
            &solo_with_chest(kind, 1, "garden", None),
            &catalog,
            &RunOptions::default(),
        )
        .unwrap();
        let ours = chest_entry(&result.record);
        assert_eq!(ours.len(), 1, "{kind}");
        assert!(
            expected.contains(&ours[0]),
            "{kind}: {:?} not in {expected:?}",
            ours[0]
        );
        // Chests are on neither side of the record.
        let sides = [&result.record.leeks1, &result.record.leeks2];
        assert_eq!(sides.map(|s| s.len()), [1, 1], "{kind}");
    }
}

#[test]
fn chests_stand_as_far_from_both_sides() {
    let catalog = catalog();
    let grid = Grid::standard();
    for seed in 1..=20 {
        let result = run(
            &solo_with_chest("iron", seed, "garden", None),
            &catalog,
            &RunOptions::default(),
        )
        .unwrap();
        let cell = |id: i32| {
            let e = result
                .record
                .data
                .leeks
                .iter()
                .find(|e| e.id == id)
                .unwrap();
            grid.cell(e.cell.unwrap() as i32).unwrap()
        };
        let chest = result.fight_ids["3"] as i32;
        let (a, b) = (
            grid.distance(cell(0), cell(chest)),
            grid.distance(cell(1), cell(chest)),
        );
        assert!(a.abs_diff(b) < 2, "seed {seed}: {a} / {b}");
        // At full life a chest only waits.
        assert!(
            !result
                .record
                .data
                .actions
                .iter()
                .any(|a| matches!(a, Action::UseChip { .. })),
            "seed {seed}"
        );
    }
}

/// The chest's chip uses (template ids), in order.
fn chest_chips(actions: &[Action], chest: i32) -> Vec<i32> {
    let mut current = -1;
    let mut chips = Vec::new();
    for a in actions {
        match a {
            Action::EntityTurn { entity } => current = *entity,
            Action::UseChip { chip, .. } if current == chest => chips.push(*chip),
            _ => {}
        }
    }
    chips
}

#[test]
fn a_hurt_chest_fights_back_and_its_killer_gains_power_and_loot() {
    let catalog = catalog();
    for (kind, power) in [("wood", 10), ("iron", 50)] {
        let (mut killed, mut rocks) = (0, 0);
        for seed in 1..=6 {
            let result = run(
                &solo_with_chest(kind, seed, "garden", Some(HUNT)),
                &catalog,
                &RunOptions::default(),
            )
            .unwrap();
            let actions = &result.record.data.actions;
            let chest = result.fight_ids["3"] as i32;
            // Hurt, it heals itself and throws rocks at whoever stands 2 to 6 cells away
            // (templates: cure 2, remission 47, rock 13).
            let chips = chest_chips(actions, chest);
            let heal = if kind == "wood" { 2 } else { 47 };
            assert!(chips.contains(&heal), "{kind} seed {seed}: {chips:?}");
            rocks += chips.iter().filter(|&&c| c == 13).count();
            let Some(death) = actions.iter().position(
                |a| matches!(a, Action::PlayerDead { entity, killer: Some(0) } if *entity == chest),
            ) else {
                continue;
            };
            killed += 1;
            // The killer opens it (garden) and gains permanent irreducible power.
            let after = &actions[death + 1..];
            assert!(after.iter().any(|a| matches!(a,
                Action::OpenChest { entity: 0, chest: c, loot } if *c == chest && *loot == json!({"1": 2}))));
            assert!(after.iter().any(|a| matches!(a,
                Action::AddEffect { item: 0, caster: 0, target: 0, kind: EffectType::RawBuffPower,
                    value, turns: -1, modifiers: Some(16), .. } if *value == power)));
            let check = replay_check(&result.record, &catalog);
            assert!(check.ok, "{kind} seed {seed}: {:?}", check.divergence);
        }
        assert!(killed > 0, "{kind}: never killed");
        assert!(rocks > 0, "{kind}: no rock thrown");
    }
}

#[test]
fn no_loot_in_challenges() {
    let catalog = catalog();
    let mut killed = 0;
    for seed in 1..=6 {
        let result = run(
            &solo_with_chest("wood", seed, "challenge", Some(HUNT)),
            &catalog,
            &RunOptions::default(),
        )
        .unwrap();
        let actions = &result.record.data.actions;
        if actions
            .iter()
            .any(|a| matches!(a, Action::PlayerDead { entity: 2, .. }))
        {
            killed += 1;
        }
        assert!(
            !actions
                .iter()
                .any(|a| matches!(a, Action::OpenChest { .. })),
            "seed {seed}"
        );
    }
    assert!(killed > 0);
}

#[test]
fn chests_are_not_players() {
    // Nobody attacks the idle leek: the fight ends at the turn limit with both leeks alive,
    // whatever became of the chest: a draw.
    let catalog = catalog();
    let result = run(
        &solo_with_chest("wood", 3, "garden", Some(HUNT)),
        &catalog,
        &RunOptions::default(),
    )
    .unwrap();
    assert_eq!(result.winner, -1);
    // A side whose leeks are all dead loses even with a chest alive: the idle leek alone
    // against the hunter, who shoots it.
    let mut scenario = solo_with_chest(
        "diamond",
        3,
        "garden",
        Some(
            "var e = getNearestEnemy(); for (var x in getAliveEnemies()) if (getType(x) == ENTITY_LEEK) e = x; \
         setWeapon(WEAPON_PISTOL); moveToward(e); while (useWeapon(e) > 0) {}",
        ),
    );
    scenario.teams[1].entities[0].life = 300;
    let result = run(&scenario, &catalog, &RunOptions::default()).unwrap();
    assert_eq!(result.winner, 0);
}

#[test]
fn bad_chests_are_refused() {
    let catalog = catalog();
    let bad = |entity: Value| {
        let scenario = Scenario::from_json(
            &json!({"teams": [{"entities": [{}]}, {"entities": [{}]}, {"entities": [entity]}]})
                .to_string(),
        )
        .unwrap();
        match run(&scenario, &catalog, &RunOptions::default()) {
            Err(Error::BadRequest(e)) => e,
            other => panic!("{entity}: {other:?}"),
        }
    };
    assert!(bad(json!({"type": "chest"})).contains("kind"));
    assert!(bad(json!({"type": "chest", "chest": "gold"})).contains("gold"));
    assert!(bad(json!({"type": "mob"})).contains("not supported"));
    assert!(bad(json!({"chest": "wood"})).contains("type"));
    // By code: ENTITY_CHEST and CHEST_DIAMOND.
    let scenario = Scenario::from_json(
        &json!({"teams": [{"entities": [{}]}, {"entities": [{}]},
                          {"entities": [{"type": 4, "chest": 3}]}]})
        .to_string(),
    )
    .unwrap();
    let result = run(&scenario, &catalog, &RunOptions::default()).unwrap();
    let chest = &result
        .record
        .data
        .leeks
        .iter()
        .find(|e| e.kind == 3)
        .unwrap();
    assert_eq!((chest.name.as_str(), chest.life), ("diamond_chest", 20000));
}
