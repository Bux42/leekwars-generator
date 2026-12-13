//! The LeekScript controller of the fight engine (unofficial, clean-room): runs the entities'
//! LeekScript AIs with `leekscript-vm` over the fight-function catalogue of
//! `leekwars-controller`, the way the official generator does (`docs/rules/ai.md`).
//!
//! - [`compile`]: one compilation per distinct AI of a fight (a farmer's files, an entry file,
//!   a version), includes resolved in the farmer's files;
//! - [`compile_plugin`] / [`run_fight_with_plugins`]: AIs compiled ahead of time into native
//!   plugins (`leekscript-aot`, native only) and fights run with them;
//! - [`run_fight`]: the whole fight — AIs built and seeded in fid order, `beforeFight()`
//!   hooks, the turns (each entity's AI, summons' closures on their summoner's AI, plant
//!   awakenings mid-action), the winner, `afterFight()` hooks, registers out;
//! - [`run_fight_with_natives`]: the same with some entities played by native (Rust) AIs
//!   ([`NativeAis`]), e.g. search AIs against LeekScript ones;
//! - [`run_fight_profiled`]: the same, the operations of some entities' AIs attributed to
//!   their functions and source lines ([`profile`]);
//! - the [`HostFunctions`](leekscript_vm::HostFunctions) adapter (module `host`) converts
//!   LeekScript values to the catalogue's typed arguments and back, bills dynamic charges and
//!   writes the farmer logs.
//!
//! Where AIs live: one [`leekscript_vm::Ai`] per starting entity with an AI, kept in the
//! controller's state *outside* the host object handed to the running AI; the running AI is
//! taken out of its slot for the duration of its run. A summon has no instance of its own:
//! its closure runs on its summoner's instance with "self" switched to it.

mod compile;
mod convert;
mod host;
mod loadout;
mod logs;
mod plugin;
pub mod profile;
mod runner;

pub use compile::{AiSource, CompiledAi, compile, manifest};
pub use logs::{LogLine, kinds};
#[cfg(not(target_arch = "wasm32"))]
pub use plugin::compile_plugin;
pub use plugin::{AiPlugins, plugin_file_name};
pub use profile::{AiProfile, FunctionSample, RunKind, RunProfile};
pub use runner::{
    AttachedAis, Branch, EntitySetup, FightOutput, FightSetup, NativeAis, run_fight,
    run_fight_profiled, run_fight_with_natives, run_fight_with_plugins,
};
