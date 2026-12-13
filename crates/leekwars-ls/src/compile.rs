//! Compiling a farmer's AI files against the fight manifest.

use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::OnceLock;

use leekscript_host::{FnId, HostFunction, HostManifest, HostType};
use leekscript_runtime::FileSource;
use leekscript_syntax::{Version, resolve_relative};
use leekscript_vm::{CompileOptions, Compiled, compile_with_includes};

/// Host ids of the console functions the controller takes over from the library (to attach
/// a source position to their lines, as the reference's farmer log does).
pub(crate) const DEBUG: u32 = 1001;
/// `debugW`.
pub(crate) const DEBUG_W: u32 = 1002;
/// `debugE`.
pub(crate) const DEBUG_E: u32 = 1003;
/// `debugC`.
pub(crate) const DEBUG_C: u32 = 1004;

/// An AI as a farmer stores it: its files (paths as on the site), the entry file, the
/// language version and strict mode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AiSource {
    /// Files by path.
    pub files: BTreeMap<String, String>,
    /// Entry file path.
    pub entry: String,
    /// Language version (1–5).
    pub version: u8,
    /// Strict mode.
    pub strict: bool,
}

/// An AI's files read at run time (`fileRead`, `getLoadout` with a computed path): its own
/// files, a path resolved like an include, relative to the calling file.
pub struct AiFiles(pub BTreeMap<String, String>);

impl FileSource for AiFiles {
    fn resolve(&self, from: &str, path: &str) -> String {
        resolve_relative(from, path)
    }

    fn read(&self, name: &str) -> Option<String> {
        self.0.get(name).cloned()
    }
}

/// A compiled AI: the program, or the farmer-log message of its compile error.
#[derive(Clone)]
pub struct CompiledAi {
    /// The compilation (its `program` is `None` on failure).
    pub compiled: Rc<Compiled>,
    /// `INVALID_AI` parameter on failure: `file:line : column : CODE`.
    pub error: Option<String>,
}

/// The manifest LeekScript AIs are compiled against: the catalogue plus the console
/// functions.
pub fn manifest() -> &'static HostManifest {
    static MANIFEST: OnceLock<HostManifest> = OnceLock::new();
    MANIFEST.get_or_init(|| {
        let mut m = leekwars_controller::manifest::manifest();
        let any = HostType::Any;
        for (id, name, n) in [
            (DEBUG, "debug", 1),
            (DEBUG_W, "debugW", 1),
            (DEBUG_E, "debugE", 1),
            (DEBUG_C, "debugC", 2),
        ] {
            let mut f = HostFunction::new(FnId(id), name, HostType::Void).cost(100);
            for i in 0..n {
                f = f.param(format!("arg{i}"), any.clone());
            }
            m.functions.push(f);
        }
        m
    })
}

/// Compiles an AI (includes resolved among its files, relative to the including file).
pub fn compile(source: &AiSource) -> CompiledAi {
    let text = source.files.get(&source.entry).cloned().unwrap_or_default();
    let version = Version::from_number(u32::from(source.version)).unwrap_or(Version::V4);
    let options = CompileOptions::new()
        .version(version)
        .strict(source.strict)
        .manifest(manifest())
        .name(&source.entry);
    let mut resolver = |from: &str, path: &str| {
        let name = resolve_relative(from, path);
        source.files.get(&name).map(|t| (name, t.clone()))
    };
    let compiled = compile_with_includes(&text, &options, &mut resolver);
    let error = compiled.diagnostics.iter().find(|d| d.is_error()).map(|d| {
        let (file, pos) = compiled.locate(d);
        format!("{file}:{} : {} : {}", pos.line, pos.column, d.code.name())
    });
    let error = if compiled.is_ok() {
        None
    } else {
        Some(error.unwrap_or_else(|| "Invalid AI".to_owned()))
    };
    CompiledAi {
        compiled: Rc::new(compiled),
        error,
    }
}
