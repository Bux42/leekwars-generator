//! Turrets: scenario entities of type `turret`, a team fight's turret as the site's server gives
//! it to the generator (characteristics, weapons and the team's AI). The same fights play
//! identically through the Java oracle (`cargo xtask oracle compare`).

use std::fs;
use std::path::Path;

use leekwars_engine::catalog::Catalog;
use leekwars_scenario::{
    Error, FightResult, RunOptions, Scenario, catalog_from_json, replay_check, run,
};
use serde_json::{Value, json};

fn catalog() -> Catalog {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../leekwars-replay/tests/fixtures/game-data.json");
    catalog_from_json(&fs::read(path).unwrap()).unwrap()
}

/// Shoots the enemy turret while it stands, then the nearest enemy; logs what it sees.
const LEEK: &str = r#"
var target = getEnemyTurret();
debug("allied " + getAlliedTurret() + " enemy " + target + " type " + getType(target));
if (target == null || isDead(target)) target = getNearestEnemy();
setWeapon(WEAPON_PISTOL);
moveToward(target);
while (useWeapon(target) > 0) {}
"#;

/// The team's turret AI: reports itself, shoots the nearest enemy, tries to move.
const TURRET: &str = r#"
debug("turret type " + getType() + " mp " + getMP());
setWeapon(WEAPON_PISTOL);
var e = getNearestEnemy();
while (useWeapon(e) > 0) {}
moveToward(e);
"#;

fn leek(life: i32) -> Value {
    json!({"level": 100, "life": life, "tp": 10, "mp": 4, "strength": 150, "weapons": [37],
           "ai": {"code": LEEK}})
}

fn turret(life: i32) -> Value {
    json!({"type": "turret", "level": 100, "life": life, "tp": 12, "mp": 0, "strength": 300,
           "cores": 20, "ram": 20, "weapons": [37], "ai": {"code": TURRET}})
}

fn team_fight(seed: i32, turret1_life: i32) -> Scenario {
    Scenario::from_json(
        &json!({
            "type": "team",
            "seed": seed,
            "teams": [
                {"entities": [leek(1200), leek(1200), turret(turret1_life)]},
                {"entities": [leek(1200), leek(1200), turret(2500)]}
            ]
        })
        .to_string(),
    )
    .unwrap()
}

fn play(scenario: &Scenario) -> FightResult {
    run(scenario, &catalog(), &RunOptions::default()).unwrap()
}

fn logs(result: &FightResult, fid: usize) -> Vec<String> {
    result
        .ai_logs
        .get(&fid.to_string())
        .into_iter()
        .flatten()
        .filter_map(|l| l.get(2).and_then(Value::as_str).map(str::to_owned))
        .collect()
}

#[test]
fn turrets_are_static_entities_playing_the_team_ai() {
    let result = play(&team_fight(1, 2500));
    let record = serde_json::to_value(&result.record).unwrap();
    // Fids: leeks 0, 1, turret 2; leeks 3, 4, turret 5.
    let turrets: Vec<&Value> = record["data"]["leeks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["type"] == 2)
        .collect();
    assert_eq!(turrets.len(), 2);
    for t in &turrets {
        assert_eq!(
            (t["name"].as_str(), t["farmer"].as_i64()),
            (Some("turret"), Some(-1))
        );
    }
    // The STATIC state (effect 59, value 11) from the fight start, before `START_FIGHT`.
    let actions = record["data"]["actions"].as_array().unwrap();
    assert_eq!(actions[0], json!([302, 0, 0, 2, 2, 59, 11, -1, 16]));
    assert_eq!(actions[1], json!([302, 0, 1, 5, 5, 59, 11, -1, 16]));
    // Its AI runs: ENTITY_TURRET, no movement points.
    assert!(
        logs(&result, 2).iter().any(|l| l == "turret type 3 mp 0"),
        "{:?}",
        logs(&result, 2)
    );
    // The leeks see their turret and the enemy's.
    assert!(
        logs(&result, 0)[0].starts_with("allied 2 enemy 5 type 3"),
        "{:?}",
        logs(&result, 0)
    );
    assert!(
        logs(&result, 3)[0].starts_with("allied 5 enemy 2 type 3"),
        "{:?}",
        logs(&result, 3)
    );
    // Turrets are on neither side of the record, as on the site.
    for side in ["leeks1", "leeks2"] {
        assert_eq!(record[side].as_array().unwrap().len(), 2, "{side}");
    }
    assert!(replay_check(&result.record, &catalog()).ok);
}

#[test]
fn a_team_whose_turret_dies_loses() {
    // A turret too weak to last: its team loses with its leeks alive.
    let mut lost = 0;
    for seed in 1..=6 {
        let result = play(&team_fight(seed, 200));
        let record = serde_json::to_value(&result.record).unwrap();
        let turret_dead = record["data"]["dead"]["3"] == json!(true);
        if turret_dead && result.winner == 1 {
            let leeks_alive = ["1", "2"]
                .iter()
                .any(|id| record["data"]["dead"][id] == json!(false));
            assert!(
                leeks_alive,
                "seed {seed}: a leek of the beaten team still stands"
            );
            lost += 1;
        }
        assert!(replay_check(&result.record, &catalog()).ok, "seed {seed}");
    }
    assert!(lost > 0);
}

#[test]
fn turret_codes_and_bad_turrets() {
    // By code: ENTITY_TURRET.
    let mut scenario = team_fight(2, 2500);
    scenario.teams[0].entities[2].kind = Some(leekwars_scenario::Code::Number(3));
    let result = play(&scenario);
    assert!(logs(&result, 2).iter().any(|l| l == "turret type 3 mp 0"));

    let bad = |entity: Value, extra: Value| {
        let mut request = json!({"teams": [{"entities": [{}, entity]}, {"entities": [{}]}]});
        for (k, v) in extra.as_object().unwrap() {
            request[k] = v.clone();
        }
        let scenario = Scenario::from_json(&request.to_string()).unwrap();
        match run(&scenario, &catalog(), &RunOptions::default()) {
            Err(Error::BadRequest(e)) => e,
            other => panic!("{request}: {other:?}"),
        }
    };
    assert!(bad(json!({"type": "turret", "chest": "wood"}), json!({})).contains("chest"));
    let boss = bad(
        json!({"type": "turret"}),
        json!({"boss": "nasu_samurai", "teams": [{"entities": [{}, {"type": "turret"}]}]}),
    );
    assert!(boss.contains("turret"), "{boss}");
}
