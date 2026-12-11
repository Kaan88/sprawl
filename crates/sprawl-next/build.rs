//! Build script: embeds the app icon (resource 1) and a version block, so Explorer, the taskbar
//! and the file's Properties show them, as `crates/sprawl/build.rs` does for the WinUI front
//! end. Without the Windows SDK's rc.exe the program builds with no icon and a warning (and
//! `sprawl-release build` refuses it).
//!
//! The version block is also how `sprawl-release` knows the program it ships is this one, at
//! this version: `OriginalFilename` is `sprawl.exe` (the name every installed copy runs),
//! `InternalName` is this package's name (WinUI's says `sprawl`), and `FileVersion` and
//! `ProductVersion` are the workspace version.

use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let ico = manifest.join("..").join("..").join("assets").join("sprawl.ico");
    println!("cargo:rerun-if-changed={}", ico.display());
    let v = env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let n: Vec<u32> = v.split(['.', '-']).take(3).map(|p| p.parse().unwrap_or(0)).collect();
    let (a, b, c) = (n.first().copied().unwrap_or(0), n.get(1).copied().unwrap_or(0), n.get(2).copied().unwrap_or(0));
    let rc = format!(
        r#"1 ICON "{ico}"
3 24 "{common}"
1 VERSIONINFO
FILEVERSION {a},{b},{c},0
PRODUCTVERSION {a},{b},{c},0
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "FileDescription", "Sprawl disk space analyser"
      VALUE "ProductName", "Sprawl"
      VALUE "FileVersion", "{v}"
      VALUE "ProductVersion", "{v}"
      VALUE "InternalName", "{name}"
      VALUE "OriginalFilename", "sprawl.exe"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#,
        ico = ico.display().to_string().replace('\\', "\\\\"),
        common = common_controls_manifest().display().to_string().replace('\\', "\\\\"),
        name = env::var("CARGO_PKG_NAME").unwrap_or_default(),
    );
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR")).join("sprawl-next.rc");
    fs::write(&out, rc).expect("write sprawl-next.rc");
    let Some(rc_exe) = find_rc() else {
        println!("cargo:warning=rc.exe (Windows SDK) not found; the program will have no icon");
        return;
    };
    let res = out.with_extension("res");
    let ok = std::process::Command::new(&rc_exe).arg("/nologo").arg("/fo").arg(&res).arg(&out).status().is_ok_and(|s| s.success());
    if ok {
        println!("cargo:rustc-link-arg-bins={}", res.display());
    } else {
        println!("cargo:warning=rc.exe failed; the program will have no icon");
    }
}

/// A manifest that asks for Common Controls 6, for the window's questions (`src/question.rs`):
/// embedded as resource 3, which Windows never applies to the process by itself; a question
/// activates it for its task dialog only.
fn common_controls_manifest() -> PathBuf {
    let p = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR")).join("common-controls.manifest");
    let text = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
</assembly>
"#;
    fs::write(&p, text).expect("write common-controls.manifest");
    p
}

fn find_rc() -> Option<PathBuf> {
    let kits = PathBuf::from(env::var_os("ProgramFiles(x86)")?).join("Windows Kits").join("10").join("bin");
    let mut versions: Vec<PathBuf> = fs::read_dir(&kits).ok()?.flatten().map(|e| e.path()).filter(|p| p.join("x64").join("rc.exe").exists()).collect();
    versions.sort();
    versions.pop().map(|p| p.join("x64").join("rc.exe"))
}
