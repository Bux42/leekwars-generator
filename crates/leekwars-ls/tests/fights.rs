//! Whole fights with LeekScript AIs (the oracle comparison is `cargo xtask oracle compare`).

use std::collections::BTreeMap;

use leekwars_controller::api::{EntityInfo, FightInfo, TeamInfo};
use leekwars_data::{EntityType, FightContext, FightType};
use leekwars_engine::catalog::Catalog;
use leekwars_engine::fight::Fight;
use leekwars_engine::map::EntityId;
use leekwars_engine::setup::{EntitySpec, FightSpec};
use leekwars_engine::stat::{FightStat, StatVec};
use leekwars_engine::step::Action as StepAction;
use leekwars_fightlog::Action;
use leekwars_ls::{
    AiSource, EntitySetup, FightOutput, FightSetup, NativeAis, RunKind, run_fight,
    run_fight_profiled, run_fight_with_natives,
};

/// Weapons, chips and summon templates of the 2026-12-06 snapshot (the replay fixture).
const GAME_DATA: &[u8] = include_bytes!("../../leekwars-replay/tests/fixtures/game-data.json");

fn catalog() -> Catalog {
    Catalog::new(&leekwars_data::GameData::from_json(GAME_DATA).unwrap())
}

fn ai(files: &[(&str, &str)]) -> AiSource {
    AiSource {
        files: files
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect::<BTreeMap<_, _>>(),
        entry: files[0].0.to_owned(),
        version: 4,
        strict: false,
    }
}

fn leek(team: usize, id: i64, chips: Vec<i32>) -> EntitySpec {
    let mut base = StatVec::ZERO;
    base[FightStat::Life] = 1500;
    base[FightStat::Tp] = 12;
    base[FightStat::Mp] = 4;
    base[FightStat::Strength] = 200;
    base[FightStat::Frequency] = 100 + id as i32;
    base[FightStat::Cores] = 4;
    base[FightStat::Ram] = 10;
    EntitySpec {
        real_id: id,
        kind: EntityType::Leek,
        team,
        level: 100,
        name: format!("L{id}"),
        farmer: id,
        base,
        weapons: vec![37],
        chips,
        dead: false,
        loot: None,
        cell: None,
    }
}

fn fight(catalog: &Catalog, ais: [Option<AiSource>; 2], chips: [Vec<i32>; 2]) -> FightOutput {
    run_fight(&setup(catalog, ais, chips))
}

fn setup(catalog: &Catalog, ais: [Option<AiSource>; 2], chips: [Vec<i32>; 2]) -> FightSetup<'_> {
    let [a, b] = ais;
    let [ca, cb] = chips;
    FightSetup {
        spec: FightSpec {
            catalog,
            seed: 1234,
            fight_type: FightType::Solo,
            context: FightContext::Garden,
            entities: vec![leek(0, 1, ca), leek(1, 2, cb)],
            redraw_start_order: false,
            fixed_map: None,
        },
        info: FightInfo {
            teams: vec![TeamInfo::default(), TeamInfo::default()],
            entities: vec![EntityInfo::default(), EntityInfo::default()],
            winner: -1,
            loadouts: true,
            ..FightInfo::default()
        },
        entities: vec![
            EntitySetup {
                ai: a,
                ai_owner: 1,
                registers: None,
                leek_id: 1,
            },
            EntitySetup {
                ai: b,
                ai_owner: 2,
                registers: Some(vec![("k".into(), "v".into())]),
                leek_id: 2,
            },
        ],
        max_turns: 20,
        draw_check_life: false,
        jit: false,
    }
}

/// A native shooter: equips the pistol, walks toward the enemy, shoots; summons a bulb that
/// shoots nothing.
struct NativeShooter {
    side: usize,
    turns: Vec<EntityId>,
}

impl NativeAis for NativeShooter {
    fn plays(&self, entity: EntityId) -> bool {
        usize::from(entity.0) == self.side
    }

    fn play_turn(&mut self, fight: &mut Fight<'_>, me: EntityId) -> i64 {
        self.turns.push(me);
        if fight.entity(me).summon {
            return 1;
        }
        let enemy = EntityId(1 - me.0);
        let mut quiet = leekwars_engine::turn::Passive;
        if fight.entity(me).weapon.is_none() {
            fight.apply(me, &StepAction::SetWeapon { weapon: 37 }, &mut quiet);
        }
        let mut actions = Vec::new();
        fight.legal_actions(me, &mut actions);
        if let Some(cell) = actions.iter().find_map(|a| match a {
            StepAction::UseChip { chip: 73, cell } => Some(*cell),
            _ => None,
        }) {
            fight.apply(me, &StepAction::UseChip { chip: 73, cell }, &mut quiet);
        }
        for _ in 0..10 {
            let Some(target) = fight.entity(enemy).cell else {
                break;
            };
            if !fight
                .apply(me, &StepAction::UseWeapon { cell: target }, &mut quiet)
                .is_done()
            {
                break;
            }
        }
        if let (Some(from), Some(target)) = (fight.entity(me).cell, fight.entity(enemy).cell)
            && let Some(path) =
                leekwars_engine::geometry::astar_path(&fight.map, from, &[target], &[])
        {
            let n = path.len().min(fight.entity(me).mp().max(0) as usize);
            if n > 0 {
                let path = path[..n].iter().copied().collect();
                fight.apply(me, &StepAction::Move { path }, &mut quiet);
            }
        }
        7
    }
}

#[test]
fn native_ais_play_some_entities() {
    let catalog = catalog();
    // Nobody native: the same fight as without natives.
    let plain = setup(
        &catalog,
        [
            Some(ai(&[("a.leek", SHOOTER)])),
            Some(ai(&[("b.leek", SHOOTER)])),
        ],
        [vec![73], vec![]],
    );
    let mut nobody = NativeShooter {
        side: 9,
        turns: Vec::new(),
    };
    let a = run_fight(&plain);
    let b = run_fight_with_natives(&plain, None, &mut nobody);
    assert_eq!(a.actions, b.actions);
    assert_eq!(a.turn_ops, b.turn_ops);
    // Side 0 native, against the LeekScript shooter.
    let mut native = NativeShooter {
        side: 0,
        turns: Vec::new(),
    };
    let out = run_fight_with_natives(&plain, None, &mut native);
    assert!(!native.turns.is_empty());
    // Its runs (and its bulb's) are recorded with the reported cost; no warning for it.
    assert!(out.turn_ops.iter().any(|r| r[1] == 0 && r[2] == 7));
    assert!(
        native.turns.iter().any(|&e| usize::from(e.0) >= 2),
        "the bulb plays natively"
    );
    assert!(out.turn_ops.iter().any(|r| r[1] >= 2 && r[2] == 1));
    assert!(!out.ai_logs.contains_key(&0));
    assert!(
        out.actions
            .iter()
            .any(|a| matches!(a, Action::UseWeapon { .. }))
    );
}

const SHOOTER: &str = "setWeapon(WEAPON_PISTOL);\nvar e = getNearestEnemy();\nmoveToward(e);\nwhile (useWeapon(e) > 0) {}\n";

#[test]
fn shooters_fight_to_the_end() {
    let catalog = catalog();
    let out = fight(
        &catalog,
        [
            Some(ai(&[("a.leek", SHOOTER)])),
            Some(ai(&[("b.leek", SHOOTER)])),
        ],
        [vec![], vec![]],
    );
    assert!(
        out.actions
            .iter()
            .any(|a| matches!(a, Action::UseWeapon { .. }))
    );
    assert!(out.turn_ops.iter().all(|r| r[2] > 0));
    assert!((-1..=1).contains(&out.winner));
}

#[test]
fn logs_errors_summons_and_registers() {
    let catalog = catalog();
    let code = "include('lib.leek');\nhelper();\nif (getTurn() == 2) { var f = null; f(); }\nif (getTurn() == 3) { var x = [1]; x = x[0](); }\nfor (var c in [getCell() + 1, getCell() - 1, getCell() + 18, getCell() - 18, getCell() + 17, getCell() - 17]) { if (summon(CHIP_PUNY_BULB, c, function() { debug('bulb ' + getEntity()); }) > 0) break; }\nsetRegister('a', getTurn());\n";
    let out = fight(
        &catalog,
        [
            Some(ai(&[
                ("main.leek", code),
                (
                    "lib.leek",
                    "function helper() { debug('turn ' + getTurn()); }",
                ),
            ])),
            None,
        ],
        [vec![73], vec![]],
    );
    let logs = &out.ai_logs[&0];
    // A console line carries its file and line.
    assert!(
        logs.iter()
            .any(|l| l[2] == "turn 1" && l[4] == "lib.leek" && l[5] == 1)
    );
    // The logged error of turn 2 (calling null) has a trace.
    assert!(logs.iter().any(|l| l[1] == 8 && l[3] == 58));
    // No AI equipped on the other side.
    assert_eq!(out.ai_logs[&1][0][3], 60);
    // The bulb's closure ran on its summoner's AI.
    assert!(
        logs.iter()
            .any(|l| l[2].as_str().is_some_and(|s| s.starts_with("bulb ")))
    );
    assert_eq!(out.registers[&1], vec![("a".to_owned(), "20".to_owned())]);
}

#[test]
fn profiled_fight() {
    let catalog = catalog();
    let code = "include('lib.leek');\nhelper();\nif (getTurn() == 2) { var f = null; f(); }\nif (getTurn() == 3) { var x = [1]; x = x[0](); }\nfor (var c in [getCell() + 1, getCell() - 1, getCell() + 18, getCell() - 18, getCell() + 17, getCell() - 17]) { if (summon(CHIP_PUNY_BULB, c, function() { debug('bulb ' + getEntity()); }) > 0) break; }\nuseWeapon(getNearestEnemy());\n";
    let setup = setup(
        &catalog,
        [
            Some(ai(&[
                ("main.leek", code),
                (
                    "lib.leek",
                    "function helper() { debug('turn ' + getTurn()); }",
                ),
            ])),
            Some(ai(&[("b.leek", SHOOTER)])),
        ],
        [vec![73], vec![]],
    );
    let plain = run_fight(&setup);
    let (out, profiles) = run_fight_profiled(&setup, None, None, &[0]);
    // The same fight.
    assert_eq!(format!("{:?}", plain.actions), format!("{:?}", out.actions));
    assert_eq!(plain.ai_logs, out.ai_logs);
    assert_eq!(plain.turn_ops, out.turn_ops);
    assert_eq!(plain.winner, out.winner);
    assert_eq!(profiles.len(), 1);
    let p = &profiles[0];
    assert_eq!(p.fid, 0);
    assert_eq!(p.profile.total, p.runs.iter().map(|r| r.ops).sum::<i64>());
    assert_eq!(p.profile.runs, p.runs.len() as u64);
    let turns: Vec<_> = p.runs.iter().filter(|r| r.kind == RunKind::Turn).collect();
    let own: Vec<_> = out.turn_ops.iter().filter(|r| r[1] == 0).collect();
    assert_eq!(turns.len(), own.len());
    for (run, t) in turns.iter().zip(&own) {
        assert_eq!(i64::from(run.turn), t[0]);
        // Fatal errors add the farmer-log charges after the run.
        assert!(
            [0, 10_000, 20_000].contains(&(t[2] - run.ops)),
            "{run:?} {t:?}"
        );
        assert_eq!(
            run.functions.iter().map(|f| f.self_ops).sum::<i64>(),
            run.ops
        );
    }
    let helper = p.profile.function("helper").expect("helper");
    assert_eq!((helper.file.as_str(), helper.line), ("lib.leek", 1));
    assert_eq!(helper.calls, turns.len() as u64);
    // The bulb's closure ran on this AI object, profiled as a summon's run.
    let summons = p.runs.iter().filter(|r| r.kind == RunKind::Summon).count();
    assert!(summons > 0);
    let bulb = p
        .profile
        .function("lambda@main.leek:5")
        .expect("bulb closure");
    assert_eq!(bulb.calls, summons as u64);
    // The other side was not profiled.
    assert!(run_fight_profiled(&setup, None, None, &[]).1.is_empty());
}

/// The private AI (`LEEKWARS_PRIVATE_AI`: its folder, entry `main.ls`) plays a fight without
/// an AI error. Skipped without the variable.
#[test]
fn private_ai_plays() {
    let Some(dir) = std::env::var_os("LEEKWARS_PRIVATE_AI") else {
        return;
    };
    let mut files = BTreeMap::new();
    let mut stack = vec![std::path::PathBuf::from(&dir)];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "ls") {
                let rel = p
                    .strip_prefix(&dir)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                files.insert(rel, std::fs::read_to_string(&p).unwrap());
            }
        }
    }
    let source = AiSource {
        files,
        entry: "main.ls".to_owned(),
        version: 4,
        strict: false,
    };
    let catalog = catalog();
    let out = fight(
        &catalog,
        [Some(source.clone()), Some(source)],
        [vec![1, 4, 73], vec![1, 4, 73]],
    );
    assert!(!out.actions.iter().any(|a| matches!(a, Action::Bug { .. })));
}

/// A fight of three allies (the first one running `code`) against one leek without an AI; the
/// first entity's console lines.
fn team_fight(catalog: &Catalog, code: &str) -> Vec<String> {
    let entities: Vec<EntitySpec> = [(0, 1), (0, 3), (0, 4), (1, 2)]
        .into_iter()
        .map(|(team, id)| leek(team, id, vec![73, 1, 4]))
        .collect();
    let n = entities.len();
    let setup = FightSetup {
        spec: FightSpec {
            catalog,
            seed: 99,
            fight_type: FightType::Team,
            context: FightContext::Garden,
            entities,
            redraw_start_order: false,
            fixed_map: None,
        },
        info: FightInfo {
            teams: vec![TeamInfo::default(), TeamInfo::default()],
            entities: vec![EntityInfo::default(); n],
            winner: -1,
            loadouts: true,
            ..FightInfo::default()
        },
        entities: [1, 3, 4, 2]
            .into_iter()
            .enumerate()
            .map(|(i, id)| EntitySetup {
                ai: match i {
                    0 => Some(ai(&[("main.leek", code)])),
                    1 | 2 => Some(ai(&[("quiet.leek", "debug(getTurn());")])),
                    _ => None,
                },
                ai_owner: id,
                registers: None,
                leek_id: id,
            })
            .collect(),
        max_turns: 1,
        draw_check_life: false,
        jit: false,
    };
    let out = run_fight(&setup);
    out.ai_logs[&0]
        .iter()
        .filter_map(|l| l.get(2).and_then(|t| t.as_str()).map(str::to_owned))
        .collect()
}

/// Oracle: `sendAll` copies its message once for the whole team (here two receivers: 2 + the
/// call's 40 + the literal's 8 + one copy of `1 + 4`).
#[test]
fn send_all_copies_once() {
    let logs = team_fight(
        &catalog(),
        "var o = getOperations(); sendAll(1, [1, 2, 3, 4]); debug(getOperations() - o);",
    );
    assert_eq!(logs, vec!["55".to_owned()]);
}

/// `getCurrentLoadout()`: the entity's equipment and characteristics, without components,
/// loadout name or capital rules in this engine. `getLoadout(json)` reads a loadout file
/// (literal path at compile time, computed one at run time) as the reference's `LoadoutClass`:
/// items by id or name, unknown ones left out with one warning (oracle, generator 12d7f60).
#[test]
fn loadouts() {
    let catalog = catalog();
    let logs = team_fight(&catalog, "debug([getCurrentLoadout()]);");
    let text = &logs[0];
    assert!(text.starts_with("[{capitals: {agility: 0, "), "{text}");
    assert!(
        text.contains("chips: [1, 4, 73], components: [], forgotten_weapons: [], name: \"\""),
        "{text}"
    );
    assert!(text.contains("life: 1500"), "{text}");

    let file = r#"{"name": " x ", "weapons": ["pistol", "weapon_m_laser", 47, "zz"],
        "forgotten_weapons": ["revoked_m_laser"], "chips": ["spark", "18", "chip_cure"],
        "stats": {"strength": "10", "life": 3.7}}"#;
    let expected = "[{chips: [18, 4], components: [], forgotten_weapons: [119], name: \"x\", \
                    stats: {agility: 0, cores: 0, frequency: 0, life: 3, magic: 0, mp: 0, \
                    ram: 0, resistance: 0, science: 0, strength: 10, tp: 0, wisdom: 0}, \
                    weapons: [37, 47]}]";
    for code in [
        "debug([getLoadout('b.json')]);",
        "var p = 'b' + '.json'; debug([getLoadout(p)]);",
    ] {
        let out = fight(
            &catalog,
            [Some(ai(&[("main.leek", code), ("b.json", file)])), None],
            [vec![], vec![]],
        );
        let logs: Vec<String> = out.ai_logs[&0]
            .iter()
            .filter_map(|l| l.get(2).and_then(|t| t.as_str()).map(str::to_owned))
            .take(2)
            .collect();
        assert_eq!(
            logs,
            vec![
                "getLoadout : objets inconnus ignorés : zz".to_owned(),
                expected.to_owned()
            ],
            "{code}"
        );
    }
    // A forgotten weapon held is listed apart.
    let mut setup = setup(
        &catalog,
        [
            Some(ai(&[(
                "main.leek",
                "var l = getCurrentLoadout(); debug([l.weapons, l.forgotten_weapons]);",
            )])),
            None,
        ],
        [vec![], vec![]],
    );
    setup.spec.entities[0].weapons = vec![119, 37];
    let out = run_fight(&setup);
    let text = out.ai_logs[&0][0][2]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert_eq!(text, "[[37], [119]]");
}
