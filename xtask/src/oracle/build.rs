//! Fetching upstream (generator + its LeekScript submodule), its Maven dependencies, and
//! compiling everything with `javac`.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

use super::{BuildArgs, Paths};

/// Java release used when upstream's build.gradle does not say.
const DEFAULT_JAVA_RELEASE: &str = "25";

/// What `build` produced, saved in `oracle/build/current.json`.
#[derive(Serialize, Deserialize)]
pub struct BuildState {
    /// Generator commit.
    pub commit: String,
    /// LeekScript commit.
    pub leekscript_commit: String,
    /// Where the sources came from.
    pub origin: String,
    /// Build key (`<generator12>-<leekscript12>[-dirty-…]`).
    pub key: String,
    /// Upstream source tree (generator, with `leekscript/` inside).
    pub upstream_dir: PathBuf,
    /// Compiled upstream classes and resources.
    pub upstream_classes: PathBuf,
    /// Runtime jars.
    pub libs: Vec<PathBuf>,
    /// Hash of the runner sources the runner classes were compiled from.
    pub runner_hash: String,
    /// Compiled runner classes.
    pub runner_classes: PathBuf,
}

impl BuildState {
    /// The runtime classpath.
    pub fn classpath(&self) -> Result<OsString> {
        let entries = [&self.runner_classes, &self.upstream_classes]
            .into_iter()
            .chain(&self.libs);
        Ok(std::env::join_paths(entries)?)
    }
}

/// `oracle/upstream.lock`: `key = value` lines.
pub struct Lock {
    pub url: String,
    pub commit: String,
    pub leekscript_url: String,
    pub leekscript_commit: String,
}

impl Lock {
    pub fn read(path: &Path) -> Result<Self> {
        let text =
            fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        let mut fields = BTreeMap::new();
        for line in text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
        {
            let (key, value) = line
                .split_once('=')
                .with_context(|| format!("bad line in lock: {line}"))?;
            fields.insert(key.trim().to_owned(), value.trim().to_owned());
        }
        let mut take = |k: &str| {
            fields
                .remove(k)
                .with_context(|| format!("`{k}` missing from {}", path.display()))
        };
        Ok(Self {
            url: take("url")?,
            commit: take("commit")?,
            leekscript_url: take("leekscript_url")?,
            leekscript_commit: take("leekscript_commit")?,
        })
    }

    fn pin(path: &Path, commit: &str, leekscript_commit: &str) -> Result<()> {
        let text = fs::read_to_string(path)?;
        let lines: Vec<String> = text
            .lines()
            .map(|l| match l.split_once('=').map(|(k, _)| k.trim()) {
                Some("commit") if !l.trim_start().starts_with('#') => format!("commit = {commit}"),
                Some("leekscript_commit") if !l.trim_start().starts_with('#') => {
                    format!("leekscript_commit = {leekscript_commit}")
                }
                _ => l.to_owned(),
            })
            .collect();
        fs::write(path, lines.join("\n") + "\n")?;
        Ok(())
    }
}

/// An upstream source tree in `oracle/build/upstream/<key>`, with `leekscript/` filled.
struct Snapshot {
    key: String,
    commit: String,
    leekscript_commit: String,
    origin: String,
    dir: PathBuf,
}

pub fn build(paths: &Paths, args: &BuildArgs) -> Result<BuildState> {
    fs::create_dir_all(&paths.build)?;
    let lock = Lock::read(&paths.lock())?;
    let snapshot = match &args.upstream {
        Some(dir) => snapshot_local(paths, &lock, dir)?,
        None => snapshot_clone(paths, &lock, args.commit.as_deref().unwrap_or(&lock.commit))?,
    };
    let deps = read_deps(&paths.oracle.join("deps.txt"))?;
    check_gradle_deps(&snapshot.dir.join("build.gradle"), &deps);
    check_gradle_deps(&snapshot.dir.join("leekscript/build.gradle"), &deps);
    let jars = fetch_deps(paths, &deps)?;
    let release = java_release(&snapshot.dir);
    let upstream_classes = compile_upstream(paths, &snapshot, &jars, &release)?;
    let libs = jars.runtime;
    let (runner_hash, runner_classes) =
        compile_runner(paths, &snapshot.key, &upstream_classes, &libs, &release)?;
    let state = BuildState {
        commit: snapshot.commit.clone(),
        leekscript_commit: snapshot.leekscript_commit.clone(),
        origin: snapshot.origin,
        key: snapshot.key,
        upstream_dir: snapshot.dir,
        upstream_classes,
        libs,
        runner_hash,
        runner_classes,
    };
    fs::write(paths.state(), serde_json::to_string_pretty(&state)?)?;
    if args.pin {
        Lock::pin(&paths.lock(), &state.commit, &state.leekscript_commit)?;
        println!(
            "pinned {} (leekscript {}) in {}",
            state.commit,
            state.leekscript_commit,
            paths.lock().display()
        );
    } else if state.commit != lock.commit {
        eprintln!(
            "note: built {} but {} pins {} (pass --pin to update it)",
            state.commit,
            paths.lock().display(),
            lock.commit
        );
    }
    Ok(state)
}

/// The current build, building it (pinned commit) or recompiling a changed runner as needed.
pub fn ensure_built(paths: &Paths) -> Result<BuildState> {
    let Ok(text) = fs::read_to_string(paths.state()) else {
        eprintln!("oracle not built yet: building the pinned commit");
        return build(paths, &BuildArgs::default());
    };
    let mut state: BuildState = serde_json::from_str(&text)?;
    // A build of another commit (`--commit`, `--upstream`) stays current until the next build:
    // say so, results then are not the pinned commits'.
    if let Ok(lock) = Lock::read(&paths.lock())
        && (lock.commit != state.commit || lock.leekscript_commit != state.leekscript_commit)
    {
        let short = |s: &str| s[..s.len().min(12)].to_owned();
        eprintln!(
            "warning: the oracle build is {} + leekscript {} but oracle/upstream.lock pins {} + \
             leekscript {}: run `cargo xtask oracle build` to use the pinned commits",
            short(&state.commit),
            short(&state.leekscript_commit),
            short(&lock.commit),
            short(&lock.leekscript_commit),
        );
    }
    ensure!(
        state.upstream_classes.is_dir(),
        "{} is gone: run `cargo xtask oracle build`",
        state.upstream_classes.display()
    );
    if runner_hash(paths, &state.key)? != state.runner_hash {
        let release = java_release(&state.upstream_dir);
        let (hash, classes) = compile_runner(
            paths,
            &state.key,
            &state.upstream_classes,
            &state.libs,
            &release,
        )?;
        state.runner_hash = hash;
        state.runner_classes = classes;
        fs::write(paths.state(), serde_json::to_string_pretty(&state)?)?;
    }
    Ok(state)
}

pub fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .context("running git")?;
    ensure!(
        out.status.success(),
        "git {} failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// `fs::rename`, retried for a few seconds while it is refused: on Windows, files just written
/// (a fetched tree, a downloaded jar) can stay locked for a moment by antivirus or indexing
/// scans, and renaming their directory fails with "access denied".
pub fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut tries = 0;
    loop {
        match fs::rename(from, to) {
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && tries < 50 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            done => return done,
        }
    }
}

/// A new, empty directory under `parent` (never an existing one).
pub fn fresh_dir(parent: &Path, stem: &str) -> Result<PathBuf> {
    fs::create_dir_all(parent)?;
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let dir = parent.join(format!(".tmp-{stem}-{}-{nanos}", std::process::id()));
    fs::create_dir(&dir).with_context(|| format!("creating {}", dir.display()))?;
    Ok(dir)
}

fn is_sha(commit: &str) -> bool {
    commit.len() == 40 && commit.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The commit of the `leekscript` submodule recorded in the tree of `rev` (the gitlink).
fn gitlink(checkout: &Path, rev: &str) -> Result<String> {
    let line = git(checkout, &["ls-tree", rev, "leekscript"])?;
    let mut parts = line.split_whitespace();
    match (parts.next(), parts.next(), parts.next()) {
        (Some("160000"), Some("commit"), Some(sha)) if is_sha(sha) => Ok(sha.to_owned()),
        _ => bail!(
            "no `leekscript` submodule in the tree of {rev}: `{}`",
            line.trim()
        ),
    }
}

/// Copies the tracked and untracked (not ignored) files of a git working tree into `to`.
fn copy_worktree(checkout: &Path, to: &Path) -> Result<()> {
    let files = git(
        checkout,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ],
    )?;
    for file in files.split('\0').filter(|f| !f.is_empty()) {
        let from = checkout.join(file);
        if !from.is_file() {
            continue; // deleted in the working tree, or a submodule
        }
        let target = to.join(file);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(&from, &target).with_context(|| format!("copying {}", from.display()))?;
    }
    Ok(())
}

/// Fetches one commit of a repository into the new directory `into`.
fn fetch_commit(into: &Path, url: &str, commit: &str) -> Result<()> {
    ensure!(
        is_sha(commit),
        "need a full 40-character sha, got `{commit}`"
    );
    fs::create_dir_all(into)?;
    git(into, &["init", "--quiet"])?;
    if git(into, &["fetch", "--quiet", "--depth", "1", url, commit]).is_err() {
        git(
            into,
            &[
                "fetch",
                "--quiet",
                url,
                "+refs/heads/*:refs/remotes/upstream/*",
            ],
        )?;
    }
    git(into, &["checkout", "--quiet", "--detach", commit])?;
    Ok(())
}

/// Fills `<tree>/leekscript` with the LeekScript commit `commit`.
fn fetch_leekscript(tree: &Path, lock: &Lock, commit: &str) -> Result<()> {
    let dir = tree.join("leekscript");
    if dir.exists() {
        fs::remove_dir(&dir).with_context(|| format!("{} is not empty", dir.display()))?;
    }
    eprintln!("fetching leekscript {commit}");
    fetch_commit(&dir, &lock.leekscript_url, commit)
}

/// Copies a local checkout's working tree. Its `leekscript` submodule is copied too when it is
/// checked out, fetched at the commit the checkout pins otherwise.
fn snapshot_local(paths: &Paths, lock: &Lock, checkout: &Path) -> Result<Snapshot> {
    let checkout = checkout
        .canonicalize()
        .with_context(|| format!("no checkout at {}", checkout.display()))?;
    let commit = git(&checkout, &["rev-parse", "HEAD"])?.trim().to_owned();
    let pinned = gitlink(&checkout, "HEAD")?;
    let submodule = checkout.join("leekscript");
    let local_ls = submodule.join("src/main/java").is_dir();
    let leekscript_commit = if local_ls {
        git(&submodule, &["rev-parse", "HEAD"])?.trim().to_owned()
    } else {
        pinned.clone()
    };
    let dirty = !git(&checkout, &["status", "--porcelain"])?
        .trim()
        .is_empty();
    let mut key = format!("{}-{}", &commit[..12], &leekscript_commit[..12]);
    if dirty {
        let secs = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        key = format!("{key}-dirty-{secs}");
    }
    let origin = format!(
        "copy of {}{}{}",
        checkout.display(),
        if dirty { " (uncommitted changes)" } else { "" },
        if local_ls {
            " with its leekscript checkout"
        } else {
            ""
        }
    );
    if leekscript_commit != pinned {
        eprintln!("warning: the checkout's leekscript is at {leekscript_commit}, it pins {pinned}");
    }
    let parent = paths.build.join("upstream");
    let dir = parent.join(&key);
    if !dir.exists() {
        let tmp = fresh_dir(&parent, &key)?;
        copy_worktree(&checkout, &tmp)?;
        if local_ls {
            copy_worktree(&submodule, &tmp.join("leekscript"))?;
        } else {
            fetch_leekscript(&tmp, lock, &leekscript_commit)?;
        }
        rename(&tmp, &dir)?;
    }
    Ok(Snapshot {
        key,
        commit,
        leekscript_commit,
        origin,
        dir,
    })
}

/// Fetches one generator commit and the LeekScript commit its tree pins.
fn snapshot_clone(paths: &Paths, lock: &Lock, commit: &str) -> Result<Snapshot> {
    ensure!(
        is_sha(commit),
        "--commit needs a full 40-character sha, got `{commit}`"
    );
    let parent = paths.build.join("upstream");
    // Reuse a finished tree of this generator commit if there is one
    let existing = fs::read_dir(&parent).ok().and_then(|entries| {
        entries.filter_map(|e| e.ok().map(|e| e.path())).find(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(&commit[..12]) && !n.contains("dirty"))
        })
    });
    let dir = match existing {
        Some(dir) => dir,
        None => {
            let tmp = fresh_dir(&parent, &commit[..12])?;
            eprintln!("fetching leek-wars-generator {commit}");
            fetch_commit(&tmp, &lock.url, commit)?;
            let pinned = gitlink(&tmp, "HEAD")?;
            fetch_leekscript(&tmp, lock, &pinned)?;
            let dir = parent.join(format!("{}-{}", &commit[..12], &pinned[..12]));
            rename(&tmp, &dir)?;
            dir
        }
    };
    let leekscript_commit = gitlink(&dir, "HEAD")?;
    if commit == lock.commit && leekscript_commit != lock.leekscript_commit {
        bail!(
            "{} pins leekscript {} but generator {commit} pins {leekscript_commit}: fix the lock",
            paths.lock().display(),
            lock.leekscript_commit
        );
    }
    Ok(Snapshot {
        key: format!("{}-{}", &commit[..12], &leekscript_commit[..12]),
        commit: commit.to_owned(),
        leekscript_commit,
        origin: format!("clone of {} + {}", lock.url, lock.leekscript_url),
        dir,
    })
}

/// One line of `oracle/deps.txt`.
struct Dep {
    group: String,
    artifact: String,
    version: String,
    /// `None`: declared upstream, not needed.
    sha256: Option<String>,
    processor: bool,
}

fn read_deps(path: &Path) -> Result<Vec<Dep>> {
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|line| {
            let mut words = line.split_whitespace();
            let (Some(coords), Some(sha256)) = (words.next(), words.next()) else {
                bail!("bad dep line: {line}");
            };
            let processor = match words.next() {
                None => false,
                Some("processor") => true,
                Some(other) => bail!("bad dep kind `{other}`: {line}"),
            };
            let mut parts = coords.split(':');
            let (Some(group), Some(artifact), Some(version), None) =
                (parts.next(), parts.next(), parts.next(), parts.next())
            else {
                bail!("bad coordinates: {coords}");
            };
            Ok(Dep {
                group: group.to_owned(),
                artifact: artifact.to_owned(),
                version: version.to_owned(),
                sha256: (sha256 != "-").then(|| sha256.to_owned()),
                processor,
            })
        })
        .collect()
}

/// Warns when an upstream build.gradle names main dependencies `deps.txt` does not cover.
fn check_gradle_deps(gradle: &Path, deps: &[Dep]) {
    let Ok(text) = fs::read_to_string(gradle) else {
        eprintln!(
            "warning: no {}, cannot check oracle/deps.txt",
            gradle.display()
        );
        return;
    };
    for line in text.lines().map(str::trim).filter(|l| {
        (l.starts_with("implementation ") || l.starts_with("annotationProcessor "))
            && !l.contains("project(")
            && !l.contains("files(")
    }) {
        let Some(coords) = line.split(['\'', '"']).nth(1) else {
            continue;
        };
        let mut parts = coords.split(':');
        let (_, artifact, version) = (parts.next(), parts.next().unwrap_or(""), parts.next());
        let covered = if line.contains("platform(") {
            // A BOM: its version must be the one of the pinned artifacts it governs
            version.is_some_and(|v| deps.iter().any(|d| d.version == v))
        } else {
            deps.iter()
                .any(|d| d.artifact == artifact && version.is_none_or(|v| d.version == v))
        };
        if !covered {
            eprintln!(
                "warning: {} has `{line}`, not covered by oracle/deps.txt",
                gradle.display()
            );
        }
    }
}

/// `sourceCompatibility = JavaVersion.VERSION_NN` of upstream's build.gradle.
fn java_release(upstream: &Path) -> String {
    fs::read_to_string(upstream.join("build.gradle"))
        .ok()
        .and_then(|g| {
            let line = g.lines().find(|l| l.contains("sourceCompatibility"))?;
            let version = line.split("VERSION_").nth(1)?;
            let digits: String = version.chars().take_while(char::is_ascii_digit).collect();
            (!digits.is_empty()).then_some(digits)
        })
        .unwrap_or_else(|| DEFAULT_JAVA_RELEASE.to_owned())
}

fn sha256(path: &Path) -> Result<String> {
    let out = Command::new("sha256sum")
        .arg(path)
        .output()
        .context("running sha256sum")?;
    ensure!(out.status.success(), "sha256sum {} failed", path.display());
    // GNU sha256sum starts its line with `\` when the path holds a backslash (Windows paths).
    Ok(String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .next()
        .unwrap_or("")
        .trim_start_matches('\\')
        .to_owned())
}

/// Downloaded jars.
struct Jars {
    runtime: Vec<PathBuf>,
    processors: Vec<PathBuf>,
}

fn fetch_deps(paths: &Paths, deps: &[Dep]) -> Result<Jars> {
    let lib = paths.build.join("lib");
    fs::create_dir_all(&lib)?;
    let mut jars = Jars {
        runtime: Vec::new(),
        processors: Vec::new(),
    };
    for dep in deps {
        let Some(expected) = &dep.sha256 else {
            continue;
        };
        let jar = lib.join(format!("{}-{}.jar", dep.artifact, dep.version));
        if !(jar.is_file() && sha256(&jar)? == *expected) {
            let url = format!(
                "https://repo1.maven.org/maven2/{}/{a}/{v}/{a}-{v}.jar",
                dep.group.replace('.', "/"),
                a = dep.artifact,
                v = dep.version
            );
            eprintln!("downloading {url}");
            let part = jar.with_extension("jar.part");
            let status = Command::new("curl")
                .args(["-fsSL", "-o"])
                .arg(&part)
                .arg(&url)
                .status()?;
            ensure!(status.success(), "downloading {url} failed");
            let got = sha256(&part)?;
            ensure!(got == *expected, "{url}: sha256 {got}, expected {expected}");
            rename(&part, &jar)?;
        }
        if dep.processor {
            jars.processors.push(jar);
        } else {
            jars.runtime.push(jar);
        }
    }
    Ok(jars)
}

fn java_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let path = entry?.path();
        if path.is_dir() {
            java_files(&path, out)?;
        } else if path.extension().is_some_and(|e| e == "java") {
            out.push(path);
        }
    }
    Ok(())
}

/// Copies a directory tree into `to` (overwriting).
pub fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let path = entry?.path();
        let target = to.join(path.file_name().unwrap_or_default());
        if path.is_dir() {
            copy_tree(&path, &target)?;
        } else {
            fs::copy(&path, &target)?;
        }
    }
    Ok(())
}

pub fn java_home_binary(name: &str) -> PathBuf {
    match std::env::var_os("JAVA_HOME") {
        Some(home) => Path::new(&home).join("bin").join(name),
        None => PathBuf::from(name),
    }
}

/// Runs javac on `sources` into a fresh directory, renamed to `out` on success.
fn javac(
    sources: &[PathBuf],
    classpath: &[&Path],
    processors: &[PathBuf],
    release: &str,
    out: &Path,
) -> Result<()> {
    let parent = out.parent().context("output without parent")?;
    let stem = out
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let tmp = fresh_dir(parent, &stem)?;
    let argfile = parent.join(format!("{stem}.sources"));
    // javac reads `\` as an escape inside quoted arguments: Windows paths need them doubled.
    let list: Vec<String> = sources
        .iter()
        .map(|p| format!("\"{}\"", p.display().to_string().replace('\\', "\\\\")))
        .collect();
    fs::write(&argfile, list.join("\n"))?;
    let mut command = Command::new(java_home_binary("javac"));
    command.args(["--release", release, "-encoding", "UTF-8", "-nowarn"]);
    if processors.is_empty() {
        command.arg("-proc:none");
    } else {
        command
            .arg("-proc:full")
            .arg("-processorpath")
            .arg(std::env::join_paths(processors)?);
    }
    let status = command
        .arg("-d")
        .arg(&tmp)
        .arg("-cp")
        .arg(std::env::join_paths(classpath)?)
        .arg(format!("@{}", argfile.display()))
        .status()
        .context("running javac")?;
    ensure!(status.success(), "javac failed ({} sources)", sources.len());
    rename(&tmp, out)?;
    Ok(())
}

/// Compiles the generator and its LeekScript together (one javac run), resources included.
fn compile_upstream(
    paths: &Paths,
    snapshot: &Snapshot,
    jars: &Jars,
    release: &str,
) -> Result<PathBuf> {
    let out = paths.build.join("classes").join(&snapshot.key);
    if out.is_dir() {
        return Ok(out);
    }
    let roots = [snapshot.dir.clone(), snapshot.dir.join("leekscript")];
    let mut sources = Vec::new();
    for root in &roots {
        java_files(&root.join("src/main/java"), &mut sources)?;
    }
    eprintln!(
        "compiling {} upstream sources ({})",
        sources.len(),
        snapshot.key
    );
    let classpath: Vec<&Path> = jars.runtime.iter().map(PathBuf::as_path).collect();
    javac(&sources, &classpath, &jars.processors, release, &out)?;
    for root in &roots {
        let resources = root.join("src/main/resources");
        if resources.is_dir() {
            copy_tree(&resources, &out)?;
        }
    }
    Ok(out)
}

/// Hash of our runner's sources and the upstream build it is compiled against.
fn runner_hash(paths: &Paths, key: &str) -> Result<String> {
    let mut sources = Vec::new();
    java_files(&paths.oracle.join("src"), &mut sources)?;
    sources.sort();
    let mut hasher = DefaultHasher::new();
    key.hash(&mut hasher);
    for source in &sources {
        source
            .strip_prefix(&paths.oracle)
            .unwrap_or(source)
            .hash(&mut hasher);
        fs::read(source)?.hash(&mut hasher);
    }
    Ok(format!("{:016x}", hasher.finish()))
}

fn compile_runner(
    paths: &Paths,
    key: &str,
    upstream_classes: &Path,
    libs: &[PathBuf],
    release: &str,
) -> Result<(String, PathBuf)> {
    let hash = runner_hash(paths, key)?;
    let out = paths.build.join("runner").join(format!("{key}-{hash}"));
    if !out.is_dir() {
        let mut sources = Vec::new();
        java_files(&paths.oracle.join("src"), &mut sources)?;
        eprintln!("compiling the oracle runner");
        let classpath: Vec<&Path> = std::iter::once(upstream_classes)
            .chain(libs.iter().map(PathBuf::as_path))
            .collect();
        javac(&sources, &classpath, &[], release, &out)?;
    }
    Ok((hash, out))
}
