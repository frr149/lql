//! Test fixtures: a raw capture vs an anonymized fixture (PRD M11).
//!
//! The repository is public. A fixture captured from a real Linear workspace
//! (`Fixture<Raw>`) can be anonymized, and only the anonymized form
//! (`Fixture<Anonymized>`) can be written to `tests/fixtures/` or loaded by a
//! test. Raw captures never get a `write` or `load`: storing one does not
//! compile. What the types cannot stop (a JSON copied into the directory by
//! hand) is caught by the seal check in `load` and by the anonymity guard
//! (`anonymity_findings`), which every test run applies to every fixture.
//!
//! Compiled for the lib tests and for the `anonymize_fixture` dev tool
//! (`tools/anonymize_fixture.rs` includes this file by path); never part of
//! the shipped binary.

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::marker::PhantomData;
use std::path::{Path, PathBuf};

/// Phantom marker: captured from a real workspace, not safe to publish.
pub enum Raw {}
/// Phantom marker: passed through `anonymize`, safe to publish.
pub enum Anonymized {}

/// Version of the anonymization rules. Bumping it invalidates every seal.
pub const ANONYMIZER_VERSION: u64 = 1;

/// A JSON fixture tagged with its provenance.
pub struct Fixture<S> {
    json: Value,
    _s: PhantomData<S>,
}

impl<S> Fixture<S> {
    pub fn json(&self) -> &Value {
        &self.json
    }
}

impl Fixture<Raw> {
    /// Wraps a real capture. Only the dev tool calls this.
    pub fn capture(json: Value) -> Self {
        Self {
            json,
            _s: PhantomData,
        }
    }
}

/// Root of the committed fixtures.
pub fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn seal_digest(payload: &Value) -> String {
    let canonical = serde_json::to_string(payload).expect("serializable payload");
    let mut hasher = Sha256::new();
    hasher.update(canonical.as_bytes());
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

impl Fixture<Anonymized> {
    /// The only writer of fixtures: wraps the payload with a seal
    /// `{anonymizer, sha256}` so `load` can tell it came from here.
    pub fn write(&self, path: &Path) -> std::io::Result<()> {
        let sealed = serde_json::json!({
            "seal": {
                "anonymizer": ANONYMIZER_VERSION,
                "sha256": seal_digest(&self.json),
            },
            "payload": self.json,
        });
        let text = serde_json::to_string_pretty(&sealed).expect("serializable fixture");
        std::fs::write(path, format!("{text}\n"))
    }

    /// The only reader for tests. Panics if the file has no seal or the seal
    /// does not match its payload (a hand-copied or hand-edited capture).
    pub fn load(name: &str) -> Self {
        let path = fixtures_dir().join(name);
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("Could not read fixture {}: {e}", path.display()));
        let sealed: Value = serde_json::from_str(&text)
            .unwrap_or_else(|e| panic!("Invalid JSON in fixture {}: {e}", path.display()));
        match Self::from_sealed(&sealed) {
            Ok(f) => f,
            Err(e) => panic!("Fixture {} rejected: {e}", path.display()),
        }
    }

    /// Verifies a sealed document. Pure, so the rejection is testable.
    pub fn from_sealed(sealed: &Value) -> Result<Self, String> {
        let seal = sealed
            .get("seal")
            .ok_or("missing seal (not written by the anonymizer)")?;
        let version = seal.get("anonymizer").and_then(Value::as_u64);
        if version != Some(ANONYMIZER_VERSION) {
            return Err(format!(
                "seal version {version:?} != {ANONYMIZER_VERSION}; re-run the anonymizer"
            ));
        }
        let payload = sealed.get("payload").ok_or("missing payload")?;
        let expected = seal.get("sha256").and_then(Value::as_str).unwrap_or("");
        if seal_digest(payload) != expected {
            return Err("seal does not match payload (edited by hand?)".to_string());
        }
        Ok(Self {
            json: payload.clone(),
            _s: PhantomData,
        })
    }
}

// ---------------------------------------------------------------------------
// Renamer: injective by construction
// ---------------------------------------------------------------------------

/// What kind of real value is being replaced. Each category has its own
/// counter and its own fake shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Category {
    Uuid,
    TeamKey,
    Email,
    Url,
    Slug,
    Title,
    Name,
    Text,
    Literal,
}

/// Real → fake table with its inverse. A new real value always gets a fresh
/// fake from its category counter, so two distinct real values can never map
/// to the same fake (the inverse table would collide, and `rename` asserts it
/// cannot).
#[derive(Default)]
pub struct Renamer {
    forward: HashMap<(Category, String), String>,
    inverse: HashMap<String, (Category, String)>,
    counters: HashMap<Category, u64>,
    issue_numbers: HashMap<String, u64>,
}

/// Generic titles: `Issue A`, `Issue B`, … `Issue Z`, `Issue AA`, …
fn letters(mut n: u64) -> String {
    let mut s = Vec::new();
    loop {
        s.push((b'A' + (n % 26) as u8) as char);
        if n < 26 {
            break;
        }
        n = n / 26 - 1;
    }
    s.iter().rev().collect()
}

impl Renamer {
    fn next(&mut self, cat: Category) -> u64 {
        let c = self.counters.entry(cat).or_insert(0);
        let v = *c;
        *c += 1;
        v
    }

    fn fake_for(&mut self, cat: Category) -> String {
        let n = self.next(cat);
        match cat {
            Category::Uuid => format!("00000000-0000-4000-8000-{:012}", n + 1),
            Category::TeamKey => format!("X{}", letters(n)),
            Category::Email => format!("user-{}@example.com", n + 1),
            Category::Url => format!("https://linear.example/x/{}", n + 1),
            Category::Slug => format!("slug{:08}", n + 1),
            Category::Title => format!("Issue {}", letters(n)),
            Category::Name => format!("Name {}", n + 1),
            Category::Text => format!("Text {}", n + 1),
            Category::Literal => format!("literal-{}", n + 1),
        }
    }

    /// Returns the stable fake for `real` in `cat`.
    pub fn rename(&mut self, cat: Category, real: &str) -> String {
        if let Some(f) = self.forward.get(&(cat, real.to_string())) {
            return f.clone();
        }
        let fake = self.fake_for(cat);
        let prev = self.inverse.insert(fake.clone(), (cat, real.to_string()));
        assert!(prev.is_none(), "Renamer produced a colliding fake {fake}");
        self.forward.insert((cat, real.to_string()), fake.clone());
        fake
    }

    /// Issue identifiers keep their shape: team key renamed, number renumbered
    /// by first appearance within the fixture set (`KC-218` → `XA-6`).
    pub fn rename_issue_key(&mut self, key: &str) -> String {
        let (team, _) = key.split_once('-').expect("issue key has a dash");
        let fake_team = self.rename(Category::TeamKey, team);
        let next = self.issue_numbers.len() as u64 + 1;
        let n = *self.issue_numbers.entry(key.to_string()).or_insert(next);
        format!("{fake_team}-{n}")
    }

    /// The real value behind a fake (inverse table), for debugging the tool.
    pub fn real_of(&self, fake: &str) -> Option<&(Category, String)> {
        self.inverse.get(fake)
    }
}

// ---------------------------------------------------------------------------
// Value classification shared by the anonymizer and the guard
// ---------------------------------------------------------------------------

pub fn is_uuid(s: &str) -> bool {
    crate::domain::ids::looks_like_uuid(s)
}

pub fn is_issue_key(s: &str) -> bool {
    s.parse::<crate::domain::ids::IssueKey>().is_ok() && s == s.to_ascii_uppercase()
}

fn is_email(s: &str) -> bool {
    let Some((user, domain)) = s.split_once('@') else {
        return false;
    };
    !user.is_empty() && domain.contains('.') && !s.contains(char::is_whitespace)
}

fn is_url(s: &str) -> bool {
    s.starts_with("http://") || s.starts_with("https://")
}

/// Keys whose string values are free text written by people.
const TITLE_KEYS: &[&str] = &["title"];
const NAME_KEYS: &[&str] = &["name", "displayName", "filename"];
const TEXT_KEYS: &[&str] = &[
    "description",
    "content",
    "body",
    "summary",
    "subtitle",
    "updatedDescription",
];
const SLUG_KEYS: &[&str] = &["slugId"];
const TEAM_KEYS: &[&str] = &["key"];
/// Values that are Linear vocabulary, not user data: kept verbatim.
const VOCABULARY_KEYS: &[&str] = &["type", "status", "__typename", "needs", "error"];

fn anonymize_string(key: Option<&str>, s: &str, r: &mut Renamer) -> String {
    if s.is_empty() {
        return String::new();
    }
    if let Some(k) = key {
        if VOCABULARY_KEYS.contains(&k) {
            return s.to_string();
        }
        if TEAM_KEYS.contains(&k) {
            return r.rename(Category::TeamKey, s);
        }
        if SLUG_KEYS.contains(&k) {
            return r.rename(Category::Slug, s);
        }
    }
    if is_uuid(s) {
        return r.rename(Category::Uuid, s);
    }
    if is_issue_key(s) {
        return r.rename_issue_key(s);
    }
    if is_email(s) {
        return r.rename(Category::Email, s);
    }
    if is_url(s) {
        return r.rename(Category::Url, s);
    }
    match key {
        Some(k) if TITLE_KEYS.contains(&k) => r.rename(Category::Title, s),
        Some(k) if NAME_KEYS.contains(&k) => r.rename(Category::Name, s),
        Some(k) if TEXT_KEYS.contains(&k) => r.rename(Category::Text, s),
        // Dates, state names and other short vocabulary are kept; anything
        // else free-form becomes a literal.
        _ if looks_like_vocabulary(s) => s.to_string(),
        _ => r.rename(Category::Literal, s),
    }
}

/// Short tokens that carry no user data: ISO dates, numbers, state names.
fn looks_like_vocabulary(s: &str) -> bool {
    const STATES: &[&str] = &[
        "Backlog",
        "Todo",
        "In Progress",
        "Done",
        "Canceled",
        "Duplicate",
        "Triage",
        "backlog",
        "unstarted",
        "started",
        "completed",
        "canceled",
        "triage",
        "Planned",
        "Active",
        "Completed",
        "application/pdf",
    ];
    STATES.contains(&s)
        || chrono::DateTime::parse_from_rfc3339(s).is_ok()
        || chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok()
        || s.parse::<f64>().is_ok()
}

fn anonymize_value(key: Option<&str>, v: &Value, r: &mut Renamer) -> Value {
    match v {
        Value::String(s) => {
            if key == Some("query") {
                Value::String(anonymize_graphql(s, r))
            } else {
                Value::String(anonymize_string(key, s, r))
            }
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|i| match key {
                    Some("queries") => match i {
                        Value::String(q) => Value::String(anonymize_graphql(q, r)),
                        other => anonymize_value(None, other, r),
                    },
                    _ => anonymize_value(key, i, r),
                })
                .collect(),
        ),
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, val) in map {
                out.insert(k.clone(), anonymize_value(Some(k), val, r));
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

/// Replaces every string literal of a GraphQL document; field names and
/// structure are kept so the fixture still documents the query shape.
pub fn anonymize_graphql(query: &str, r: &mut Renamer) -> String {
    let mut out = String::with_capacity(query.len());
    let mut chars = query.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '"' {
            out.push(c);
            continue;
        }
        let mut lit = String::new();
        while let Some(&n) = chars.peek() {
            chars.next();
            if n == '\\' {
                if let Some(e) = chars.next() {
                    lit.push(e);
                }
                continue;
            }
            if n == '"' {
                break;
            }
            lit.push(n);
        }
        out.push('"');
        out.push_str(&anonymize_string(None, &lit, r));
        out.push('"');
    }
    out
}

/// The anonymization transform. Structure, numbers (`sortOrder`) and Linear
/// vocabulary (relation types, states) are preserved; every user value is
/// replaced by a stable fake.
pub fn anonymize(f: Fixture<Raw>, r: &mut Renamer) -> Fixture<Anonymized> {
    Fixture {
        json: anonymize_value(None, &f.json, r),
        _s: PhantomData,
    }
}

// ---------------------------------------------------------------------------
// Anonymity guard
// ---------------------------------------------------------------------------

/// Domains that must never appear in a committed fixture.
const FORBIDDEN_FRAGMENTS: &[&str] = &[
    "linear.app",
    "uploads.linear",
    "keepcoding",
    "frr.dev",
    "gmail.",
    "hotmail.",
    "/Users/",
];

fn fake_uuid(s: &str) -> bool {
    s.starts_with("00000000-0000-4000-8000-")
}

fn generic_text(key: &str, s: &str) -> bool {
    let num_suffix = |p: &str| {
        s.strip_prefix(p)
            .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
    };
    let letter_suffix = |p: &str| {
        s.strip_prefix(p)
            .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_uppercase()))
    };
    s.is_empty()
        || fake_uuid(s)
        || (is_issue_key(s) && s.starts_with('X'))
        || s.ends_with("@example.com")
        || s.starts_with("https://linear.example/")
        || match key {
            "title" => letter_suffix("Issue "),
            "name" | "displayName" | "filename" => num_suffix("Name ") || looks_like_vocabulary(s),
            _ => num_suffix("Text "),
        }
}

fn guard_value(path: &str, key: Option<&str>, v: &Value, findings: &mut Vec<String>) {
    match v {
        Value::String(s) => {
            for frag in FORBIDDEN_FRAGMENTS {
                if s.contains(frag) {
                    findings.push(format!("{path}: contains forbidden fragment {frag:?}"));
                }
            }
            if is_email(s) && !s.ends_with("@example.com") {
                findings.push(format!("{path}: real-looking email"));
            }
            if is_uuid(s) && !fake_uuid(s) {
                findings.push(format!("{path}: UUID not from the anonymizer"));
            }
            if is_url(s) && !s.starts_with("https://linear.example/") {
                findings.push(format!("{path}: URL not from the anonymizer"));
            }
            if let Some(k) = key {
                let text_key =
                    TITLE_KEYS.contains(&k) || NAME_KEYS.contains(&k) || TEXT_KEYS.contains(&k);
                if text_key && !generic_text(k, s) {
                    findings.push(format!("{path}: free text in {k:?} is not generic"));
                }
            }
            if key == Some("query") || path.contains("queries[") {
                guard_graphql_literals(path, s, findings);
            }
        }
        Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                guard_value(&format!("{path}[{i}]"), key, item, findings);
            }
        }
        Value::Object(map) => {
            for (k, val) in map {
                guard_value(&format!("{path}.{k}"), Some(k), val, findings);
            }
        }
        _ => {}
    }
}

fn guard_graphql_literals(path: &str, q: &str, findings: &mut Vec<String>) {
    for (i, lit) in q.split('"').enumerate() {
        if i % 2 == 1 && !lit.is_empty() {
            let ok = lit.starts_with("literal-")
                || fake_uuid(lit)
                || (is_issue_key(lit) && lit.starts_with('X'))
                || lit.starts_with("slug")
                || lit.starts_with("Name ")
                || lit.starts_with("Text ")
                || lit.starts_with("Issue ")
                || lit.ends_with("@example.com")
                || lit.starts_with("https://linear.example/")
                || looks_like_vocabulary(lit);
            if !ok {
                findings.push(format!("{path}: GraphQL literal {lit:?} not anonymized"));
            }
        }
    }
}

/// Every reason a payload is not publishable. Empty = anonymous.
pub fn anonymity_findings(payload: &Value) -> Vec<String> {
    let mut findings = Vec::new();
    guard_value("$", None, payload, &mut findings);
    findings
}

/// Legacy fixtures (captured before the anonymizer existed, already scrubbed
/// by hand in 3f61c98). They hold only the owner's own workspace metadata and
/// are checked by the basic guard: no real emails, no forbidden domains.
pub const LEGACY_FIXTURES: &[&str] = &[
    "error_invalid_input.json",
    "error_not_found.json",
    "issue_tool_33.json",
    "list_tool_5.json",
    "meta.json",
    "search_scaffolding.json",
    "viewer.json",
];

/// Basic guard for legacy fixtures: their Linear URLs carry the owner's
/// public workspace handle, so only emails and non-Linear domains are checked.
pub fn legacy_findings(payload: &Value) -> Vec<String> {
    anonymity_findings(payload)
        .into_iter()
        .filter(|f| {
            (f.contains("forbidden fragment") && !f.contains("linear.app")) || f.contains("email")
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn raw_capture() -> Value {
        serde_json::json!({
            "needs": ["epic_order"],
            "queries": ["{ issue(id: \"KC-214\") { id title } projects(filter: {name: {eq: \"Real project\"}}) { nodes { id } } }"],
            "response": {
                "issue": {
                    "id": "c61ca0d2-d4f9-45a2-acdf-688e588f45a8",
                    "identifier": "KC-214",
                    "title": "Real decision about a real person",
                    "sortOrder": -160000.0,
                    "url": "https://linear.app/someone/issue/KC-214/slug",
                    "creator": { "name": "Real Person", "email": "real.person@gmail.com" },
                    "relations": { "nodes": [ { "type": "blocks", "relatedIssue": { "identifier": "KC-218" } } ] }
                }
            }
        })
    }

    fn anon(v: Value) -> Value {
        let mut r = Renamer::default();
        anonymize(Fixture::capture(v), &mut r).json
    }

    #[test]
    fn test_raw_capture_fails_the_guard() {
        // Positive control: the guard must flag a real capture.
        let findings = anonymity_findings(&raw_capture());
        assert!(findings.len() >= 5, "{findings:?}");
    }

    #[test]
    fn test_anonymized_capture_passes_the_guard() {
        let a = anon(raw_capture());
        assert_eq!(anonymity_findings(&a), Vec::<String>::new(), "{a:#}");
    }

    #[test]
    fn test_anonymizer_preserves_structure_and_vocabulary() {
        let a = anon(raw_capture());
        let issue = &a["response"]["issue"];
        assert_eq!(issue["sortOrder"], serde_json::json!(-160000.0));
        assert_eq!(issue["relations"]["nodes"][0]["type"], "blocks");
        assert_eq!(issue["identifier"], "XA-1");
        assert_eq!(
            issue["relations"]["nodes"][0]["relatedIssue"]["identifier"],
            "XA-2"
        );
        // The query literal for the same key maps to the same fake.
        assert!(a["queries"][0].as_str().unwrap().contains("\"XA-1\""));
    }

    #[test]
    fn test_renamer_inverse_table() {
        let mut r = Renamer::default();
        let a = r.rename(Category::Title, "one");
        let b = r.rename(Category::Title, "two");
        assert_ne!(a, b);
        assert_eq!(r.rename(Category::Title, "one"), a);
        assert_eq!(r.real_of(&a), Some(&(Category::Title, "one".to_string())));
        assert_eq!(r.real_of(&b), Some(&(Category::Title, "two".to_string())));
    }

    #[test]
    fn test_fixture_load_rejects_missing_or_bad_seal() {
        let payload = serde_json::json!({"a": 1});
        assert!(Fixture::<Anonymized>::from_sealed(&payload).is_err());
        let forged = serde_json::json!({
            "seal": {"anonymizer": ANONYMIZER_VERSION, "sha256": "00"},
            "payload": payload,
        });
        assert!(Fixture::<Anonymized>::from_sealed(&forged).is_err());
        let good = serde_json::json!({
            "seal": {"anonymizer": ANONYMIZER_VERSION, "sha256": seal_digest(&payload)},
            "payload": payload,
        });
        assert!(Fixture::<Anonymized>::from_sealed(&good).is_ok());
    }

    #[test]
    fn test_fixtures_are_anonymous() {
        let dir = fixtures_dir();
        let mut checked = 0;
        for entry in walk(&dir) {
            let rel = entry
                .strip_prefix(&dir)
                .unwrap()
                .to_string_lossy()
                .to_string();
            let text = std::fs::read_to_string(&entry).unwrap();
            let doc: Value =
                serde_json::from_str(&text).unwrap_or_else(|e| panic!("{rel}: invalid JSON: {e}"));
            let findings = if LEGACY_FIXTURES.contains(&rel.as_str()) {
                legacy_findings(&doc)
            } else {
                let f = Fixture::<Anonymized>::from_sealed(&doc)
                    .unwrap_or_else(|e| panic!("{rel}: {e}"));
                anonymity_findings(f.json())
            };
            assert!(findings.is_empty(), "{rel} is not anonymous: {findings:?}");
            checked += 1;
        }
        assert!(checked > LEGACY_FIXTURES.len(), "no sealed fixtures found");
    }

    fn walk(dir: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                out.extend(walk(&p));
            } else if p.extension().is_some_and(|x| x == "json") {
                out.push(p);
            }
        }
        out
    }

    fn arb_json() -> impl Strategy<Value = Value> {
        let leaf = prop_oneof![
            any::<i32>().prop_map(|n| serde_json::json!(n)),
            "[a-z ]{0,12}".prop_map(Value::String),
            Just(Value::String("c61ca0d2-d4f9-45a2-acdf-688e588f45a8".into())),
            Just(Value::String("KC-12".into())),
            Just(Value::String("a@b.com".into())),
        ];
        leaf.prop_recursive(3, 24, 4, |inner| {
            prop_oneof![
                prop::collection::vec(inner.clone(), 0..4).prop_map(Value::Array),
                prop::collection::btree_map(
                    prop_oneof![
                        Just("title".to_string()),
                        Just("id".to_string()),
                        Just("x".to_string()),
                        Just("name".to_string())
                    ],
                    inner,
                    0..4
                )
                .prop_map(|m| Value::Object(m.into_iter().collect())),
            ]
        })
    }

    fn shape(v: &Value) -> Value {
        match v {
            Value::String(_) => Value::String(String::new()),
            Value::Array(a) => Value::Array(a.iter().map(shape).collect()),
            Value::Object(m) => {
                Value::Object(m.iter().map(|(k, v)| (k.clone(), shape(v))).collect())
            }
            other => other.clone(),
        }
    }

    proptest! {
        #[test]
        fn prop_anonymizer_idempotent(v in arb_json()) {
            let once = anon(v);
            let twice = anon(once.clone());
            prop_assert_eq!(&once, &twice);
            prop_assert!(anonymity_findings(&twice).is_empty(), "{:?}", anonymity_findings(&twice));
        }

        #[test]
        fn prop_structure_preserved(v in arb_json()) {
            prop_assert_eq!(shape(&anon(v.clone())), shape(&v));
        }
    }
}
