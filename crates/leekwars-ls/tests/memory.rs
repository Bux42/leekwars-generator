//! A process that plays many fights does not keep the memory of the AIs it ran, even when they
//! made reference cycles (NyalephTheCat/leekwars-generator#3). Measured on the process's
//! resident memory (Linux), in a test binary of its own so that no other test allocates
//! meanwhile.

#![cfg(target_os = "linux")]

use std::collections::BTreeMap;

use leekwars_controller::api::{EntityInfo, FightInfo, TeamInfo};
use leekwars_data::{EntityType, FightContext, FightType};
use leekwars_engine::catalog::Catalog;
use leekwars_engine::setup::{EntitySpec, FightSpec};
use leekwars_engine::stat::{FightStat, StatVec};
use leekwars_ls::{AiSource, EntitySetup, FightSetup, run_fight};

/// Weapons, chips and summon templates of the 2026-12-06 snapshot (the replay fixture).
const GAME_DATA: &[u8] = include_bytes!("../../leekwars-replay/tests/fixtures/game-data.json");

/// Every turn: pairs of arrays and pairs of maps holding each other, all dropped at once.
const CYCLES: &str = "for (var i = 0; i < 1000; i++) { \
                      var a = [] var b = [] push(a, b) push(b, a) \
                      var m = [:] var n = [:] m[1] = n n[2] = m }";

/// Resident memory of the process, in KiB.
fn rss_kib() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").expect("/proc/self/status");
    status
        .lines()
        .find_map(|l| l.strip_prefix("VmRSS:"))
        .and_then(|v| v.trim().trim_end_matches("kB").trim().parse().ok())
        .expect("VmRSS")
}

fn leek(team: usize, id: i64) -> EntitySpec {
    let mut base = StatVec::ZERO;
    base[FightStat::Life] = 1500;
    base[FightStat::Tp] = 12;
    base[FightStat::Mp] = 4;
    base[FightStat::Frequency] = 100 + id as i32;
    base[FightStat::Cores] = 10;
    base[FightStat::Ram] = 10;
    EntitySpec {
        real_id: id,
        kind: EntityType::Leek,
        team,
        level: 100,
        name: format!("L{id}"),
        farmer: id,
        base,
        weapons: vec![],
        chips: vec![],
        dead: false,
        loot: None,
        cell: None,
    }
}

fn setup(catalog: &Catalog, seed: i32, jit: bool) -> FightSetup<'_> {
    let ai = || AiSource {
        files: BTreeMap::from([("cycles.leek".to_owned(), CYCLES.to_owned())]),
        entry: "cycles.leek".to_owned(),
        version: 4,
        strict: false,
    };
    let entity = |leek_id| EntitySetup {
        ai: Some(ai()),
        ai_owner: leek_id,
        registers: None,
        leek_id,
    };
    FightSetup {
        spec: FightSpec {
            catalog,
            seed,
            fight_type: FightType::Solo,
            context: FightContext::Garden,
            entities: vec![leek(0, 1), leek(1, 2)],
            redraw_start_order: false,
            fixed_map: None,
        },
        info: FightInfo {
            teams: vec![TeamInfo::default(), TeamInfo::default()],
            entities: vec![EntityInfo::default(), EntityInfo::default()],
            winner: -1,
            ..FightInfo::default()
        },
        entities: vec![entity(1), entity(2)],
        max_turns: 20,
        draw_check_life: false,
        jit,
    }
}

#[test]
fn fights_do_not_accumulate_the_memory_of_their_ais() {
    let catalog = Catalog::new(&leekwars_data::GameData::from_json(GAME_DATA).unwrap());
    for jit in [false, true] {
        // The first fights warm the allocator up (and, with the JIT, the code generator).
        for seed in 0..2 {
            run_fight(&setup(&catalog, seed, jit));
        }
        let before = rss_kib();
        let fights = 10;
        for seed in 0..fights {
            let out = run_fight(&setup(&catalog, seed, jit));
            assert!(out.turn_ops.iter().all(|r| r[2] > 0), "the AIs ran");
        }
        let growth = rss_kib().saturating_sub(before);
        eprintln!("jit {jit}: {fights} fights, resident memory +{growth} KiB");
        // Each fight makes 2 AIs × 20 turns × 4 000 containers: tens of MiB if they stayed.
        assert!(
            growth < 16 * 1024,
            "jit {jit}: resident memory grew by {growth} KiB over {fights} fights"
        );
    }
}
