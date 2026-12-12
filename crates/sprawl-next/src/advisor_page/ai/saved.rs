//! The per-root Find more result shared with 1.0.16.

use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use sprawl_advisor::facts::{Facts, clean_text_to};
use sprawl_advisor::llm::{agent::AiRun, tools::Tools};
use sprawl_advisor::memory::Memory;
use sprawl_advisor::{Finding, Remedy, Source};
use sprawl_core::Tree;
use sprawl_shell::advisor_logic::{ago, run_file};

const MAX_BYTES: u64 = 2 << 20;
const MAX_CLAIMS: usize = 200;
const MAX_AGE: Duration = Duration::from_secs(30 * 86_400);

pub(in crate::advisor_page) struct SavedRun {
    pub findings: Vec<Finding>,
    when: SystemTime,
    model: String,
    summary: String,
    with_tools: bool,
    turns: u64,
    usage: String,
    skipped: usize,
}

impl SavedRun {
    pub fn words(&self, added: u64) -> String {
        let model = &self.model;
        let found = sprawl_shell::format::plural(added, "finding");
        let from = ago(self.when);
        let how = if self.with_tools {
            sprawl_shell::format::plural(self.turns, "step") + " with tools"
        } else {
            "one answer from the report".into()
        };
        let mut line = format!("Saved Find more result from {from} · {model} · {how}");
        if !self.usage.is_empty() {
            line.push_str(&format!(" · {}", self.usage));
        }
        line.push_str(&format!("\n{found} passed the checks for this scan."));
        if self.skipped > 0 {
            let skipped = sprawl_shell::format::plural(self.skipped as u64, "saved claim");
            line.push_str(&format!(" Sprawl skipped {skipped}."));
        }
        if !self.summary.is_empty() {
            line.push_str(&format!("\n{}", self.summary));
        }
        line
    }
}

pub(super) fn save(root: &Path, run: &AiRun) {
    let Some(file) = run_file(root) else { return };
    let data = encode(run, SystemTime::now());
    let _ = sprawl_advisor::write_local(&file, data.to_string().as_bytes(), true);
}

fn encode(run: &AiRun, now: SystemTime) -> Value {
    let claims = run.findings.iter().take(MAX_CLAIMS).map(|f| json!({
        "path": f.path, "bytes": f.bytes, "title": f.title, "risk": f.risk, "remedy": f.remedy,
        // The finding checker generates the provenance line anew during replay.
        "evidence": f.evidence.iter().skip(1).collect::<Vec<_>>(), "confidence": f.confidence,
    })).collect::<Vec<_>>();
    let when = now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    json!({
        "when": when, "model": run.model, "summary": run.summary, "with_tools": run.with_tools,
        "turns": run.turns, "usage": run.usage.text(), "claims": claims,
    })
}

pub(in crate::advisor_page) fn load(tree: &Tree, already: &[Finding], memory: &Memory) -> Option<SavedRun> {
    let file = run_file(&tree.path_of(sprawl_core::ROOT))?;
    load_file(&file, tree, already, memory, SystemTime::now())
}

pub(in crate::advisor_page) fn load_file(file: &Path, tree: &Tree, already: &[Finding], memory: &Memory, now: SystemTime) -> Option<SavedRun> {
    let bytes = sprawl_core::local::read_checked(file.parent()?, &[], file.file_name()?.to_str()?, MAX_BYTES).ok()??;
    let data = serde_json::from_slice(&bytes).ok()?;
    replay(&data, tree, already, memory, now)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_more_writes_version_1_0_16_claims_without_persisting_actions_or_proposals() {
        use sprawl_advisor::Risk;
        let mut finding = crate::clean_flow::tests::finding("fixture", Risk::Orange, sprawl_advisor::clean::Action::Remove);
        finding.evidence = vec!["Sprawl's provenance".into(), "The model's evidence".into()];
        let run = AiRun {
            findings: vec![finding], model: "Fixture".into(), summary: "Summary".into(), turns: 3,
            with_tools: true, ..AiRun::default()
        };
        let data = encode(&run, UNIX_EPOCH + Duration::from_secs(123));
        let claim = &data["claims"][0];
        assert_eq!(data["when"], 123);
        assert_eq!(data["model"], "Fixture");
        assert_eq!(data["turns"], 3);
        assert_eq!(claim["remedy"], "delete");
        assert_eq!(claim["evidence"], json!(["The model's evidence"]));
        assert!(claim.get("action").is_none() && claim.get("command").is_none());
        assert!(data.get("proposals").is_none() && data.get("prefs").is_none());
    }
}

fn replay(data: &Value, tree: &Tree, already: &[Finding], memory: &Memory, now: SystemTime) -> Option<SavedRun> {
    let when = UNIX_EPOCH.checked_add(Duration::from_secs(data["when"].as_u64()?))?;
    if now.duration_since(when).ok()? > MAX_AGE {
        return None;
    }
    let model = clean_text_to(data["model"].as_str().unwrap_or("AI"), 120);
    let claims = data["claims"].as_array()?;
    let already: Vec<_> = already.iter().filter(|f| !matches!(f.source, Source::Model(_))).cloned().collect();
    let facts = Facts::from_apps(Vec::new());
    let mut tools = Tools::new(tree, &facts, &model, &already, memory);
    let mut findings = Vec::new();
    for claim in claims.iter().take(MAX_CLAIMS) {
        if tools.report_finding(claim).is_err() {
            continue;
        }
        let Some(f) = tools.accepted.pop() else { continue };
        // The normal validator tolerates some size drift. A saved delete may only stay the
        // same size or shrink after current exclusions and protections have been applied.
        if f.remedy != Remedy::Delete || claim["bytes"].as_u64().is_some_and(|old| f.bytes <= old) {
            findings.push(f);
        }
    }
    Some(SavedRun {
        skipped: claims.len() - findings.len(),
        findings, when, model,
        summary: clean_text_to(&data["summary"].as_str().unwrap_or("").replace(['\r', '\n', '\t'], " "), 4000),
        with_tools: data["with_tools"].as_bool().unwrap_or(false),
        turns: data["turns"].as_u64().unwrap_or(0),
        usage: clean_text_to(data["usage"].as_str().unwrap_or(""), 120),
    })
}
