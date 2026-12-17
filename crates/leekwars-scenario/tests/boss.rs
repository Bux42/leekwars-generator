//! Boss scenarios: every boss fight plays to its end with the mobs' native AIs, and its record
//! replays exactly through `leekwars-replay` (the engine's own consistency on fixed maps, mobs,
//! protections, awakenings and exasperations).

use std::fs;
use std::path::Path;

use leekwars_engine::catalog::Catalog;
use leekwars_scenario::{RunOptions, Scenario, catalog_from_json, replay_check, run};

fn catalog() -> Catalog {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../leekwars-replay/tests/fixtures/game-data.json");
    catalog_from_json(&fs::read(path).unwrap()).unwrap()
}

const SHOOTER: &str = r#"
var e = getNearestEnemy();
if (getWeapon() == null) setWeapon(WEAPON_MAGNUM);
moveToward(e);
while (useWeapon(e) > 0) {}
useChip(CHIP_SPARK, e);
say("t" + getTurn() + " " + count(listen()));
"#;

fn scenario(boss: &str, leeks: usize, seed: i32) -> Scenario {
    let entities: Vec<serde_json::Value> = (0..leeks)
        .map(|i| {
            serde_json::json!({
                "name": format!("L{i}"), "level": 301, "life": 3000, "tp": 20, "mp": 6,
                "strength": 600, "resistance": 200, "wisdom": 200, "frequency": 150,
                "weapons": [45], "chips": [18], "farmer": 1,
                "ai": {"code": SHOOTER}
            })
        })
        .collect();
    Scenario::from_json(
        &serde_json::json!({"boss": boss, "seed": seed, "teams": [{"entities": entities}]})
            .to_string(),
    )
    .unwrap()
}

#[test]
fn boss_fights_play_and_replay() {
    let catalog = catalog();
    for (boss, mobs) in [
        ("nasu_samurai", 8),
        ("fennel_king", 13),
        ("evil_pumpkin", 8),
        ("fennel_pumpkin", 21),
    ] {
        for seed in [1, 2] {
            let s = scenario(boss, 4, seed);
            let result = run(&s, &catalog, &RunOptions::default()).unwrap();
            assert_eq!(result.record.fight_type, leekwars_data::FightType::Boss);
            assert_eq!(result.record.data.leeks.len(), 4 + mobs, "{boss}");
            assert!(result.duration >= 2, "{boss}: {}", result.duration);
            let check = replay_check(&result.record, &catalog);
            assert!(check.ok, "{boss} seed {seed}: {:?}", check.divergence);
        }
    }
}

#[test]
fn mobs_speak_to_the_leeks() {
    // The pumpkin side's numbers reach the leeks' listen().
    let catalog = catalog();
    let result = run(
        &scenario("evil_pumpkin", 2, 3),
        &catalog,
        &RunOptions::default(),
    )
    .unwrap();
    let heard = result
        .record
        .data
        .actions
        .iter()
        .filter_map(|a| match a {
            leekwars_fightlog::Action::Say { message } if message.starts_with('t') => message
                .split(' ')
                .nth(1)
                .and_then(|n| n.parse::<u32>().ok()),
            _ => None,
        })
        .max()
        .unwrap_or(0);
    assert!(heard > 0, "the leeks heard nothing");
}

/// Four leeks that shackle the Evil Pumpkin's TP away every turn.
const LOCKER: &str = r#"
var pk = null;
for (var e in getEnemies()) { if (getName(e) == "evil_pumpkin") pk = e; }
if (pk != null) {
    moveToward(pk, 4);
    useChip(CHIP_TRANQUILIZER, pk);
    useChip(CHIP_SOPORIFIC, pk);
    useChip(CHIP_TRANQUILIZER, pk);
}
"#;

#[test]
fn a_mob_without_tp_leaves_the_check_to_the_next_one() {
    // The check is the mob's phrase (1 TP): a pumpkin shackled to 0 TP cannot check, and the
    // next mob of its side does (R:55766697). The sleeping mobs start dead, so every complete
    // block is checked by some mob before the next one completes.
    let catalog = catalog();
    let entities: Vec<serde_json::Value> = (0..4)
        .map(|i| {
            serde_json::json!({
                "name": format!("L{i}"), "level": 301, "life": 60000, "tp": 30, "mp": 8,
                "magic": 2000, "resistance": 400, "wisdom": 200, "frequency": 150,
                "chips": [94, 95], "farmer": 1, "ai": {"code": LOCKER}
            })
        })
        .collect();
    let mut locked_turns = 0;
    for seed in 1..=4 {
        let s = Scenario::from_json(
            &serde_json::json!({"boss": "evil_pumpkin", "seed": seed, "max_turns": 20,
                "teams": [{"entities": entities}]})
            .to_string(),
        )
        .unwrap();
        let result = run(&s, &catalog, &RunOptions::default()).unwrap();
        let leeks = &result.record.data.leeks;
        let name = |id: i32| {
            leeks
                .iter()
                .find(|e| e.id == id)
                .map_or("", |e| e.name.as_str())
        };
        // Mobs that could be awakened: the sleepers, then the dead.
        let mut dead: std::collections::BTreeSet<i32> =
            leeks.iter().filter(|e| e.life <= 0).map(|e| e.id).collect();
        let (mut numbers, mut checks, mut pending) = (0, 0, false);
        for a in &result.record.data.actions {
            match a {
                leekwars_fightlog::Action::EndTurn { entity, tp, .. }
                    if name(*entity) == "evil_pumpkin" && *tp <= 0 =>
                {
                    locked_turns += 1;
                }
                leekwars_fightlog::Action::PlayerDead { entity, .. }
                    if !name(*entity).starts_with('L') =>
                {
                    dead.insert(*entity);
                }
                leekwars_fightlog::Action::Resurrection { target, .. } => {
                    dead.remove(target);
                }
                leekwars_fightlog::Action::Say { message } => {
                    if leekwars_boss::cipher::decode(message).is_some() {
                        assert!(
                            !(pending && !dead.is_empty()),
                            "seed {seed}: a block was dropped unchecked with a mob to awaken"
                        );
                        numbers += 1;
                        pending = numbers % 3 == 0;
                    } else if message == leekwars_boss::cipher::PRIVET
                        || message == leekwars_boss::cipher::KOPILE
                    {
                        assert!(pending, "seed {seed}: a check without a block");
                        checks += 1;
                        pending = false;
                    }
                }
                _ => {}
            }
        }
        assert!(
            numbers >= 6 && checks >= 1,
            "seed {seed}: {numbers} numbers, {checks} checks"
        );
    }
    assert!(locked_turns > 0, "the pumpkin was never locked");
}
