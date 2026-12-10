//! The Advisor's finding models and their wording: the Privacy group's rows, and what a risk
//! and a remedy are called. Moved from the WinUI crate's `advisor.rs`; the bodies are unchanged.

use sprawl_advisor::{Finding, Remedy, Risk, Source};

/// A row in the Privacy group: a browser profile, or this account's Explorer registry lists.
pub struct PrivRow {
    /// What groups the row's parts (a browser and profile folder, or the registry).
    key: String,
    /// As it is shown: "Chrome · Person 1", "Windows Explorer (this account's registry)".
    pub label: String,
    /// The tooltip (a profile folder when its name differs), or empty.
    pub tip: String,
    /// Its parts (indices into `Report::privacy`); read through [`PrivRow::parts`], so only
    /// [`privacy_rows`] decides which findings a row stands for.
    parts: Vec<usize>,
}

impl PrivRow {
    /// The row's parts: indices into the `privacy` list [`privacy_rows`] was given.
    pub fn parts(&self) -> &[usize] {
        &self.parts
    }
}

/// The Privacy group's rows: `privacy` by browser and profile, each profile by the name the
/// browser gives it, then the registry lists together.
pub fn privacy_rows(privacy: &[Finding]) -> Vec<PrivRow> {
    use sprawl_advisor::privacy::{profile_names, Places};
    privacy_rows_in(privacy, Places::current().as_ref(), profile_names)
}

pub(crate) fn fixture_privacy_rows(findings: &[Finding], places: &sprawl_advisor::privacy::Places) -> Vec<PrivRow> {
    privacy_rows_in(findings, Some(places), |_, _| Default::default())
}

fn privacy_rows_in(
    privacy: &[Finding],
    places: Option<&sprawl_advisor::privacy::Places>,
    profile_names: impl Fn(&sprawl_advisor::privacy::Browser, &sprawl_advisor::privacy::Places) -> std::collections::HashMap<String, String>,
) -> Vec<PrivRow> {
    use sprawl_advisor::privacy;
    let mut names: std::collections::HashMap<&str, std::collections::HashMap<String, String>> = Default::default();
    let mut rows: Vec<PrivRow> = Vec::new();
    for (i, f) in privacy.iter().enumerate() {
        let Source::Rule(id) = &f.source else { continue };
        if let Some(part) = privacy::part(id) {
            let Some(places) = places else { continue };
            let Some(m) = privacy::member(part, &f.path, places) else { continue };
            let b = part.browser();
            let folder = m.profile.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let shown = names.entry(b.cleaner).or_insert_with(|| profile_names(b, places)).get(&folder.to_lowercase()).cloned().unwrap_or_else(|| folder.clone());
            let label = format!("{} · {shown}", b.short);
            let tip = if shown.eq_ignore_ascii_case(&folder) { String::new() } else { format!("Profile folder: {folder}") };
            let key = format!("{}:{}", b.cleaner, folder.to_lowercase());
            match rows.iter_mut().find(|r| r.key == key) {
                Some(r) => r.parts.push(i),
                None => rows.push(PrivRow { key, label, tip, parts: vec![i] }),
            }
        } else if sprawl_advisor::regclean::part(id).is_some() {
            let label = format!("{} (this account's registry)", sprawl_advisor::regclean::OWNER);
            match rows.iter_mut().find(|r| r.key == "registry") {
                Some(r) => r.parts.push(i),
                None => rows.push(PrivRow { key: "registry".into(), label, tip: String::new(), parts: vec![i] }),
            }
        }
    }
    rows
}

/// What a risk means, in the words the user reads.
fn risk_words(r: Risk) -> &'static str {
    match r {
        Risk::Green => "Safe to delete (apps rebuild it)",
        Risk::Amber => "Can be re-downloaded or rebuilt (takes time)",
        Risk::Orange => "Your own files (gone for good)",
        Risk::Red => "Never",
    }
}

/// The risk words for one finding: what can't come back says so, whatever its colour.
pub fn risk_words_for(f: &Finding) -> &'static str {
    if sprawl_advisor::remedies::compresses(f) {
        "Compressed in place, nothing deleted"
    } else if sprawl_advisor::remedies::shrinks(f) {
        "Shrunk in place, nothing inside deleted"
    } else if f.links() {
        "Linked: every path stays, a change to one changes all"
    } else if gone_for_good(f) {
        "Cannot be undone"
    } else {
        risk_words(f.risk)
    }
}

/// Removing the previous Windows installation is amber, but it cannot be brought back.
pub fn gone_for_good(f: &Finding) -> bool {
    matches!(&f.source, Source::Rule(id) if id == "win.windows-old")
}

/// The short form, for a row.
pub fn risk_label(r: Risk) -> &'static str {
    match r {
        Risk::Green => "Safe to delete",
        Risk::Amber => "Takes time to get back",
        Risk::Orange => "Your own files",
        Risk::Red => "Never",
    }
}

pub fn remedy_label(r: Remedy) -> &'static str {
    match r {
        Remedy::Delete => "Delete",
        Remedy::Command => "Run a command",
        Remedy::Uninstall => "Uninstall",
        Remedy::Move => "Move",
        Remedy::Info => "How to",
    }
}
