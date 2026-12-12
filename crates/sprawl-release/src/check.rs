//! What `build` checks: that the program it ships is the port at this version, that the
//! bootstrap DLL is the one 1.0.16 shipped, and, once everything is written and signed, that the
//! release folder is one 1.0.16's updater takes (`accepted`).
//!
//! 1.0.16's updater is the floor every 2.x release has to meet: it is what users on 1.0.16 run
//! to get 2.0. Its rules are in `sprawl_install::manifest` (unchanged since 1.0.16) and in
//! 1.0.16's `crates/sprawl/src/update.rs` (`check`, `stage`, `fetch_setup`), which moved
//! unchanged to `sprawl_shell::update_logic::offer` and `sprawl_shell::update_apply`.
//! `accept_tests.rs` runs those functions themselves on what this tool writes.

use std::path::{Path, PathBuf};

use sprawl_install::{newer, setup_name, sha256_hex, verify, Manifest, FILES, MANIFEST, SIGNATURE};

/// The program every installed copy runs: 1.0.16's `verify` and `check_staged` want this exact,
/// lowercase name in the list, Setup installs it, and the shortcut, "Scan with Sprawl" and the
/// scheduled task start it.
pub const PROGRAM: &str = "sprawl.exe";

/// The package whose program is released (the port), as its version block's `InternalName`
/// says (`crates/sprawl-next/build.rs`). WinUI's says `sprawl`.
pub const PORT_PACKAGE: &str = "sprawl-next";

/// The Windows App Runtime's bootstrap DLL. The port doesn't load it, but it stays in every
/// release: `sprawl_install::FILES` names it, so a per-user copy's swap (1.0.16's and 2.0's
/// alike) pins it in the program's folder before it changes anything and records it in the
/// recovery copy, and fails if it isn't there.
pub const BOOTSTRAP: &str = "Microsoft.WindowsAppRuntime.Bootstrap.dll";

/// Where `tools/setup.ps1` puts it (the Windows App SDK Foundation 1.8 package; the same
/// version as `crates/sprawl/build.rs`), from the repository root.
pub const BOOTSTRAP_SOURCE: &str = r"sdk\microsoft.windowsappsdk.foundation-1.8.260803002\x\runtimes\win-x64\native\Microsoft.WindowsAppRuntime.Bootstrap.dll";

/// The DLL 1.0.16 shipped (its `sprawl-update.json`): 2.0 ships the very same file, so a copy
/// updated by swap keeps byte for byte what it had.
pub const BOOTSTRAP_SHA256: &str = "280275d5c4d509e85e394ff99bfb271fb0d6426718b1fa0913dce5888f847d14";
pub const BOOTSTRAP_SIZE: u64 = 399_712;

/// The most 1.0.16 downloads of one file (`fetch`'s `512 << 20`), of the manifest (`1 << 20`)
/// and of its signature (`4 << 10`).
pub const FILE_MAX: u64 = 512 << 20;
pub const MANIFEST_MAX: u64 = 1 << 20;
pub const SIGNATURE_MAX: u64 = 4 << 10;

/// GitHub's answer about the release, which carries the release text, may be at most 4 MB to
/// 1.0.16 (`get_json`). The text is `notes.md`, which `build` cuts at 64 KiB (`notes_for_file`):
/// the same limit here, far under 4 MB.
pub const NOTES_MAX: u64 = crate::NOTES_MAX as u64;

/// The version the release must be newer than.
pub const FLOOR: &str = "1.0.16";

/// The value of `key` in a program's version block (`StringFileInfo`, UTF-16), if it has one.
/// Each entry is the key, its NUL, at most one WORD of padding, then the value and its NUL.
pub fn version_value(exe: &[u8], key: &str) -> Option<String> {
    let needle: Vec<u8> = key.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    let word = |i: usize| exe.get(i..i + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let mut from = 0;
    while let Some(at) = exe.get(from..)?.windows(needle.len()).position(|w| w == needle.as_slice()) {
        let mut i = from + at + needle.len();
        if word(i) == Some(0) {
            i += 2;
        }
        let mut units = Vec::new();
        while let Some(u) = word(i) {
            if u == 0 || units.len() > 260 {
                break;
            }
            units.push(u);
            i += 2;
        }
        if word(i) == Some(0) && !units.is_empty() {
            return String::from_utf16(&units).ok();
        }
        from += at + 1;
    }
    None
}

/// `IMAGE_FILE_MACHINE_AMD64`: the only machine Setup installs for (`x64compatible`).
pub const MACHINE_X64: u16 = 0x8664;

/// A PE image for x64: `MZ`, the real `PE\0\0` signature at `e_lfanew` (the DWORD at 0x3C), and
/// the COFF header's Machine after it.
pub fn check_pe_x64(exe: &[u8]) -> Result<(), String> {
    if !exe.starts_with(b"MZ") {
        return Err(format!("{PROGRAM} is not a Windows program (no MZ header)"));
    }
    let at = exe.get(0x3C..0x40).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize).ok_or(format!("{PROGRAM} is cut short"))?;
    if at < 0x40 || exe.get(at..at.saturating_add(4)) != Some(b"PE\0\0".as_slice()) {
        return Err(format!("{PROGRAM} is not a Windows program (no PE header where its MZ header points)"));
    }
    let machine = exe.get(at + 4..at + 6).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap_or(0);
    if machine != MACHINE_X64 {
        return Err(format!("{PROGRAM} is not built for x64 (machine {machine:#06x})"));
    }
    Ok(())
}

/// The port's `sprawl.exe` at version `v`: an x64 Windows program whose version block says
/// `sprawl.exe`, the port's package and `v`, and that doesn't start the Windows App Runtime
/// (WinUI's program does: `MddBootstrapInitialize`).
pub fn check_program(exe: &[u8], v: &str) -> Result<(), String> {
    check_pe_x64(exe)?;
    let said = |key: &str| version_value(exe, key);
    let Some(name) = said("OriginalFilename") else {
        return Err(format!("{PROGRAM} has no version block (built without the Windows SDK's rc.exe?): it would have no icon or version, and can't be checked"));
    };
    if name != PROGRAM {
        return Err(format!("{PROGRAM}'s version block says it is {name}, not {PROGRAM}"));
    }
    match said("InternalName") {
        Some(n) if n == PORT_PACKAGE => {}
        other => return Err(format!("{PROGRAM} is not the port's program (its version block says {other:?}, not {PORT_PACKAGE:?}): build it with -p {PORT_PACKAGE}")),
    }
    for key in ["FileVersion", "ProductVersion"] {
        let got = said(key);
        if got.as_deref() != Some(v) {
            return Err(format!("{PROGRAM}'s {key} is {got:?}, not this release's {v}: build it again from this tree"));
        }
    }
    if exe.windows(22).any(|w| w == b"MddBootstrapInitialize") {
        return Err(format!("{PROGRAM} starts the Windows App Runtime: it is the WinUI front end, not the port"));
    }
    if let Some(dll) = dynamic_crt(exe) {
        return Err(format!("{PROGRAM} needs {dll}: it would not start on a Windows without the VC++ redistributable (build it with +crt-static)"));
    }
    Ok(())
}

/// The first C-runtime DLL the program names (an import), if any: a release links it statically.
fn dynamic_crt(exe: &[u8]) -> Option<&'static str> {
    const DLLS: [&str; 4] = ["vcruntime140.dll", "vcruntime140_1.dll", "msvcp140.dll", "api-ms-win-crt-"];
    DLLS.into_iter().find(|d| exe.windows(d.len()).any(|w| w.eq_ignore_ascii_case(d.as_bytes())))
}

/// The bootstrap DLL is the one 1.0.16 shipped.
pub fn check_bootstrap(dll: &[u8]) -> Result<(), String> {
    if dll.len() as u64 != BOOTSTRAP_SIZE || sha256_hex(dll) != BOOTSTRAP_SHA256 {
        return Err(format!("{BOOTSTRAP} is not the one 1.0.16 shipped (SHA-256 {BOOTSTRAP_SHA256}); run tools\\setup.ps1 for the Windows App SDK 1.8 packages"));
    }
    Ok(())
}

/// Where `build` takes each of `FILES` from: the program where cargo said it put it
/// (`program`, from [`exe_from_cargo`]), the DLL from `sdk\` under the repository `root`.
pub fn source(name: &str, program: &Path, root: &Path) -> Result<PathBuf, String> {
    match name {
        PROGRAM => Ok(program.to_path_buf()),
        BOOTSTRAP => Ok(root.join(BOOTSTRAP_SOURCE)),
        other => Err(format!("this tool doesn't know where {other} comes from (sprawl_install::FILES changed?)")),
    }
}

/// The bytes of `name` from `from` ([`source`]), with what to do when it isn't there.
pub fn read_source(name: &str, from: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(from).map_err(|e| match name {
        BOOTSTRAP if e.kind() == std::io::ErrorKind::NotFound => {
            format!("{BOOTSTRAP} is not at {}: run tools\\setup.ps1 first (it fetches the Windows App SDK 1.8 packages into sdk\\)", from.display())
        }
        _ => format!("{name} ({}): {e}", from.display()),
    })
}

/// The program cargo built for bin `bin`, from its `--message-format=json` lines on stdout (the
/// `compiler-artifact` message whose target is that bin, and its `executable`).
/// More than one program of that name (two packages, two folders) is refused: which one would
/// ship is not this tool's guess.
pub fn exe_from_cargo(stdout: &str, bin: &str) -> Result<PathBuf, String> {
    let mut found: Vec<PathBuf> = Vec::new();
    for line in stdout.lines().filter(|l| l.starts_with('{')) {
        let Ok(m) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        let is_bin = m["target"]["kind"].as_array().is_some_and(|k| k.iter().any(|k| k == "bin"));
        if m["reason"] == "compiler-artifact" && m["target"]["name"] == bin && is_bin {
            if let Some(exe) = m["executable"].as_str().map(PathBuf::from) {
                if !found.contains(&exe) {
                    found.push(exe);
                }
            }
        }
    }
    match found.len() {
        0 => Err(format!("cargo didn't say where it built the program `{bin}`")),
        1 => Ok(found.remove(0)),
        _ => Err(format!("cargo built more than one program `{bin}` ({}): which one ships is not this tool's guess", found.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", "))),
    }
}

/// `check_program` or `check_bootstrap`, by name.
pub fn check_file(name: &str, bytes: &[u8], v: &str) -> Result<(), String> {
    match name {
        PROGRAM => check_program(bytes, v),
        BOOTSTRAP => check_bootstrap(bytes),
        other => Err(format!("this tool can't check {other}")),
    }
}

fn read_at_most(p: &Path, max: u64) -> Result<Vec<u8>, String> {
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let len = std::fs::metadata(p).map_err(|e| format!("the release has no {name} ({e})"))?.len();
    if len > max {
        return Err(format!("{name} is {len} bytes; 1.0.16 takes at most {max}"));
    }
    std::fs::read(p).map_err(|e| format!("{name}: {e}"))
}

/// Whether the release in `out` (version `v`, uploaded as `assets`) is one 1.0.16's updater
/// takes, by its rules (1.0.16's `check`, `stage` and `fetch_setup`), with the signature checked
/// by its own `verify` against `keys`:
///
/// - the manifest at most 1 MiB and its signature at most 4 KiB, both among the assets, signed;
/// - the manifest's version is `v` (the tag, without its `v`), and newer than 1.0.16;
/// - every listed file, `sprawl.exe` (exactly) and every one of `FILES` among them, is an asset
///   whose size and lowercase SHA-256 match, at most 512 MiB;
/// - the Setup entry is there, named `Sprawl-Setup-<v>.exe`, and its asset matches the same way;
/// - the release text leaves GitHub's answer well under 4 MB.
///
/// That the release is published as the latest, and not a draft or a prerelease, is
/// `publish`'s: `gh release create` without `--draft` or `--prerelease`.
pub fn accepted(out: &Path, v: &str, keys: &[[u8; 32]], assets: &[PathBuf]) -> Result<Manifest, String> {
    let asset = |name: &str| -> Result<PathBuf, String> {
        assets.iter().find(|p| p.file_name().is_some_and(|n| n == name)).cloned().ok_or(format!("the release has no {name}"))
    };
    let manifest = read_at_most(&asset(MANIFEST)?, MANIFEST_MAX)?;
    let sig = read_at_most(&asset(SIGNATURE)?, SIGNATURE_MAX)?;
    let m = verify(&manifest, &sig, keys)?;
    if m.version != v {
        return Err(format!("the release says {v} but its files say {}", m.version));
    }
    if !newer(&m.version, FLOOR) {
        return Err(format!("{} is not newer than {FLOOR}, so 1.0.16 would never offer it", m.version));
    }
    if !m.files.iter().any(|f| f.name == PROGRAM) {
        return Err(format!("the update has no {PROGRAM}"));
    }
    for name in FILES {
        if !m.files.iter().any(|f| f.name == name) {
            return Err(format!("the update lists no {name}: a per-user copy's swap needs it"));
        }
    }
    let setup = m.setup.clone().ok_or("this release has no Setup Sprawl can check: every copy installed for all users would refuse it")?;
    if setup.name != setup_name(v) {
        return Err(format!("the release's Setup is {}, not {}", setup.name, setup_name(v)));
    }
    for f in m.files.iter().chain([&setup]) {
        let bytes = read_at_most(&asset(&f.name)?, FILE_MAX)?;
        if bytes.len() as u64 != f.size || sha256_hex(&bytes) != f.sha256 {
            return Err(format!("{} doesn't match its entry (size {} and SHA-256 {}, which 1.0.16 compares as lowercase text)", f.name, f.size, f.sha256));
        }
    }
    let notes = std::fs::metadata(out.join(crate::NOTES_FILE)).map_err(|e| format!("{}: {e}", crate::NOTES_FILE))?.len();
    if notes > NOTES_MAX {
        return Err(format!("{} is {notes} bytes, too long for the release text", crate::NOTES_FILE));
    }
    Ok(m)
}

/// What the release's text files must say, besides what 1.0.16 checks: notes.md as `build`
/// makes it from CHANGELOG.md's section, and what the release tool hands the hub.txt script.
pub struct Expected<'a> {
    /// notes.md, exactly (`notes_for_file` of the section).
    pub notes_md: &'a str,
    /// Hub's one line (`one_line` of the section), before the script's clean-up.
    pub hub_line: &'a str,
    pub notes_file: &'a str,
    pub hub_silent: &'a str,
    pub hub_txt: &'a str,
    pub exe: &'a str,
    pub uninstall: &'a str,
}

/// Everything about the release in `out` that `publish` uploads (`assets`) and 1.0.16, Setup and
/// Hub rely on, checked on the files themselves: [`accepted`], every asset there, each of
/// `FILES` the port's program at `v` or the DLL 1.0.16 shipped, notes.md as `build` makes it,
/// and hub.txt ([`check_hub`]). `build` runs it last and `publish` again just before the upload.
pub fn verify_release(out: &Path, v: &str, keys: &[[u8; 32]], assets: &[PathBuf], expected: &Expected<'_>) -> Result<Manifest, String> {
    if let Some(missing) = assets.iter().find(|p| !p.is_file()) {
        return Err(format!("{} is not there", missing.display()));
    }
    let m = accepted(out, v, keys, assets)?;
    for name in FILES {
        let bytes = std::fs::read(out.join(name)).map_err(|e| format!("{name}: {e}"))?;
        check_file(name, &bytes, v)?;
    }
    let notes = std::fs::read(out.join(expected.notes_file)).map_err(|e| format!("{}: {e}", expected.notes_file))?;
    if notes != expected.notes_md.as_bytes() {
        return Err(format!("{} is not CHANGELOG.md's section for {v} as this build makes it", expected.notes_file));
    }
    let setup = m.setup.clone().ok_or("no Setup entry")?;
    let hub = std::fs::read_to_string(out.join(expected.hub_txt)).map_err(|e| format!("{}: {e}", expected.hub_txt))?;
    check_hub(&hub, v, &setup, expected).map_err(|e| format!("{}: {e}", expected.hub_txt))?;
    Ok(m)
}

/// The notes line as tools/write-hub-txt.ps1 writes it: runs of control characters become one
/// space, then the ends are trimmed.
fn hub_notes(line: &str) -> String {
    let mut out = String::new();
    let mut in_run = false;
    for c in line.chars() {
        if c.is_control() {
            if !in_run {
                out.push(' ');
            }
            in_run = true;
        } else {
            out.push(c);
            in_run = false;
        }
    }
    out.trim().to_string()
}

/// hub.txt, read line by line (`key: value`, tools/write-hub-txt.ps1), against release `v` and its
/// Setup's entry `setup` (its name, lowercase SHA-256 and size, as the script computes them from
/// the same file): every key the script writes for this release, with these values, and no
/// other key. `date` may be any day.
pub fn check_hub(text: &str, v: &str, setup: &sprawl_install::FileEntry, e: &Expected<'_>) -> Result<(), String> {
    const P: &str = "windows-x86_64";
    let url = format!("https://github.com/{}/releases/download/v{v}/{}", sprawl_install::REPO, setup.name);
    let want: Vec<(String, String)> = [
        ("hub".to_string(), "1".to_string()),
        ("app".into(), "sprawl".into()),
        ("version".into(), v.to_string()),
        ("notes".into(), hub_notes(e.hub_line)),
        ("notes.file".into(), e.notes_file.to_string()),
        (format!("{P}.kind"), "setup".into()),
        (format!("{P}.exe"), e.exe.to_string()),
        (format!("{P}.uninstall"), e.uninstall.to_string()),
        (format!("{P}.setup"), setup.name.clone()),
        (format!("{P}.setup.url"), url),
        (format!("{P}.setup.sha256"), setup.sha256.clone()),
        (format!("{P}.setup.size"), setup.size.to_string()),
        (format!("{P}.setup.silent"), e.hub_silent.to_string()),
        (format!("{P}.setup.scope"), "machine".into()),
    ]
    .into_iter()
    .collect();
    let mut seen: Vec<String> = Vec::new();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let (k, val) = line.split_once(": ").ok_or(format!("a line that isn't `key: value`: {line:?}"))?;
        if seen.iter().any(|s| s == k) {
            return Err(format!("{k} is there twice"));
        }
        seen.push(k.to_string());
        if k == "date" {
            let d = val.as_bytes();
            if !(d.len() == 10 && d[4] == b'-' && d[7] == b'-' && val.chars().filter(|c| c.is_ascii_digit()).count() == 8) {
                return Err(format!("date {val:?} is not YYYY-MM-DD"));
            }
            continue;
        }
        match want.iter().find(|(wk, _)| wk == k) {
            Some((_, wv)) if wv == val => {}
            Some((_, wv)) => return Err(format!("{k} says {val:?}, not {wv:?}")),
            None => return Err(format!("{k} is not something this release has")),
        }
    }
    if let Some((k, _)) = want.iter().find(|(k, _)| !seen.contains(k)) {
        return Err(format!("{k} is missing"));
    }
    if !seen.iter().any(|k| k == "date") {
        return Err("date is missing".into());
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A version block's string entry as rc.exe writes it: lengths, type, the key and its NUL,
    /// padding to a DWORD, the value and its NUL.
    fn entry(key: &str, value: &str) -> Vec<u8> {
        let wide = |s: &str| -> Vec<u8> { s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect() };
        let mut b = vec![0u8; 6];
        b.extend(wide(key));
        while !b.len().is_multiple_of(4) {
            b.push(0);
        }
        b.extend(wide(value));
        while !b.len().is_multiple_of(4) {
            b.push(0);
        }
        b
    }

    /// The headers of an x64 PE image: `MZ`, `e_lfanew` at 0x3C pointing at 0x40, `PE\0\0`
    /// there and the machine after it.
    pub(crate) fn pe(machine: u16) -> Vec<u8> {
        let mut exe = vec![0u8; 0x40];
        exe[..2].copy_from_slice(b"MZ");
        exe[0x3C..0x40].copy_from_slice(&0x40u32.to_le_bytes());
        exe.extend(b"PE\0\0");
        exe.extend(machine.to_le_bytes());
        exe.extend(b" a program's code and data");
        exe
    }

    pub(crate) fn program(pairs: &[(&str, &str)]) -> Vec<u8> {
        let mut exe = pe(MACHINE_X64);
        while !exe.len().is_multiple_of(4) {
            exe.push(0);
        }
        for (k, v) in pairs {
            exe.extend(entry(k, v));
        }
        exe
    }

    pub(crate) fn port(v: &str) -> Vec<u8> {
        program(&[("FileDescription", "Sprawl disk space analyser"), ("FileVersion", v), ("ProductVersion", v), ("InternalName", PORT_PACKAGE), ("OriginalFilename", PROGRAM)])
    }

    #[test]
    fn a_version_block_is_read_with_and_without_padding() {
        // "FileVersion" ends off a DWORD (padding follows); "ProductVersion" ends on one (none)
        let exe = program(&[("FileVersion", "2.0.0"), ("ProductVersion", "2.0.0"), ("InternalName", "sprawl-next")]);
        assert_eq!(version_value(&exe, "FileVersion").as_deref(), Some("2.0.0"));
        assert_eq!(version_value(&exe, "ProductVersion").as_deref(), Some("2.0.0"));
        assert_eq!(version_value(&exe, "InternalName").as_deref(), Some("sprawl-next"));
        assert_eq!(version_value(&exe, "OriginalFilename"), None);
        // a key that only appears as text elsewhere, with no value after it, is passed over
        let mut two = "FileVersion".encode_utf16().chain([0, 0, 0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
        two.extend(&exe);
        assert_eq!(version_value(&two, "FileVersion").as_deref(), Some("2.0.0"));
    }

    #[test]
    fn only_the_ports_program_at_this_version_is_shipped() {
        assert_eq!(check_program(&port("2.0.0"), "2.0.0"), Ok(()));
        // another version
        assert!(check_program(&port("1.0.16"), "2.0.0").unwrap_err().contains("FileVersion"));
        // WinUI's program, as crates/sprawl/build.rs writes its block
        let winui = program(&[("FileVersion", "2.0.0"), ("ProductVersion", "2.0.0"), ("InternalName", "sprawl"), ("OriginalFilename", "sprawl-winui.exe")]);
        assert!(check_program(&winui, "2.0.0").is_err());
        let renamed = program(&[("FileVersion", "2.0.0"), ("ProductVersion", "2.0.0"), ("InternalName", "sprawl"), ("OriginalFilename", PROGRAM)]);
        assert!(check_program(&renamed, "2.0.0").unwrap_err().contains("not the port"));
        // the port's block, but WinUI's start-up in it
        let mut mixed = port("2.0.0");
        mixed.extend(b"MddBootstrapInitialize");
        assert!(check_program(&mixed, "2.0.0").unwrap_err().contains("WinUI"));
        // no version block at all (no rc.exe), or not a program
        assert!(check_program(&pe(MACHINE_X64), "2.0.0").unwrap_err().contains("no version block"));
        assert!(check_program(&port("2.0.0")[2..], "2.0.0").is_err());
        let mut dynamic = port("2.0.0");
        dynamic.extend_from_slice(b"\0VCRUNTIME140.dll\0");
        assert!(check_program(&dynamic, "2.0.0").unwrap_err().contains("redistributable"));
        let mut ucrt = port("2.0.0");
        ucrt.extend_from_slice(b"\0api-ms-win-crt-runtime-l1-1-0.dll\0");
        assert!(check_program(&ucrt, "2.0.0").unwrap_err().contains("redistributable"));
    }

    #[test]
    fn the_program_is_a_real_x64_pe_image() {
        assert_eq!(check_pe_x64(&pe(MACHINE_X64)), Ok(()));
        // MZ and the port's version block, but no PE header where e_lfanew points
        let mut fake = b"MZ just code".to_vec();
        fake.extend(&port("2.0.0")[0x46..]);
        assert!(version_value(&fake, "InternalName").is_some());
        assert!(check_program(&fake, "2.0.0").unwrap_err().contains("no PE header"));
        let mut moved = port("2.0.0");
        moved[0x3C..0x40].copy_from_slice(&0x44u32.to_le_bytes());
        assert!(check_program(&moved, "2.0.0").unwrap_err().contains("no PE header"));
        let mut far = port("2.0.0");
        far[0x3C..0x40].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(check_program(&far, "2.0.0").is_err());
        // x86 and ARM64 images
        for machine in [0x014c, 0xAA64] {
            let mut other = port("2.0.0");
            other[0x44..0x46].copy_from_slice(&u16::to_le_bytes(machine));
            assert!(check_program(&other, "2.0.0").unwrap_err().contains("x64"), "{machine:#x}");
        }
    }

    #[test]
    fn the_program_is_where_cargo_says_it_built_it() {
        let lines = [
            r#"{"reason":"compiler-artifact","target":{"kind":["lib"],"name":"sprawl_core"},"executable":null}"#,
            r#"{"reason":"compiler-artifact","target":{"kind":["custom-build"],"name":"build-script-build"},"executable":null}"#,
            "warning: not JSON",
            r#"{"reason":"compiler-artifact","target":{"kind":["bin"],"name":"sprawl"},"executable":"D:\\x\\release\\sprawl.exe"}"#,
            r#"{"reason":"build-finished","success":true}"#,
        ]
        .join("\n");
        assert_eq!(exe_from_cargo(&lines, "sprawl").unwrap(), PathBuf::from(r"D:\x\release\sprawl.exe"));
        // the same program said twice is one; two programs of that name are refused
        let twice = format!("{lines}\n{}", lines.lines().nth(3).unwrap());
        assert!(exe_from_cargo(&twice, "sprawl").is_ok());
        let two = format!("{lines}\n{}", r#"{"reason":"compiler-artifact","target":{"kind":["bin"],"name":"sprawl"},"executable":"D:\\y\\release\\sprawl.exe"}"#);
        assert!(exe_from_cargo(&two, "sprawl").unwrap_err().contains("more than one"));
        assert!(exe_from_cargo(&lines, "sprawl-winui").is_err());
        assert!(exe_from_cargo(r#"{"reason":"build-finished","success":true}"#, "sprawl").is_err());
    }

    #[test]
    fn a_missing_bootstrap_dll_says_to_run_setup_ps1() {
        let e = read_source(BOOTSTRAP, Path::new(r"C:\nowhere\sdk\Microsoft.WindowsAppRuntime.Bootstrap.dll")).unwrap_err();
        assert!(e.contains(r"tools\setup.ps1"), "{e}");
        assert!(!read_source(PROGRAM, Path::new(r"C:\nowhere\sprawl.exe")).unwrap_err().contains("setup.ps1"));
    }

    #[test]
    fn only_1_0_16s_bootstrap_dll_is_shipped() {
        assert!(check_bootstrap(b"another dll").is_err());
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
        match std::fs::read(root.join(BOOTSTRAP_SOURCE)) {
            Ok(dll) => assert_eq!(check_bootstrap(&dll), Ok(())),
            Err(_) => eprintln!("no sdk\\ folder (tools\\setup.ps1); the real DLL was not checked"),
        }
    }

    #[test]
    fn every_released_file_has_a_source_and_a_check() {
        let (program, root) = (Path::new("target/dist/release/sprawl.exe"), Path::new("repo"));
        for name in FILES {
            assert!(source(name, program, root).is_ok(), "{name}");
            assert!(check_file(name, b"", "2.0.0").is_err(), "{name}");
        }
        assert_eq!(source(PROGRAM, program, root).unwrap(), program);
        assert!(source("other.dll", program, root).is_err());
        assert!(FILES.contains(&PROGRAM) && FILES.contains(&BOOTSTRAP));
    }
}
