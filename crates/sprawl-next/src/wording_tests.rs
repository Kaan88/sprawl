//! The window's words are its own: no text left from the WinUI front end's side-by-side days
//! ("change it in Sprawl"), from the preview ("Not available here", "this preview") or from the
//! port's work list ("a later step") may be written in any string of this crate.

/// Phrases no string of this crate may hold. Built from pieces so this file does not hold them.
fn banned() -> Vec<String> {
    vec![
        ["Not available", " here"].concat(),
        ["change it in", " Sprawl"].concat(),
        ["this", " preview"].concat(),
        ["in this", " preview"].concat(),
        ["later step", "s of the port"].concat(),
        ["preview of the", " port"].concat(),
        ["come", " next"].concat(),
        ["wait for the", " toolkit"].concat(),
        ["not drawn", " yet"].concat(),
        ["waits for", " then"].concat(),
    ]
}

fn sources(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            sources(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

#[test]
fn no_string_of_the_crate_uses_the_preview_or_side_by_side_wording() {
    let mut files = Vec::new();
    sources(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
    assert!(files.len() > 30);
    let banned = banned();
    for file in files {
        let text = std::fs::read_to_string(&file).unwrap();
        for (n, line) in text.lines().enumerate() {
            let code = line.trim_start();
            if code.starts_with("//") {
                continue;
            }
            // the text of a string literal, not a comment after code
            let code = line.split("//").next().unwrap_or(line);
            let lower = code.to_lowercase();
            for b in &banned {
                assert!(!lower.contains(&b.to_lowercase()), "{}:{}: {b}", file.display(), n + 1);
            }
        }
    }
}
