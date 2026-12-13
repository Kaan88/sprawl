//! 1.0.16's acceptance as a test: what this tool writes, run through the code 1.0.16's updater
//! runs on a release.
//!
//! 1.0.16's own `check` (`crates/sprawl/src/update.rs` at `v1.0.16`) is a private function of the
//! WinUI program that asks GitHub itself, so it can't be called from here. Everything it and the
//! steps after it do is callable, though:
//!
//! - `sprawl_install::verify`, `setup::preflight`, `setup::swap_in` and `recovery::cleanup` are
//!   1.0.16's own code: the guard compares the installer items used here with `v1.0.16`
//!   (`sprawl_install_is_1_0_16s_own_code`);
//! - `sprawl_shell::update_logic::offer` is 1.0.16's `check` after its request to GitHub, and
//!   `update_apply::stage` and `fetch_setup` are 1.0.16's `stage` and `fetch_setup`, with the
//!   download and the folder handed in (`the_shared_update_steps_are_1_0_16s_line_for_line`).
//!   The fetch here keeps 1.0.16's limits: a file larger than the most `offer` or `stage` asks
//!   for is refused, as its download refuses it.
//!
//! What can't run here is GitHub's side: that `releases/latest` returns the release (published,
//! not a draft or a prerelease), and the 4 MB limit on its answer.
//!
//! **Elevated runs check less.** 1.0.16 stages, swaps, downloads Setup and clears the recovery
//! copy only without administrator rights, so in an elevated process those steps refuse before
//! they check anything. Then only the offer (signature, version, names, assets) and the build's
//! own checks are tested; each test that loses coverage says so on stderr (`--nocapture`). CI's
//! Windows runner is elevated: there these tests cover the offer and the build's checks, and the
//! staging, swap, Setup download and recovery steps are covered only by a local, unelevated
//! run (CI's "Coverage note" step says so in the run's summary). The real-release check
//! (`--ignored`) refuses to run elevated.

use std::path::{Path, PathBuf};

use ed25519_dalek::SigningKey;
use serde_json::{json, Value};
use sprawl_install::{setup_name, FileEntry, Manifest, FILES, MANIFEST, REPO, SIGNATURE};
use sprawl_shell::update_apply;
use sprawl_shell::update_logic::{offer, Avail};

use super::{check, clear, entry, hex, notes_for_file, one_line, publish_checks, put_in_place, release_assets, release_check, release_create_args, remove_stage, staging, write_manifest, COMMIT, HUB_SILENT, HUB_TXT, NOTES_FILE, UNINSTALL_KEY};

/// The release version: the workspace's, which `build` reads from Cargo.toml.
const V: &str = env!("CARGO_PKG_VERSION");

fn test_key() -> SigningKey {
    SigningKey::from_bytes(&[42u8; 32])
}

fn test_keys() -> [[u8; 32]; 1] {
    [test_key().verifying_key().to_bytes()]
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn scratch(tag: &str) -> (PathBuf, crate::TestCleanup) {
    let mut dir = std::env::temp_dir().join(format!("sprawl-release-accept-{}-{tag}", std::process::id()));
    let cleanup = crate::TestCleanup::isolate(&mut dir);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // temp_dir() can be an 8.3 short name (as on a runner), while staged files are opened by
    // their long path: say it the long way
    (sprawl_core::canonical_root(&dir), cleanup)
}

/// The bytes of each released file of a release made in a test.
fn content(name: &str) -> Vec<u8> {
    format!("{name} of the release, {V}").into_bytes()
}

/// Whether this process may run the steps 1.0.16 runs only without administrator rights.
fn unelevated() -> bool {
    sprawl_install::setup::per_user_only().is_ok()
}

/// Says, where a test's output shows, what an elevated run did not check.
fn coverage_lost(what: &str) {
    eprintln!("\n*** COVERAGE SKIPPED (this process is elevated): {what}. Run it unelevated to check it. ***\n");
}

/// The CHANGELOG section of a release made in a test, and what `build` makes of it: notes.md
/// and Hub's one line.
const SECTION: &str = "- notes";

fn made() -> (String, String) {
    (notes_for_file(SECTION), one_line(SECTION))
}

/// hub.txt as tools/write-hub-txt.ps1 writes it for this release (`hub_txt_is_written_by_the_real_script`
/// checks the script's own output against the same rules).
fn hub_text(v: &str, setup: &FileEntry, line: &str) -> String {
    let p = "windows-x86_64";
    format!(
        "hub: 1\napp: sprawl\nversion: {v}\ndate: 2026-12-11\nnotes: {line}\nnotes.file: {NOTES_FILE}\n{p}.kind: setup\n{p}.exe: {}\n{p}.uninstall: {UNINSTALL_KEY}\n{p}.setup: {n}\n{p}.setup.url: https://github.com/{REPO}/releases/download/v{v}/{n}\n{p}.setup.sha256: {}\n{p}.setup.size: {}\n{p}.setup.silent: {HUB_SILENT}\n{p}.setup.scope: machine\n",
        check::PROGRAM,
        setup.sha256,
        setup.size,
        n = setup.name
    )
}

/// A release folder as `build` makes it, through its own `entry` and `write_manifest`, with
/// `program` and `dll` as the two program files and stand-in bytes for Setup, signed with the
/// test key.
fn release_folder_with(dir: &Path, program: &[u8], dll: &[u8]) -> PathBuf {
    let out = dir.join("dist");
    std::fs::create_dir_all(&out).unwrap();
    let mut files = Vec::new();
    for name in FILES {
        let bytes = if name == check::PROGRAM { program } else { dll };
        std::fs::write(out.join(name), bytes).unwrap();
        files.push(entry(name, bytes));
    }
    let setup = out.join(setup_name(V));
    std::fs::write(&setup, content(&setup_name(V))).unwrap();
    write_manifest(&out, V, files, &setup, &test_key(), &test_keys()).unwrap();
    let (notes, line) = made();
    std::fs::write(out.join(NOTES_FILE), notes).unwrap();
    std::fs::write(out.join(HUB_TXT), hub_text(V, &entry(&setup_name(V), &content(&setup_name(V))), &line)).unwrap();
    out
}

/// [`release_folder_with`] stand-in bytes for both files.
fn release_folder(dir: &Path) -> PathBuf {
    release_folder_with(dir, &content(check::PROGRAM), &content(check::BOOTSTRAP))
}

/// GitHub's answer for `releases/latest` once `publish` has made the release: the tag `v<V>`,
/// the release text (notes.md, `--notes-file`) and every asset `publish` uploads.
fn github_release(out: &Path, v: &str) -> Value {
    let assets: Vec<Value> = release_assets(out, v)
        .iter()
        .map(|p| {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            json!({"name": name, "browser_download_url": format!("https://github.com/{REPO}/releases/download/v{v}/{name}")})
        })
        .collect();
    let body = std::fs::read_to_string(out.join(NOTES_FILE)).unwrap_or_default();
    json!({"tag_name": format!("v{v}"), "body": body, "assets": assets})
}

/// GitHub serving the release's assets from `out`: at most `max` bytes, as 1.0.16's download.
fn served(out: &Path) -> impl FnMut(&str, usize) -> Result<Vec<u8>, String> + '_ {
    move |url, max| {
        let name = url.rsplit('/').next().unwrap_or_default();
        let bytes = std::fs::read(out.join(name)).map_err(|e| format!("404 {name}: {e}"))?;
        if bytes.len() > max {
            return Err(format!("{name}: more than {max} bytes"));
        }
        Ok(bytes)
    }
}

/// The step of 1.0.16's update that refused a release, in the order they run.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    /// `check` (here `offer`): the release, its signed list, the names and assets.
    Offer,
    /// `fetch_setup`: a copy installed for all users downloads Setup and checks it.
    SetupDownload,
    /// `stage`: a per-user copy downloads each file and checks its size and SHA-256.
    Staging,
    /// `preflight`: the staged files checked again.
    Preflight,
    /// `swap_in`: the files put in place, with the recovery copy.
    Swap,
}

/// What 1.0.16 does with the release in `out` (GitHub's answer `rel`), signed for `keys`:
/// offers it to a copy of 1.0.16; a copy for all users downloads Setup and holds it checked; a
/// per-user copy (in `dir\app`, holding 1.0.16's files) stages every file, checks the stage and
/// swaps it in. The release's startup then handles the recovery copy 1.0.16 would leave.
/// Err: the step that refused (every step before it went through) and what 1.0.16 would say.
/// Elevated, only the offer runs.
fn one_oh_sixteen_takes(rel: &Value, out: &Path, dir: &Path, keys: &[[u8; 32]]) -> Result<Avail, (Step, String)> {
    let mut fetch = served(out);
    let avail = offer(rel, check::FLOOR, false, keys, &mut fetch).and_then(|a| a.ok_or("not offered: not newer than 1.0.16".into())).map_err(|e| (Step::Offer, e))?;
    if !unelevated() {
        coverage_lost("1.0.16's Setup download, staging, preflight and swap of this release");
        return Ok(avail);
    }
    // a copy installed for all users: Setup, checked and held
    let held = update_apply::fetch_setup(&avail, Some(&dir.join("local")), &mut fetch, &|_| {}).map_err(|e| (Step::SetupDownload, e))?;
    let setup = avail.setup.as_ref().unwrap();
    assert_eq!(std::fs::read(held.path()).unwrap(), std::fs::read(out.join(&setup.0.name)).unwrap());
    drop(held);
    // a per-user copy of 1.0.16: its own files, then the update staged and swapped in
    let app = dir.join("app");
    std::fs::create_dir_all(&app).unwrap();
    let old_bundle = FILES.map(|name| (name, format!("{}'s {name}", check::FLOOR)));
    for (name, bytes) in &old_bundle {
        std::fs::write(app.join(name), bytes.as_bytes()).unwrap();
    }
    let staged = update_apply::stage(&avail, &app, &mut fetch, &|_| {}).map_err(|e| (Step::Staging, e))?;
    sprawl_install::setup::preflight(&app, &staged).map_err(|e| (Step::Preflight, e))?;
    sprawl_install::setup::swap_in(&app, &avail.version, &staged).map_err(|e| (Step::Swap, e))?;
    for (f, _) in &avail.files {
        assert_eq!(std::fs::read(app.join(&f.name)).unwrap(), std::fs::read(out.join(&f.name)).unwrap(), "{} swapped in", f.name);
    }
    let recovery = app.join(sprawl_install::recovery::DIRECTORY);
    for (name, bytes) in &old_bundle {
        assert_eq!(std::fs::read(recovery.join(name)).unwrap(), bytes.as_bytes(), "{name} kept for recovery");
    }
    let record_path = recovery.join("recovery.json");
    let mut record: Value = serde_json::from_slice(&std::fs::read(&record_path).unwrap()).unwrap();
    // The updater records its build's CARGO_PKG_VERSION. This test links the workspace build,
    // so set that one field to the version the shipped updater would have written.
    assert_eq!(record["old_version"], V, "the simulated swap records its build version");
    assert_eq!(record["new_version"], avail.version.as_str());
    record["old_version"] = json!(check::FLOOR);
    std::fs::write(record_path, serde_json::to_vec(&record).unwrap()).unwrap();
    update_apply::startup_cleanup(Some(&app), None);
    assert!(!recovery.exists(), "the new release retires 1.0.16's recovery copy");
    Ok(avail)
}

#[test]
fn a_release_this_tool_writes_is_taken_by_1_0_16s_updater() {
    let (dir, _cleanup) = scratch("good");
    let out = release_folder(&dir);
    let rel = github_release(&out, V);
    let avail = one_oh_sixteen_takes(&rel, &out, &dir, &test_keys()).map_err(|(at, why)| format!("{at:?}: {why}")).unwrap();
    assert_eq!(avail.version, V);
    let names: Vec<&str> = avail.files.iter().map(|(f, _)| f.name.as_str()).collect();
    assert_eq!(names, FILES, "the program and the bootstrap DLL");
    assert_eq!(avail.setup.as_ref().unwrap().0.name, setup_name(V));
    // and the build's own last check agrees
    let m = check::accepted(&out, V, &test_keys(), &release_assets(&out, V)).unwrap();
    assert_eq!(m.version, V);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A manifest of `V` with `files` and `setup`, signed with the test key, put in `out` (over the
/// one `build` wrote).
fn resign(out: &Path, m: &Manifest) {
    use ed25519_dalek::Signer;
    let bytes = serde_json::to_vec_pretty(m).unwrap();
    std::fs::write(out.join(MANIFEST), &bytes).unwrap();
    std::fs::write(out.join(SIGNATURE), hex(&test_key().sign(&bytes).to_bytes())).unwrap();
}

/// What 1.0.16 does with a bad release.
#[derive(Clone, Copy, PartialEq)]
enum Then {
    /// Refuses it at this step, every step before it having gone through. Past the offer, an
    /// elevated run never gets there.
    RefusedAt(Step),
    /// Takes it: only the build stands in the way (said why in the case's name).
    Takes,
}

#[test]
fn what_1_0_16_refuses_the_build_refuses_too() {
    type Change = fn(&Path, &mut Manifest, &mut Value);
    let upper: Change = |_, m, _| m.files[0].sha256 = m.files[0].sha256.to_ascii_uppercase();
    let capital: Change = |_, m, rel| {
        // (the same file on disk: Windows' names don't care about case, 1.0.16's check does)
        m.files[0].name = "Sprawl.exe".into();
        rel["assets"].as_array_mut().unwrap().push(json!({"name": "Sprawl.exe", "browser_download_url": "https://github.com/x/Sprawl.exe"}));
    };
    let no_setup: Change = |_, m, _| m.setup = None;
    let setup_not_uploaded: Change = |out, _, rel| {
        std::fs::remove_file(out.join(setup_name(V))).unwrap();
        rel["assets"].as_array_mut().unwrap().retain(|a| a["name"] != setup_name(V).as_str());
    };
    let other_version: Change = |_, m, _| {
        m.version = "9.9.9".into();
        m.setup.as_mut().unwrap().name = setup_name("9.9.9");
    };
    // the tag's Setup kept: its name no longer matches the list's version
    let other_version_tag_setup: Change = |_, m, _| m.version = "9.9.9".into();
    let wrong_size: Change = |_, m, _| m.files[0].size += 1;
    let huge: Change = |out, _, _| {
        // the same signed list, padded past 1 MiB (JSON allows the spaces)
        let mut bytes = std::fs::read(out.join(MANIFEST)).unwrap();
        bytes.extend(std::iter::repeat_n(b' ', 1 << 20));
        std::fs::write(out.join(MANIFEST), &bytes).unwrap();
        use ed25519_dalek::Signer;
        std::fs::write(out.join(SIGNATURE), hex(&test_key().sign(&bytes).to_bytes())).unwrap();
    };
    let no_dll: Change = |_, m, _| m.files.retain(|f| f.name != check::BOOTSTRAP);
    // the release text over the 64 KiB `build` cuts it to; GitHub's answer carries it (the
    // simulated answer's body is notes.md)
    let long_notes: Change = |out, _, rel| {
        let long = "x".repeat(check::NOTES_MAX as usize + 1);
        std::fs::write(out.join(NOTES_FILE), &long).unwrap();
        rel["body"] = json!(long);
    };
    use Step::*;
    let cases: [(&str, Change, Then); 10] = [
        ("an uppercase hash", upper, Then::RefusedAt(Staging)),
        ("Sprawl.exe, not sprawl.exe", capital, Then::RefusedAt(Offer)),
        ("no Setup entry", no_setup, Then::RefusedAt(SetupDownload)),
        ("Setup not uploaded", setup_not_uploaded, Then::RefusedAt(Offer)),
        ("a manifest of another version", other_version, Then::RefusedAt(Offer)),
        ("a manifest of another version with the tag's Setup", other_version_tag_setup, Then::RefusedAt(Offer)),
        ("a size that doesn't match", wrong_size, Then::RefusedAt(Staging)),
        ("a manifest over 1 MiB", huge, Then::RefusedAt(Offer)),
        // 1.0.16 swaps only what is listed; a per-user copy without the DLL couldn't take the
        // next update, so the build wants it listed
        ("no bootstrap DLL listed (1.0.16 would take it)", no_dll, Then::Takes),
        // 1.0.16 limits only GitHub's whole answer, to 4 MB (`get_json`, before `check`: outside
        // this simulation); a body of 64 KiB and a byte is far under it, so 1.0.16 takes it
        ("release notes over 64 KiB (1.0.16 would take them)", long_notes, Then::Takes),
    ];
    for (what, change, then) in cases {
        let (dir, _cleanup) = scratch("bad");
        let out = release_folder(&dir);
        let mut m: Manifest = serde_json::from_slice(&std::fs::read(out.join(MANIFEST)).unwrap()).unwrap();
        let mut rel = github_release(&out, V);
        let before = m.clone();
        change(&out, &mut m, &mut rel);
        if m != before {
            resign(&out, &m);
        }
        let assets: Vec<PathBuf> = rel["assets"].as_array().unwrap().iter().map(|a| out.join(a["name"].as_str().unwrap())).collect();
        assert!(check::accepted(&out, V, &test_keys(), &assets).is_err(), "the build took {what}");
        let took = one_oh_sixteen_takes(&rel, &out, &dir, &test_keys());
        match then {
            Then::RefusedAt(step) if step != Offer && !unelevated() => {
                assert!(took.is_ok(), "{what}: the offer, the only step run elevated, takes it: {took:?}");
                coverage_lost(&format!("that 1.0.16 refuses {what} at {step:?}"));
            }
            Then::RefusedAt(step) => match took {
                Err((at, why)) => assert_eq!(at, step, "{what}: refused at {at:?} ({why}), not {step:?}"),
                Ok(_) => panic!("1.0.16 took {what}"),
            },
            Then::Takes => assert!(took.is_ok(), "{what}: {took:?}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn a_release_not_newer_than_1_0_16_is_never_offered() {
    let (dir, _cleanup) = scratch("old");
    let out = release_folder(&dir);
    let mut m: Manifest = serde_json::from_slice(&std::fs::read(out.join(MANIFEST)).unwrap()).unwrap();
    m.version = check::FLOOR.into();
    m.setup = Some(FileEntry { name: setup_name(check::FLOOR), ..m.setup.clone().unwrap() });
    resign(&out, &m);
    let rel = github_release(&out, check::FLOOR);
    assert!(offer(&rel, check::FLOOR, false, &test_keys(), &mut served(&out)).unwrap().is_none());
    assert!(check::accepted(&out, check::FLOOR, &test_keys(), &release_assets(&out, check::FLOOR)).unwrap_err().contains("not newer"));
    // and this release is newer, as 1.0.16 compares versions
    assert!(sprawl_install::newer(V, check::FLOOR));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The DLL from `sdk\`, when `tools\setup.ps1` has fetched it.
fn real_dll() -> Option<Vec<u8>> {
    std::fs::read(root().join(check::BOOTSTRAP_SOURCE)).ok()
}

#[test]
fn publish_checks_the_files_it_uploads_again() {
    let port = check::tests::port(V);
    // a folder whose list and signature are right, but whose program isn't the port
    let (dir, _cleanup) = scratch("publish-winui");
    let winui = check::tests::program(&[("FileVersion", V), ("ProductVersion", V), ("InternalName", "sprawl"), ("OriginalFilename", check::PROGRAM)]);
    let out = release_folder_with(&dir, &winui, &content(check::BOOTSTRAP));
    assert!(check::accepted(&out, V, &test_keys(), &release_assets(&out, V)).is_ok(), "1.0.16's rules alone would take it");
    assert!(publish_checks(&out, V, &test_keys(), &made()).unwrap_err().contains("not the port"));
    let _ = std::fs::remove_dir_all(&dir);
    // stand-in bytes for the program: not even a Windows program
    let (dir, _cleanup) = scratch("publish-fake");
    let out = release_folder(&dir);
    assert!(publish_checks(&out, V, &test_keys(), &made()).unwrap_err().contains("not a Windows program"));
    let _ = std::fs::remove_dir_all(&dir);
    // the port, and a DLL that isn't 1.0.16's
    let (dir, _cleanup) = scratch("publish-dll");
    let out = release_folder_with(&dir, &port, &content(check::BOOTSTRAP));
    assert!(publish_checks(&out, V, &test_keys(), &made()).unwrap_err().contains(check::BOOTSTRAP));
    let _ = std::fs::remove_dir_all(&dir);
    let Some(dll) = real_dll() else {
        eprintln!("no sdk\\ folder (tools\\setup.ps1): a release that publish takes was not checked");
        return;
    };
    let (dir, _cleanup) = scratch("publish-good");
    let out = release_folder_with(&dir, &port, &dll);
    let assets = publish_checks(&out, V, &test_keys(), &made()).unwrap();
    assert_eq!(assets, release_assets(&out, V));
    // changed after the build: the program, Setup, or a file gone
    let mut grown = port.clone();
    grown.push(0);
    std::fs::write(out.join(check::PROGRAM), &grown).unwrap();
    assert!(publish_checks(&out, V, &test_keys(), &made()).is_err(), "a program changed since the build");
    std::fs::write(out.join(check::PROGRAM), &port).unwrap();
    std::fs::write(out.join(setup_name(V)), b"another Setup").unwrap();
    assert!(publish_checks(&out, V, &test_keys(), &made()).is_err(), "a Setup changed since the build");
    std::fs::write(out.join(setup_name(V)), content(&setup_name(V))).unwrap();
    assert!(publish_checks(&out, V, &test_keys(), &made()).is_ok());
    // a hub.txt from another build, or that doesn't match this one, and notes that aren't
    // CHANGELOG.md's section as build makes it
    let good = std::fs::read_to_string(out.join(HUB_TXT)).unwrap();
    let setup = entry(&setup_name(V), &content(&setup_name(V)));
    for (what, hub) in [
        ("an older release's", hub_text("1.0.16", &FileEntry { name: setup_name("1.0.16"), ..setup.clone() }, &made().1)),
        ("another Setup's hash", good.replace(&setup.sha256, &"0".repeat(64))),
        ("an uppercase hash", good.replace(&setup.sha256, &setup.sha256.to_ascii_uppercase())),
        ("another size", good.replace(&format!("size: {}", setup.size), &format!("size: {}", setup.size + 1))),
        ("a per-user scope", good.replace("scope: machine", "scope: user")),
        ("other silent arguments", good.replace(HUB_SILENT, "/SILENT")),
        ("another notes line", good.replace("notes: notes", "notes: old notes")),
        ("an extra file", format!("{good}windows-x86_64.file: sprawl.exe\n")),
        ("no date", good.lines().filter(|l| !l.starts_with("date:")).map(|l| format!("{l}\n")).collect()),
    ] {
        std::fs::write(out.join(HUB_TXT), &hub).unwrap();
        assert!(publish_checks(&out, V, &test_keys(), &made()).is_err(), "hub.txt with {what} taken");
    }
    std::fs::write(out.join(HUB_TXT), &good).unwrap();
    assert!(publish_checks(&out, V, &test_keys(), &made()).is_ok());
    std::fs::write(out.join(NOTES_FILE), "- other notes").unwrap();
    assert!(publish_checks(&out, V, &test_keys(), &made()).unwrap_err().contains(NOTES_FILE), "notes.md not this build's");
    std::fs::write(out.join(NOTES_FILE), made().0).unwrap();
    std::fs::remove_file(out.join(HUB_TXT)).unwrap();
    assert!(publish_checks(&out, V, &test_keys(), &made()).is_err(), "hub.txt gone");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_release_is_created_as_the_latest() {
    let assets = [PathBuf::from("dist/v9.9.9/sprawl.exe")];
    let args: Vec<String> = release_create_args("v9.9.9", "0123", "9.9.9", Path::new("dist/v9.9.9/notes.md"), &assets).iter().map(|a| a.to_string_lossy().into_owned()).collect();
    assert!(args.iter().any(|a| a == "--latest"), "{args:?}");
    assert!(!args.iter().any(|a| a == "--draft" || a == "--prerelease"));
    let at = |s: &str| args.iter().position(|a| a == s).unwrap();
    assert_eq!((args[at("--target") + 1].as_str(), args[at("--notes-file") + 1].as_str()), ("0123", "dist/v9.9.9/notes.md"));
    assert_eq!(args.last().map(String::as_str), Some("dist/v9.9.9/sprawl.exe"));
}

#[test]
fn an_earlier_or_failed_build_leaves_nothing_to_publish() {
    use std::os::windows::fs::OpenOptionsExt;
    // build clears an earlier build of the version first, before anything else can fail (the
    // CHANGELOG read, the clean-tree check, the key, the speed guard, cargo): its first steps
    let src = include_str!("main.rs");
    let body = &src[src.find("\nfn build() {").unwrap()..];
    let at = |s: &str| body.find(s).unwrap_or_else(|| panic!("no {s}"));
    let first = at("clear(&out).unwrap_or_else");
    for later in ["let notes = notes(&v);", "require_clean_tree(", "load_key()", "speed_guard", "--message-format=json-render-diagnostics"] {
        assert!(first < at(later), "dist is cleared before {later}");
    }
    // an earlier build that publish would take, then a build at the same commit that fails at
    // its first step after the clearing: nothing there can be published
    let (dir, _cleanup) = scratch("put-early");
    let dll = real_dll();
    let out = release_folder_with(&dir, &check::tests::port(V), dll.as_deref().unwrap_or(b"no sdk"));
    std::fs::write(out.join(COMMIT), "0123456789abcdef0123456789abcdef01234567").unwrap();
    if dll.is_some() {
        assert!(publish_checks(&out, V, &test_keys(), &made()).is_ok(), "publish would take the earlier build");
    }
    clear(&out).unwrap();
    assert!(!out.exists() && publish_checks(&out, V, &test_keys(), &made()).is_err());
    let _ = std::fs::remove_dir_all(&dir);
    // a path Windows can't even be asked about is not taken for gone
    assert!(clear(&dir.join("bad\0name")).unwrap_err().contains("could not tell"));
    // the folder a build is made in is not in dist\
    assert!(!staging(V).starts_with("dist"), "{}", staging(V).display());
    let (dir, _cleanup) = scratch("put");
    let (out, stage) = (dir.join("dist").join(format!("v{V}")), dir.join("stage"));
    // an earlier build: its commit.txt and a file this one doesn't make
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join(COMMIT), "0123456789abcdef0123456789abcdef01234567").unwrap();
    std::fs::write(out.join("old.exe"), b"old").unwrap();
    std::fs::create_dir_all(&stage).unwrap();
    std::fs::write(stage.join("new.exe"), b"new").unwrap();
    put_in_place(&stage, &out).unwrap();
    assert!(!stage.exists());
    assert!(out.join("new.exe").is_file() && !out.join("old.exe").exists() && !out.join(COMMIT).exists());
    // a folder that can't be emptied (a file named to come before commit.txt held open):
    // commit.txt goes first, and the build stops
    std::fs::write(out.join(COMMIT), "0123456789abcdef0123456789abcdef01234567").unwrap();
    std::fs::write(out.join("a-held.exe"), b"held").unwrap();
    let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(out.join("a-held.exe")).unwrap();
    let e = clear(&out).unwrap_err();
    assert!(e.contains("could not be emptied"), "{e}");
    assert!(!out.join(COMMIT).exists(), "nothing there can be published");
    std::fs::create_dir_all(&stage).unwrap();
    assert!(put_in_place(&stage, &out).is_err());
    assert!(stage.exists(), "left for the build's bail, which removes it");
    // the bail's removal: what it can't remove, it says
    std::fs::write(stage.join("b-held.exe"), b"held").unwrap();
    let held_stage = std::fs::OpenOptions::new().read(true).share_mode(0).open(stage.join("b-held.exe")).unwrap();
    assert!(remove_stage(&stage).is_some_and(|said| said.contains("delete it before building again")));
    drop(held_stage);
    assert_eq!(remove_stage(&stage), None);
    drop(held);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The release `build` made, in `dist\v<version>`, taken by 1.0.16's updater with the real keys,
/// every file checked again as `publish` checks it. Run after `sprawl-release build`, unelevated:
/// `cargo test -p sprawl-release -- --ignored`.
#[test]
#[ignore]
fn the_built_release_is_taken_by_1_0_16s_updater() {
    sprawl_install_is_1_0_16s_own_code();
    assert!(unelevated(), "run this unelevated: elevated, 1.0.16's staging, swap and Setup download refuse before they check anything");
    let out = root().join("dist").join(format!("v{V}"));
    assert!(out.join(MANIFEST).is_file(), "no release in {}: run `sprawl-release build` first", out.display());
    // the notes as build makes them from this tree's CHANGELOG.md
    let log = std::fs::read_to_string(root().join("CHANGELOG.md")).unwrap();
    let section = super::section(&log, V);
    let notes = (notes_for_file(&section), one_line(&section));
    let m = check::verify_release(&out, V, &sprawl_install::PUBLIC_KEYS, &release_assets(&out, V), &release_check(&notes)).unwrap();
    check::check_bootstrap(&std::fs::read(out.join(check::BOOTSTRAP)).unwrap()).unwrap();
    check::check_program(&std::fs::read(out.join(check::PROGRAM)).unwrap(), V).unwrap();
    assert!(out.join(COMMIT).is_file());
    let (dir, _cleanup) = scratch("built");
    let avail = one_oh_sixteen_takes(&github_release(&out, V), &out, &dir, &sprawl_install::PUBLIC_KEYS).map_err(|(at, why)| format!("{at:?}: {why}")).unwrap();
    assert_eq!(avail.files.iter().map(|(f, _)| f.clone()).collect::<Vec<_>>(), m.files);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The recovery copy 1.0.16 leaves when it swaps 2.0 in, as 1.0.16 writes it: `recovery.json`
/// (old version 1.0.16, new version 2.0's, both bundles' names, sizes and hashes), its own two
/// files, README.txt and READY. 2.0's start retires it only when 2.0's bundle is the one in the
/// folder.
#[test]
fn the_recovery_copy_1_0_16_leaves_is_retired_by_2_0s_start() {
    if !unelevated() {
        coverage_lost("2.0's start retiring 1.0.16's recovery copy");
        return;
    }
    let (old_exe, old_dll) = (b"1.0.16's sprawl.exe".to_vec(), b"1.0.16's bootstrap".to_vec());
    let (new_exe, new_dll) = (content(check::PROGRAM), old_dll.clone());
    let record = |new_version: &str| {
        // 1.0.16's Record, field by field (recovery.rs, unchanged since): new_files is the old
        // bundle with each replacement put in, in the manifest's order
        let e = |name: &str, b: &[u8]| json!({"name": name, "sha256": sprawl_install::sha256_hex(b), "size": b.len()});
        serde_json::to_vec(&json!({
            "schema": 1,
            "old_version": check::FLOOR,
            "new_version": new_version,
            "old_files": [e(check::PROGRAM, &old_exe), e(check::BOOTSTRAP, &old_dll)],
            "new_files": [e(check::PROGRAM, &new_exe), e(check::BOOTSTRAP, &new_dll)],
        }))
        .unwrap()
    };
    let copy = |tag: &str, exe_now: &[u8], new_version: &str| -> (PathBuf, crate::TestCleanup) {
        let (app, cleanup) = scratch(tag);
        std::fs::write(app.join(check::PROGRAM), exe_now).unwrap();
        std::fs::write(app.join(check::BOOTSTRAP), &new_dll).unwrap();
        let rec = app.join(sprawl_install::recovery::DIRECTORY);
        std::fs::create_dir_all(&rec).unwrap();
        std::fs::write(rec.join("recovery.json"), record(new_version)).unwrap();
        std::fs::write(rec.join(check::PROGRAM), &old_exe).unwrap();
        std::fs::write(rec.join(check::BOOTSTRAP), &old_dll).unwrap();
        std::fs::write(rec.join("README.txt"), b"Sprawl update recovery\r\n").unwrap();
        std::fs::write(rec.join("READY"), b"Complete previous launch bundle\r\n").unwrap();
        (app, cleanup)
    };
    // 2.0 runs, its bundle in place: the recovery copy goes
    let (app, _cleanup) = copy("recovery-match", &new_exe, V);
    update_apply::startup_cleanup(Some(&app), None);
    assert!(!app.join(sprawl_install::recovery::DIRECTORY).exists(), "1.0.16's recovery copy retired");
    assert_eq!(std::fs::read(app.join(check::PROGRAM)).unwrap(), new_exe);
    let _ = std::fs::remove_dir_all(&app);
    // a program that isn't the bundle the record names: kept
    let (app, _cleanup) = copy("recovery-other", b"something else", V);
    update_apply::startup_cleanup(Some(&app), None);
    assert!(app.join(sprawl_install::recovery::DIRECTORY).join("recovery.json").exists(), "kept: the folder holds neither bundle");
    let _ = std::fs::remove_dir_all(&app);
    // a record for another version than the one running: kept
    let (app, _cleanup) = copy("recovery-version", &new_exe, "9.9.9");
    update_apply::startup_cleanup(Some(&app), None);
    assert!(app.join(sprawl_install::recovery::DIRECTORY).join("READY").exists(), "kept: not this version's update");
    let _ = std::fs::remove_dir_all(&app);
}

/// `path` as it was at the `v1.0.16` tag; None (said) where the tag isn't fetched. Under CI
/// (`CI` set) the tag must be there: ci.yml fetches it.
fn at_1_0_16(path: &str) -> Option<String> {
    let out = std::process::Command::new("git").current_dir(root()).args(["show", &format!("v1.0.16:{path}")]).output();
    match out {
        Ok(o) if o.status.success() => Some(String::from_utf8(o.stdout).unwrap().replace("\r\n", "\n")),
        _ if std::env::var_os("CI").is_some() => panic!("no v1.0.16 tag in this CI checkout: ci.yml must fetch it"),
        _ => {
            eprintln!("no v1.0.16 tag here (a shallow checkout?); {path} was not compared");
            None
        }
    }
}

fn now(path: &str) -> String {
    std::fs::read_to_string(root().join(path)).unwrap().replace("\r\n", "\n")
}

/// Compare original item text, including signatures, attributes and string literals. Parsing
/// identifies test modules anywhere among the items, even if strings or comments contain braces.
fn installer_items(src: &str, omit: impl Fn(&syn::Item) -> bool) -> Vec<&str> {
    use syn::spanned::Spanned;

    let file = syn::parse_file(src).expect("parse installer source");
    let inner_attrs = file.attrs.iter().map(|attr| &src[attr.span().byte_range()]);
    let items = file.items.iter().filter(|item| {
        let test_module = matches!(item, syn::Item::Mod(module) if module.attrs.iter().any(|attr| {
            attr.path().is_ident("cfg") && attr.parse_args::<syn::Ident>().is_ok_and(|arg| arg == "test")
        }));
        !test_module && !omit(item)
    }).map(|item| &src[item.span().byte_range()]);
    inner_attrs.chain(items).collect()
}

#[test]
fn test_modules_can_be_omitted_without_losing_runtime_items() {
    let src = r#"#![allow(dead_code)]
fn before() {}
#[cfg(test)]
mod update_tests {
    fn t() { let _ = "}"; /* { */ }
}
#[cfg(test)]
fn helper() {}
fn after() { let _ = "é {"; }
#[cfg(test)]
mod tests {}
"#;
    assert_eq!(installer_items(src, |_| false), [
        "#![allow(dead_code)]", "fn before() {}", "#[cfg(test)]\nfn helper() {}",
        r#"fn after() { let _ = "é {"; }"#,
    ]);
}

/// The new peer-review entry points and their private lifetime bookkeeping. The acceptance
/// harness calls `preflight` and `swap_in` directly and never invokes process enumeration or
/// stops another process. Neither of those functions calls into `processes`.
fn peer_review_item(item: &syn::Item) -> bool {
    match item {
        syn::Item::Struct(item) => item.ident == "FileTime" || item.ident == "UpdatePeer",
        syn::Item::Fn(item) => ["creation_time", "review_update_peers", "stop_reviewed_update_peers"]
            .iter().any(|name| item.sig.ident == *name),
        _ => false,
    }
}

/// Keep checking the legacy process helpers too. The old stop entry point now maps the same
/// PIDs, in order, to `(pid, None)`, so it always skips the new creation-time check. Compare
/// that exact wrapper and branch, and require the rest of the loop and its helpers to match.
fn with_peer_review_branch(then: &str) -> String {
    let stop = "fn stop_candidates(expected: &[u16], account: &str, current: u32, candidates: &[u32]) -> Result<usize, String> {";
    let wrapper = format!("{stop}\n    stop_selected(expected, account, current, candidates.iter().map(|&pid| (pid, None)))\n}}\n\n\
        fn stop_selected(expected: &[u16], account: &str, current: u32, candidates: impl IntoIterator<Item = (u32, Option<u64>)>) -> Result<usize, String> {{");
    then.replacen("    fn TerminateProcess(", "    fn GetProcessTimes(process: isize, created: *mut FileTime, exited: *mut FileTime, kernel: *mut FileTime, user: *mut FileTime) -> i32;\n    fn TerminateProcess(", 1)
        .replacen(stop, &wrapper, 1)
        .replacen("    for &pid in candidates {", "    for (pid, created) in candidates {", 1)
        .replacen("        if unsafe { TerminateProcess", "        if let Some(created) = created {\n            if creation_time(&process)? != created { continue; }\n        }\n        if unsafe { TerminateProcess", 1)
}

#[test]
fn sprawl_install_is_1_0_16s_own_code() {
    for file in ["manifest.rs", "setup.rs", "recovery.rs", "machine.rs", "processes.rs", "lib.rs"] {
        let path = format!("crates/sprawl-install/src/{file}");
        let then = at_1_0_16(&path).expect("fetch v1.0.16 to check the installer source");
        let then = match file {
            // Lifecycle is called by the front ends. The acceptance path calls the installer
            // primitives and the shared offer, stage, Setup download and cleanup functions.
            "lib.rs" => then.replacen("pub mod machine;\n", "pub mod machine;\npub mod lifecycle;\n", 1),
            "processes.rs" => with_peer_review_branch(&then),
            _ => then,
        };
        let current = now(&path);
        let expected = installer_items(&then, |_| false);
        let actual = installer_items(&current, |item| file == "processes.rs" && peer_review_item(item));
        for (item, (expected, actual)) in expected.iter().zip(&actual).enumerate() {
            assert_eq!(actual, expected, "{path} item {} changed since 1.0.16", item + 1);
        }
        assert_eq!(actual.len(), expected.len(), "{path} item count changed since 1.0.16");
    }
}

/// The body of the function whose line starts with `head`, without whitespace.
fn fn_body(src: &str, head: &str) -> String {
    let start = src.find(head).unwrap_or_else(|| panic!("no `{head}`"));
    let rest = &src[start..];
    let open = rest.find("{\n").unwrap();
    let close = rest.find("\n}\n").unwrap();
    rest[open + 1..close].chars().filter(|c| !c.is_whitespace()).collect()
}

/// `offer`, `stage` and `fetch_setup` in sprawl-shell are 1.0.16's `check` (after its request to
/// GitHub), `stage` and `fetch_setup`, but for what they are handed instead of reaching for it
/// themselves: the version, the keys, Setup's folder (and the download, which keeps its name).
#[test]
fn the_shared_update_steps_are_1_0_16s_line_for_line() {
    let Some(old) = at_1_0_16("crates/sprawl/src/update.rs") else { return };
    let (logic, apply) = (now("crates/sprawl-shell/src/update_logic.rs"), now("crates/sprawl-shell/src/update_apply.rs"));
    // (what, 1.0.16's body, the shared body, what is handed in now: 1.0.16's text -> today's)
    type Pair<'a> = (&'a str, String, String, &'a [(&'a str, &'a str)]);
    let pairs: [Pair; 3] = [
        (
            "check / offer",
            fn_body(&old, "\nfn check(any: bool)"),
            fn_body(&logic, "\npub fn offer("),
            &[(r#"letrel=get_json(&format!("https://api.github.com/repos/{REPO}/releases/latest"))?;"#, ""), ("current()", "current"), ("&PUBLIC_KEYS", "keys")],
        ),
        ("stage", fn_body(&old, "\nfn stage("), fn_body(&apply, "\npub fn stage("), &[]),
        (
            "fetch_setup",
            fn_body(&old, "\nfn fetch_setup("),
            fn_body(&apply, "\npub fn fetch_setup("),
            &[("setup_parent().ok_or(", "parent.ok_or("), ("create_dir_all(&parent)", "create_dir_all(parent)"), ("directory(&parent)", "directory(parent)")],
        ),
    ];
    for (what, then, now, handed_in) in pairs {
        let mut then = then;
        for (from, to) in handed_in {
            assert!(then.contains(from), "{what}: 1.0.16's has no {from}");
            then = then.replace(from, to);
        }
        let same = then.chars().zip(now.chars()).take_while(|(a, b)| a == b).count();
        let near = |s: &str| s.chars().skip(same).take(60).collect::<String>();
        assert!(then == now, "{what} is no longer 1.0.16's; they part at: ...{}... vs ...{}...", near(&then), near(&now));
    }
}

/// The `[section]`s of an Inno script: each name with its lines that aren't comments or blank.
fn sections(iss: &str) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for line in iss.lines().map(str::trim) {
        if line.starts_with('[') && line.ends_with(']') {
            out.push((line.to_string(), Vec::new()));
        } else if !line.is_empty() && !line.starts_with(';') && !line.starts_with("{ ") {
            if let Some((_, lines)) = out.last_mut() {
                lines.push(line.to_string());
            }
        }
    }
    out
}

/// Setup (`installer/sprawl.iss`) keeps what installed copies of 1.0.16 count on when they run
/// it to update: the same AppId (so the same installation and Apps entry, `Sprawl_is1`), the
/// same folder right inside Program Files (what makes a copy "for all users"), closing the
/// running copies, every program file, the name the manifest's Setup entry has, and starting
/// `sprawl.exe --from-setup` as the user after a silent update with `/RESTARTSPRAWL`. Its
/// `[Setup]`, `[Files]`, `[Run]` and `[Code]` are 1.0.16's line for line (comments aside).
#[test]
fn setup_keeps_what_1_0_16_counts_on() {
    let iss = now("installer/sprawl.iss");
    let lines: Vec<&str> = iss.lines().map(str::trim).collect();
    for want in ["AppId=Sprawl", r"DefaultDirName={autopf}\Sprawl", "UsePreviousAppDir=no", "CloseApplications=yes", "PrivilegesRequired=admin", "OutputBaseFilename=Sprawl-Setup-{#AppVersion}"] {
        assert!(lines.contains(&want), "sprawl.iss lost {want}");
    }
    assert_eq!(setup_name("2.0.0"), "Sprawl-Setup-2.0.0.exe", "the manifest's Setup is the file Inno makes");
    for name in FILES {
        let source = format!(r#"Source: "{{#SourceDir}}\{name}"; DestDir: "{{app}}"; Flags: ignoreversion"#);
        assert!(lines.contains(&source.as_str()), "sprawl.iss doesn't install {name}");
    }
    let restart = r#"Filename: "{app}\sprawl.exe"; Parameters: "--from-setup"; Flags: nowait runasoriginaluser; Check: RestartWanted"#;
    assert!(lines.contains(&restart), "the restart after an update");
    assert!(iss.contains("Pos('/RESTARTSPRAWL', Uppercase(GetCmdTail))"));
    // the arguments an update runs Setup with (1.0.16's and 2.0's)
    for arg in ["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/CLOSEAPPLICATIONS", "/RESTARTSPRAWL"] {
        assert!(update_apply::SETUP_ARGS.split(' ').any(|a| a == arg), "{arg}");
    }
    assert!(!iss.contains("Windows App Runtime 1.8"), "2.0 needs no App Runtime: Setup doesn't speak of it");
    let Some(then) = at_1_0_16("installer/sprawl.iss") else { return };
    // lines of these sections 2.0 has changed on purpose (none so far: only comments)
    const CHANGED: [&str; 0] = [];
    let keep = |s: Vec<(String, Vec<String>)>| -> Vec<(String, Vec<String>)> {
        s.into_iter()
            .filter(|(name, _)| ["[Setup]", "[Files]", "[Run]", "[Code]"].contains(&name.as_str()))
            .map(|(name, lines)| (name, lines.into_iter().filter(|l| !CHANGED.contains(&l.as_str())).collect()))
            .collect()
    };
    let (then, now) = (keep(sections(&then)), keep(sections(&iss)));
    assert_eq!(then.len(), 4);
    assert_eq!(then.iter().map(|s| &s.0).collect::<Vec<_>>(), now.iter().map(|s| &s.0).collect::<Vec<_>>());
    for ((name, was), (_, is)) in then.iter().zip(&now) {
        assert_eq!(was, is, "{name} changed since 1.0.16");
    }
}
