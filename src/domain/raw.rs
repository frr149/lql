//! Why agents reach for `lql raw`, and what covers each need (PRD M12).
//!
//! `coverage` is an exhaustive match: a new need with neither a command nor a
//! declared non-goal does not compile. The `raw` hint (T09) prints exactly
//! `coverage(need)`, so the hint and the coverage table cannot diverge.

use serde::{Deserialize, Serialize};

/// The needs observed in the 26 `raw` calls analysed by the PRD.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RawNeed {
    EpicOrder,
    Relations,
    Reposition,
    FieldLookup,
    EpicStatus,
    Attach,
    TeamStates,
    History,
    CanceledFilter,
    DuplicateRelation,
    ClearDue,
    DeleteIssue,
}

impl RawNeed {
    pub const ALL: [RawNeed; 12] = [
        RawNeed::EpicOrder,
        RawNeed::Relations,
        RawNeed::Reposition,
        RawNeed::FieldLookup,
        RawNeed::EpicStatus,
        RawNeed::Attach,
        RawNeed::TeamStates,
        RawNeed::History,
        RawNeed::CanceledFilter,
        RawNeed::DuplicateRelation,
        RawNeed::ClearDue,
        RawNeed::DeleteIssue,
    ];
}

/// An lql command that covers a need.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoveringCommand {
    EpicView,
    EpicViewRelations,
    ViewRelations,
    EpicMove,
    ViewJson,
    EpicUpdateStatus,
    Attach,
    States,
    History,
    ListCanceledSince,
    RelateDuplicateOf,
    UpdateDueNone,
}

impl CoveringCommand {
    /// The invocation the `raw` hint suggests.
    pub fn usage(self) -> &'static str {
        match self {
            Self::EpicView => "lql epic view <EPIC>",
            Self::EpicViewRelations => "lql epic view <EPIC> --relations",
            Self::ViewRelations => "lql view <ID>",
            Self::EpicMove => {
                "lql epic move <EPIC> <ID>... --first|--last|--after <ID>|--before <ID>"
            }
            Self::ViewJson => {
                "lql view <ID> --json (id, url, title, description, comments, dueDate)"
            }
            Self::EpicUpdateStatus => {
                "lql epic update <EPIC> --status <planned|active|completed|canceled>"
            }
            Self::Attach => "lql attach <ID> <FILE>",
            Self::States => "lql states --team <TEAM>",
            Self::History => "lql history <ID>",
            Self::ListCanceledSince => "lql list --canceled-since <DATE>",
            Self::RelateDuplicateOf => "lql relate <ID> duplicate-of <CANONICAL>",
            Self::UpdateDueNone => "lql update <ID> --due none",
        }
    }
}

/// A need lql deliberately does not cover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NonGoal {
    /// Destructive; the supported flow is Canceled or Duplicate.
    DeleteIssue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coverage {
    Command(CoveringCommand),
    NonGoal(NonGoal),
}

pub fn coverage(need: RawNeed) -> Coverage {
    use CoveringCommand as C;
    match need {
        RawNeed::EpicOrder => Coverage::Command(C::EpicView),
        RawNeed::Relations => Coverage::Command(C::EpicViewRelations),
        RawNeed::Reposition => Coverage::Command(C::EpicMove),
        RawNeed::FieldLookup => Coverage::Command(C::ViewJson),
        RawNeed::EpicStatus => Coverage::Command(C::EpicUpdateStatus),
        RawNeed::Attach => Coverage::Command(C::Attach),
        RawNeed::TeamStates => Coverage::Command(C::States),
        RawNeed::History => Coverage::Command(C::History),
        RawNeed::CanceledFilter => Coverage::Command(C::ListCanceledSince),
        RawNeed::DuplicateRelation => Coverage::Command(C::RelateDuplicateOf),
        RawNeed::ClearDue => Coverage::Command(C::UpdateDueNone),
        RawNeed::DeleteIssue => Coverage::NonGoal(NonGoal::DeleteIssue),
    }
}

// ---------------------------------------------------------------------------
// M12/M13: classifying a raw query without keeping any value
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum OperationKind {
    Query,
    Mutation,
    Subscription,
}

/// A GraphQL name (`[_A-Za-z][_0-9A-Za-z]*`). Only the parser builds it, and
/// only from a field or argument-key position: never from a value or literal.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct FieldName(String);

impl FieldName {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The shape of a raw query: operation, root fields, every selected field and
/// every argument key. No value survives parsing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedQuery {
    pub op: OperationKind,
    pub roots: Vec<FieldName>,
    pub fields: Vec<FieldName>,
    pub arg_keys: Vec<FieldName>,
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Name(String),
    Punct(char),
}

fn tokenize(q: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let cs: Vec<char> = q.chars().collect();
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        if c == '"' {
            // String literal (block strings included): skipped, never kept.
            let block = cs.get(i + 1) == Some(&'"') && cs.get(i + 2) == Some(&'"');
            i += if block { 3 } else { 1 };
            while i < cs.len() {
                if cs[i] == '\\' {
                    i += 2;
                    continue;
                }
                if block {
                    if cs[i] == '"' && cs.get(i + 1) == Some(&'"') && cs.get(i + 2) == Some(&'"') {
                        i += 3;
                        break;
                    }
                } else if cs[i] == '"' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        if c == '#' {
            while i < cs.len() && cs[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            while i < cs.len() && (cs[i].is_ascii_alphanumeric() || cs[i] == '_') {
                i += 1;
            }
            out.push(Tok::Name(cs[start..i].iter().collect()));
            continue;
        }
        if c.is_ascii_digit() || c == '-' {
            // Numbers: skipped.
            i += 1;
            while i < cs.len()
                && (cs[i].is_ascii_alphanumeric() || cs[i] == '.' || cs[i] == '+' || cs[i] == '-')
            {
                i += 1;
            }
            continue;
        }
        if "{}():,$!=@[].".contains(c) {
            out.push(Tok::Punct(c));
        }
        i += 1;
    }
    out
}

/// Parses the shape of a GraphQL document.
pub fn parse_query(q: &str) -> ParsedQuery {
    let toks = tokenize(q);
    let mut op = OperationKind::Query;
    if let Some(Tok::Name(first)) = toks.first() {
        op = match first.as_str() {
            "mutation" => OperationKind::Mutation,
            "subscription" => OperationKind::Subscription,
            _ => OperationKind::Query,
        };
    }
    let (mut roots, mut fields, mut arg_keys) = (Vec::new(), Vec::new(), Vec::new());
    let (mut braces, mut parens) = (0usize, 0usize);
    let mut i = 0;
    while i < toks.len() {
        match &toks[i] {
            Tok::Punct('{') => braces += 1,
            Tok::Punct('}') => braces = braces.saturating_sub(1),
            Tok::Punct('(') => parens += 1,
            Tok::Punct(')') => parens = parens.saturating_sub(1),
            Tok::Name(n) if parens > 0 => {
                // Argument key: a name followed by ':' that is not a variable.
                let after_dollar = i > 0 && toks[i - 1] == Tok::Punct('$');
                if !after_dollar && toks.get(i + 1) == Some(&Tok::Punct(':')) && braces > 0 {
                    arg_keys.push(FieldName(n.clone()));
                }
            }
            Tok::Name(n) if braces > 0 => {
                let after_dollar = i > 0 && toks[i - 1] == Tok::Punct('$');
                let is_alias = toks.get(i + 1) == Some(&Tok::Punct(':'));
                if !after_dollar && !is_alias {
                    let name = FieldName(n.clone());
                    if braces == 1 && !roots.contains(&name) {
                        roots.push(name.clone());
                    }
                    if !fields.contains(&name) {
                        fields.push(name);
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
    ParsedQuery {
        op,
        roots,
        fields,
        arg_keys,
    }
}

/// What a raw query was for. `Uncovered` is a named case, not an `Option`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Classified {
    Known(RawNeed),
    Uncovered,
}

pub fn classify(q: &ParsedQuery) -> Classified {
    let has = |v: &[FieldName], n: &str| v.iter().any(|f| f.as_str() == n);
    let root = |n: &str| has(&q.roots, n);
    let field = |n: &str| has(&q.fields, n);
    let arg = |n: &str| has(&q.arg_keys, n);
    let need = match q.op {
        OperationKind::Mutation => {
            if root("issueDelete") {
                Some(RawNeed::DeleteIssue)
            } else if root("fileUpload") || root("attachmentCreate") {
                Some(RawNeed::Attach)
            } else if root("issueRelationCreate") {
                Some(RawNeed::DuplicateRelation)
            } else if root("projectUpdate") || root("initiativeUpdate") {
                Some(RawNeed::EpicStatus)
            } else if root("issueUpdate") && arg("sortOrder") {
                Some(RawNeed::Reposition)
            } else if root("issueUpdate") && arg("dueDate") {
                Some(RawNeed::ClearDue)
            } else {
                None
            }
        }
        OperationKind::Query | OperationKind::Subscription => {
            if field("history") {
                Some(RawNeed::History)
            } else if arg("canceledAt") {
                Some(RawNeed::CanceledFilter)
            } else if root("team") && field("states") {
                Some(RawNeed::TeamStates)
            } else if field("sortOrder") {
                Some(RawNeed::EpicOrder)
            } else if field("relations") || field("inverseRelations") {
                Some(RawNeed::Relations)
            } else if root("projectStatuses") {
                Some(RawNeed::EpicStatus)
            } else if root("issue") || root("initiatives") || root("issues") {
                Some(RawNeed::FieldLookup)
            } else {
                None
            }
        }
    };
    need.map_or(Classified::Uncovered, Classified::Known)
}

/// The stderr note for a raw query: the covering command, the declared
/// non-goal, or an explicit invitation to change the interface.
pub fn hint(c: Classified) -> String {
    match c {
        Classified::Known(need) => match coverage(need) {
            Coverage::Command(cmd) => format!(
                "note: raw is an escape hatch; this looks like a routine need ({need:?}). Use: {}",
                cmd.usage()
            ),
            Coverage::NonGoal(NonGoal::DeleteIssue) => "note: lql deliberately has no delete; cancel it (lql update <ID> --state Canceled) or mark it Duplicate".to_string(),
        },
        Classified::Uncovered => "note: no lql command covers this: if you need it again, propose an interface change (lql issue) with this case".to_string(),
    }
}

/// One line of `raw.jsonl`. No free text field: it cannot hold a value.
#[derive(Debug, Clone, Serialize)]
pub struct RawLogEntry {
    pub ts: chrono::DateTime<chrono::Utc>,
    pub op: OperationKind,
    pub roots: Vec<FieldName>,
    pub need: Classified,
}

impl RawLogEntry {
    pub fn new(q: &ParsedQuery, ts: chrono::DateTime<chrono::Utc>) -> Self {
        Self {
            ts,
            op: q.op,
            roots: q.roots.clone(),
            need: classify(q),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::{Anonymized, Fixture};

    /// The 26 `raw` calls of the PRD, anonymized (T00).
    pub(crate) fn raw_case_names() -> Vec<String> {
        let dir = crate::fixtures::fixtures_dir().join("raw_cases");
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| format!("raw_cases/{}", e.unwrap().file_name().to_string_lossy()))
            .filter(|n| n.ends_with(".json"))
            .collect();
        names.sort();
        names
    }

    #[test]
    fn test_every_raw_case_deserializes_its_need() {
        let names = raw_case_names();
        assert_eq!(names.len(), 26, "the PRD analysed 26 raw calls: {names:?}");
        for name in names {
            let f = Fixture::<Anonymized>::load(&name);
            let needs: Vec<RawNeed> = serde_json::from_value(f.json()["needs"].clone())
                .unwrap_or_else(|e| panic!("{name}: unknown need: {e}"));
            assert!(!needs.is_empty(), "{name} declares no need");
        }
    }

    #[test]
    fn test_only_delete_is_a_non_goal() {
        let non_goals: Vec<RawNeed> = RawNeed::ALL
            .into_iter()
            .filter(|n| matches!(coverage(*n), Coverage::NonGoal(_)))
            .collect();
        assert_eq!(non_goals, vec![RawNeed::DeleteIssue]);
    }

    // --- T09 ---------------------------------------------------------------

    #[test]
    fn test_field_name_parser_never_emits_arguments_or_literals() {
        let q = r#"mutation { issueUpdate(id: "c61ca0d2-d4f9-45a2-acdf-688e588f45a8", input: {title: "Secret title", dueDate: null, type: duplicate}) { success issue { identifier } } }"#;
        let p = parse_query(q);
        assert_eq!(p.op, OperationKind::Mutation);
        let roots: Vec<&str> = p.roots.iter().map(FieldName::as_str).collect();
        assert_eq!(roots, ["issueUpdate"]);
        let all: Vec<&str> = p
            .fields
            .iter()
            .chain(&p.arg_keys)
            .map(FieldName::as_str)
            .collect();
        for leaked in ["Secret", "title_value", "c61ca0d2", "duplicate", "null"] {
            assert!(!all.contains(&leaked), "{leaked} leaked: {all:?}");
        }
        assert!(p.arg_keys.iter().any(|k| k.as_str() == "dueDate"));
        let line = serde_json::to_string(&RawLogEntry::new(&p, chrono::Utc::now())).unwrap();
        assert!(
            !line.contains("Secret") && !line.contains("c61ca0d2"),
            "{line}"
        );
    }

    #[test]
    fn test_classify_raw_fixtures() {
        for name in raw_case_names() {
            let f = Fixture::<Anonymized>::load(&name);
            let needs: Vec<RawNeed> = serde_json::from_value(f.json()["needs"].clone()).unwrap();
            for q in f.json()["queries"].as_array().unwrap() {
                let c = classify(&parse_query(q.as_str().unwrap()));
                match c {
                    Classified::Known(n) => {
                        assert!(needs.contains(&n), "{name}: {n:?} not in {needs:?}\n{q}")
                    }
                    Classified::Uncovered => panic!("{name}: uncovered\n{q}"),
                }
            }
        }
    }

    #[test]
    fn test_raw_hint_without_match_suggests_interface_change() {
        let c = classify(&parse_query("{ viewer { organization { name } } }"));
        assert_eq!(c, Classified::Uncovered);
        assert!(hint(c).contains("propose an interface change"));
        assert!(hint(Classified::Known(RawNeed::EpicOrder)).contains("lql epic view"));
    }

    use proptest::prelude::*;
    proptest! {
        /// No literal, whatever it contains, ever becomes a FieldName.
        #[test]
        fn prop_literals_never_leak(words in prop::collection::vec("[a-z0-9_-]{1,8}", 1..5)) {
            let lit = words.iter().map(|w| format!("lit{w}")).collect::<Vec<_>>().join(" ");
            let q = format!("{{ issues(filter: {{title: {{eq: \"{lit}\"}}}}) {{ nodes {{ id }} }} }}");
            let p = parse_query(&q);
            for f in p.fields.iter().chain(&p.roots).chain(&p.arg_keys) {
                prop_assert!(!f.as_str().starts_with("lit"), "{} leaked", f.as_str());
            }
        }
    }
}
