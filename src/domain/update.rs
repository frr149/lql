//! The result of `update`: a diff of fields, not a boolean (PRD M10).
//!
//! The request is non-empty by construction (the old "No changes specified"
//! is the `NonEmpty` constructor). The outcome compares the issue before the
//! mutation with the node Linear returned: a state transition is printed only
//! when `Changed::State` exists, and that variant is only built when
//! before != after — the 27-nov "✓ KC-223 Backlog → Backlog" for a title
//! change cannot be printed.

use crate::domain::ids::{LabelId, ProjectRef, StateId, TeamId};
use crate::order::{NonEmpty, Target};
use serde::Serialize;
use serde_json::{Value, json};

/// `--due`: a date, or cleared (`none`, `clear`, `-`). No text sentinels inside.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DueChange {
    Set(String),
    Clear,
}

impl DueChange {
    pub fn parse(input: &str) -> Result<Self, String> {
        match input.trim().to_ascii_lowercase().as_str() {
            "none" | "clear" | "-" => Ok(DueChange::Clear),
            _ => crate::commands::create::parse_due_date_pub(input).map(DueChange::Set),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Priority {
    None,
    Urgent,
    High,
    Medium,
    Low,
}

impl Priority {
    pub fn from_linear(n: u64) -> Self {
        match n {
            1 => Priority::Urgent,
            2 => Priority::High,
            3 => Priority::Medium,
            4 => Priority::Low,
            _ => Priority::None,
        }
    }
    pub fn to_linear(self) -> u8 {
        match self {
            Priority::None => 0,
            Priority::Urgent => 1,
            Priority::High => 2,
            Priority::Medium => 3,
            Priority::Low => 4,
        }
    }
}

/// Where an issue goes when it enters a project: the default (D2: last) or
/// a position the user asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlacementRequest {
    DefaultLast,
    At(Target),
}

impl PlacementRequest {
    pub fn target(&self) -> Target {
        match self {
            PlacementRequest::DefaultLast => Target::Last,
            PlacementRequest::At(t) => t.clone(),
        }
    }
}

/// Moving to a project always carries its placement (M10): a project change
/// without a position cannot be built.
#[derive(Debug, Clone, PartialEq)]
pub enum ProjectChange {
    Into {
        project: ProjectRef,
        placement: PlacementRequest,
    },
}

/// One requested change, already resolved to Linear ids at the border.
#[derive(Debug, Clone, PartialEq)]
pub enum FieldChange {
    Title(String),
    Description(String),
    State { id: StateId },
    Priority(Priority),
    Project(ProjectChange),
    Due(DueChange),
    Labels { ids: Vec<LabelId> },
    Team { id: TeamId },
}

impl FieldChange {
    fn apply(&self, input: &mut Value) {
        match self {
            FieldChange::Title(t) => input["title"] = json!(t),
            FieldChange::Description(d) => input["description"] = json!(d),
            FieldChange::State { id } => input["stateId"] = json!(id.as_str()),
            FieldChange::Priority(p) => input["priority"] = json!(p.to_linear()),
            FieldChange::Project(ProjectChange::Into { project, .. }) => {
                input["projectId"] = json!(project.id.as_str())
            }
            FieldChange::Due(DueChange::Set(d)) => input["dueDate"] = json!(d),
            FieldChange::Due(DueChange::Clear) => input["dueDate"] = Value::Null,
            FieldChange::Labels { ids } => {
                input["labelIds"] = json!(ids.iter().map(LabelId::as_str).collect::<Vec<_>>())
            }
            FieldChange::Team { id } => input["teamId"] = json!(id.as_str()),
        }
    }
}

/// A non-empty set of changes: built only through `new`.
#[derive(Debug, Clone)]
pub struct UpdateRequest {
    changes: NonEmpty<FieldChange>,
}

impl UpdateRequest {
    pub fn new(changes: Vec<FieldChange>) -> Result<Self, String> {
        NonEmpty::new(changes).map(|changes| Self { changes }).ok_or_else(|| {
            "No changes specified. Use --state, --priority, --label, --title, --project, --team, or --due."
                .to_string()
        })
    }
    /// The project change, if one was requested.
    pub fn project_change(&self) -> Option<&ProjectChange> {
        self.changes.iter().find_map(|c| match c {
            FieldChange::Project(p) => Some(p),
            _ => None,
        })
    }

    pub fn input(&self) -> Value {
        let mut input = json!({});
        for c in &self.changes {
            c.apply(&mut input);
        }
        input
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FieldDiff<T> {
    pub before: T,
    pub after: T,
}

/// A field whose value differs between before and after (server values).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "field", rename_all = "lowercase")]
pub enum Changed {
    Title(FieldDiff<String>),
    Description,
    State(FieldDiff<String>),
    Priority(FieldDiff<Priority>),
    Project(FieldDiff<Option<String>>),
    Due(FieldDiff<Option<String>>),
    Labels(FieldDiff<Vec<String>>),
    Team(FieldDiff<String>),
}

impl Changed {
    fn summary(&self) -> String {
        match self {
            Changed::Title(_) => "title".into(),
            Changed::Description => "description".into(),
            Changed::State(d) => format!("state {} → {}", d.before, d.after),
            Changed::Priority(d) => {
                format!("priority {:?} → {:?}", d.before, d.after).to_lowercase()
            }
            Changed::Project(d) => match &d.after {
                Some(p) => format!("project → {p}"),
                None => "project removed".into(),
            },
            Changed::Due(d) => match &d.after {
                Some(due) => format!("due → {due}"),
                None => "due cleared".into(),
            },
            Changed::Labels(d) => format!("labels → {}", d.after.join(",")),
            Changed::Team(d) => format!("team {} → {}", d.before, d.after),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum UpdateOutcome {
    Changed(NonEmpty<Changed>),
    /// Linear returned the values the issue already had.
    NoOp,
}

fn s(v: &Value, path: &[&str]) -> Option<String> {
    let mut cur = v;
    for p in path {
        cur = &cur[*p];
    }
    cur.as_str().map(str::to_string)
}

fn labels(v: &Value) -> Vec<String> {
    let mut l: Vec<String> = v["labels"]["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|n| n["name"].as_str().map(str::to_string))
        .collect();
    l.sort();
    l
}

/// Every tracked field that differs between `before` and `after`.
pub fn diff(before: &Value, after: &Value) -> UpdateOutcome {
    let mut out = Vec::new();
    let pair = |path: &[&str]| {
        (
            s(before, path).unwrap_or_default(),
            s(after, path).unwrap_or_default(),
        )
    };
    let (bt, at) = pair(&["title"]);
    if bt != at {
        out.push(Changed::Title(FieldDiff {
            before: bt,
            after: at,
        }));
    }
    if s(before, &["description"]) != s(after, &["description"]) {
        out.push(Changed::Description);
    }
    let (bs, as_) = pair(&["state", "name"]);
    if bs != as_ {
        out.push(Changed::State(FieldDiff {
            before: bs,
            after: as_,
        }));
    }
    let (bp, ap) = (
        Priority::from_linear(before["priority"].as_u64().unwrap_or(0)),
        Priority::from_linear(after["priority"].as_u64().unwrap_or(0)),
    );
    if bp != ap {
        out.push(Changed::Priority(FieldDiff {
            before: bp,
            after: ap,
        }));
    }
    let (bpr, apr) = (
        s(before, &["project", "name"]),
        s(after, &["project", "name"]),
    );
    if bpr != apr {
        out.push(Changed::Project(FieldDiff {
            before: bpr,
            after: apr,
        }));
    }
    let (bd, ad) = (s(before, &["dueDate"]), s(after, &["dueDate"]));
    if bd != ad {
        out.push(Changed::Due(FieldDiff {
            before: bd,
            after: ad,
        }));
    }
    let (bl, al) = (labels(before), labels(after));
    if bl != al {
        out.push(Changed::Labels(FieldDiff {
            before: bl,
            after: al,
        }));
    }
    let (bteam, ateam) = pair(&["team", "key"]);
    if bteam != ateam {
        out.push(Changed::Team(FieldDiff {
            before: bteam,
            after: ateam,
        }));
    }
    match NonEmpty::new(out) {
        Some(c) => UpdateOutcome::Changed(c),
        None => UpdateOutcome::NoOp,
    }
}

impl UpdateOutcome {
    pub fn line(&self, key: &str) -> String {
        match self {
            UpdateOutcome::NoOp => format!("✓ {key} unchanged (Linear already had these values)"),
            UpdateOutcome::Changed(cs) => {
                let parts: Vec<String> = cs.iter().map(Changed::summary).collect();
                format!("✓ {key} updated: {}", parts.join(", "))
            }
        }
    }
    pub fn to_json(&self, key: &str) -> Value {
        match self {
            UpdateOutcome::NoOp => json!({"id": key, "changed": []}),
            UpdateOutcome::Changed(cs) => json!({"id": key, "changed": cs.as_slice()}),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn node(title: &str, state: &str, prio: u64, due: Option<&str>) -> Value {
        json!({"title": title, "description": "d", "state": {"name": state}, "priority": prio,
               "project": {"name": "P"}, "dueDate": due, "labels": {"nodes": []}, "team": {"key": "XA"}})
    }

    #[test]
    fn test_update_request_must_not_be_empty() {
        assert!(
            UpdateRequest::new(vec![])
                .unwrap_err()
                .contains("No changes specified")
        );
    }

    #[test]
    fn test_due_change_parse() {
        for s in ["none", "clear", "-", "NONE"] {
            assert_eq!(DueChange::parse(s), Ok(DueChange::Clear));
        }
        assert_eq!(
            DueChange::parse("2027-01-15"),
            Ok(DueChange::Set("2027-01-15".into()))
        );
        let r = UpdateRequest::new(vec![FieldChange::Due(DueChange::Clear)]).unwrap();
        assert_eq!(r.input(), json!({"dueDate": null}));
    }

    #[test]
    fn test_title_only_never_reports_state() {
        let out = diff(
            &node("a", "Backlog", 0, None),
            &node("b", "Backlog", 0, None),
        );
        assert_eq!(out.line("XA-1"), "✓ XA-1 updated: title");
    }

    proptest! {
        #[test]
        fn prop_diff_exact(
            t1 in "[ab]", t2 in "[ab]", s1 in "(Backlog|Done)", s2 in "(Backlog|Done)",
            p1 in 0u64..5, p2 in 0u64..5, d1 in proptest::option::of("2027-0[12]-01"), d2 in proptest::option::of("2027-0[12]-01"),
        ) {
            let out = diff(&node(&t1, &s1, p1, d1.as_deref()), &node(&t2, &s2, p2, d2.as_deref()));
            let mut want = Vec::new();
            if t1 != t2 { want.push("title"); }
            if s1 != s2 { want.push("state"); }
            if p1 != p2 { want.push("priority"); }
            if d1 != d2 { want.push("due"); }
            let got: Vec<&str> = match &out {
                UpdateOutcome::NoOp => vec![],
                UpdateOutcome::Changed(cs) => cs.iter().map(|c| match c {
                    Changed::Title(_) => "title", Changed::State(_) => "state",
                    Changed::Priority(_) => "priority", Changed::Due(_) => "due", _ => "other",
                }).collect(),
            };
            prop_assert_eq!(got, want);
        }
    }
}
