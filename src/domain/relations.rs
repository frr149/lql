//! Relations: kind and direction (PRD M6).
//!
//! `RelationKind` is closed by the schema (`IssueRelationType` = blocks |
//! duplicate | related | similar): a new Linear value fails to deserialize,
//! loudly, with the value in the error. Every edge carries its `Direction`,
//! so the inverse side (what `view` used to drop) cannot be lost, and
//! `meaning` is an exhaustive match over (kind, direction).

use super::ids::{IssueKey, IssueRef};
use clap::ValueEnum;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RelationKind {
    Blocks,
    Duplicate,
    Related,
    Similar,
}

impl RelationKind {
    pub fn api_name(self) -> &'static str {
        match self {
            RelationKind::Blocks => "blocks",
            RelationKind::Duplicate => "duplicate",
            RelationKind::Related => "related",
            RelationKind::Similar => "similar",
        }
    }
}

/// `Outgoing` = read from `relations` (this issue is Linear's `issueId`);
/// `Incoming` = read from `inverseRelations`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Direction {
    Outgoing,
    Incoming,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Edge {
    pub kind: RelationKind,
    pub direction: Direction,
    pub other: IssueKey,
}

/// What a relation means from the point of view of the issue being shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Meaning {
    Blocks,
    BlockedBy,
    DuplicateOf,
    DuplicatedBy,
    Related,
    Similar,
}

impl Meaning {
    pub fn label(self) -> &'static str {
        match self {
            Meaning::Blocks => "Blocks",
            Meaning::BlockedBy => "Blocked by",
            Meaning::DuplicateOf => "Duplicate of",
            Meaning::DuplicatedBy => "Duplicated by",
            Meaning::Related => "Related",
            Meaning::Similar => "Similar",
        }
    }
}

pub fn meaning(kind: RelationKind, dir: Direction) -> Meaning {
    match (kind, dir) {
        (RelationKind::Blocks, Direction::Outgoing) => Meaning::Blocks,
        (RelationKind::Blocks, Direction::Incoming) => Meaning::BlockedBy,
        (RelationKind::Duplicate, Direction::Outgoing) => Meaning::DuplicateOf,
        (RelationKind::Duplicate, Direction::Incoming) => Meaning::DuplicatedBy,
        (RelationKind::Related, _) => Meaning::Related,
        (RelationKind::Similar, _) => Meaning::Similar,
    }
}

/// What the user writes in argv. Parsed with clap's `ValueEnum` parser
/// (case-insensitive, with aliases) — the single relation-type parser.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum RelationArg {
    Blocks,
    #[value(alias = "blockedby")]
    BlockedBy,
    #[value(alias = "relates", alias = "relates-to", alias = "relatesto")]
    Related,
    #[value(
        alias = "duplicate",
        alias = "dup",
        alias = "duplicates",
        alias = "duplicateof"
    )]
    DuplicateOf,
}

impl RelationArg {
    pub fn parse(input: &str) -> Result<Self, String> {
        RelationArg::from_str(input, true).map_err(|_| {
            format!(
                "Unknown relation type \"{input}\". Available: blocks, blocked-by, related, duplicate-of"
            )
        })
    }

    pub fn display(self) -> &'static str {
        match self {
            RelationArg::Blocks => "blocks",
            RelationArg::BlockedBy => "blocked-by",
            RelationArg::Related => "related",
            RelationArg::DuplicateOf => "duplicate-of",
        }
    }
}

/// A relation to create. `from` is Linear's `issueId`, `to` its `relatedIssueId`.
#[derive(Debug, Clone, PartialEq)]
pub struct NewRelation {
    pub kind: RelationKind,
    pub from: IssueRef,
    pub to: IssueRef,
}

/// The only translation from argv to Linear's direction: `a <arg> b`.
pub fn new_relation(arg: RelationArg, a: IssueRef, b: IssueRef) -> NewRelation {
    match arg {
        RelationArg::Blocks => NewRelation {
            kind: RelationKind::Blocks,
            from: a,
            to: b,
        },
        RelationArg::BlockedBy => NewRelation {
            kind: RelationKind::Blocks,
            from: b,
            to: a,
        },
        RelationArg::Related => NewRelation {
            kind: RelationKind::Related,
            from: a,
            to: b,
        },
        RelationArg::DuplicateOf => NewRelation {
            kind: RelationKind::Duplicate,
            from: a,
            to: b,
        },
    }
}

/// A blocking edge, canonical: the same block read from either side is equal.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BlockEdge {
    pub blocker: IssueKey,
    pub blocked: IssueKey,
}

/// Edges of one issue node (`relations` + `inverseRelations`).
pub fn edges_from_node(node: &Value) -> Result<Vec<Edge>, String> {
    let mut edges = Vec::new();
    for (field, other_field, direction) in [
        ("relations", "relatedIssue", Direction::Outgoing),
        ("inverseRelations", "issue", Direction::Incoming),
    ] {
        let Some(nodes) = node[field]["nodes"].as_array() else {
            continue;
        };
        for r in nodes {
            let kind: RelationKind = serde_json::from_value(r["type"].clone())
                .map_err(|_| format!("Unknown relation type from Linear: {}", r["type"]))?;
            let other: IssueKey = r[other_field]["identifier"]
                .as_str()
                .ok_or("relation without identifier")?
                .parse()?;
            edges.push(Edge {
                kind,
                direction,
                other,
            });
        }
    }
    Ok(edges)
}

/// `true` when either relation page of the node was truncated by Linear.
pub fn relations_truncated(node: &Value) -> bool {
    ["relations", "inverseRelations"]
        .iter()
        .any(|f| node[*f]["pageInfo"]["hasNextPage"].as_bool() == Some(true))
}

/// Canonical blocking edges seen from `this` issue.
pub fn block_edges(this: &IssueKey, edges: &[Edge]) -> Vec<BlockEdge> {
    edges
        .iter()
        .filter(|e| e.kind == RelationKind::Blocks)
        .map(|e| match e.direction {
            Direction::Outgoing => BlockEdge {
                blocker: this.clone(),
                blocked: e.other.clone(),
            },
            Direction::Incoming => BlockEdge {
                blocker: e.other.clone(),
                blocked: this.clone(),
            },
        })
        .collect()
}

/// Edges grouped by meaning, for display: `[(Blocks, [A, B]), (BlockedBy, [C])]`.
pub fn grouped(edges: &[Edge]) -> Vec<(Meaning, Vec<IssueKey>)> {
    let mut out: Vec<(Meaning, Vec<IssueKey>)> = Vec::new();
    for e in edges {
        let m = meaning(e.kind, e.direction);
        match out.iter_mut().find(|(mm, _)| *mm == m) {
            Some((_, keys)) => {
                if !keys.contains(&e.other) {
                    keys.push(e.other.clone());
                }
            }
            None => out.push((m, vec![e.other.clone()])),
        }
    }
    out.sort_by_key(|(m, _)| *m);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::ids::IssueUuid;
    use proptest::prelude::*;
    use serde_json::json;

    fn k(s: &str) -> IssueKey {
        s.parse().unwrap()
    }
    fn r(s: &str) -> IssueRef {
        IssueRef {
            key: k(s),
            uuid: IssueUuid::from_linear(format!("u-{s}")),
        }
    }

    #[test]
    fn test_meaning_table() {
        use Direction::*;
        use RelationKind::*;
        let table = [
            (Blocks, Outgoing, Meaning::Blocks),
            (Blocks, Incoming, Meaning::BlockedBy),
            (Duplicate, Outgoing, Meaning::DuplicateOf),
            (Duplicate, Incoming, Meaning::DuplicatedBy),
            (Related, Outgoing, Meaning::Related),
            (Related, Incoming, Meaning::Related),
            (Similar, Outgoing, Meaning::Similar),
            (Similar, Incoming, Meaning::Similar),
        ];
        for (kind, dir, want) in table {
            assert_eq!(meaning(kind, dir), want, "{kind:?} {dir:?}");
        }
    }

    #[test]
    fn test_unknown_relation_kind_fails_loud() {
        let node = json!({"relations": {"nodes": [{"type": "mentions", "relatedIssue": {"identifier": "XA-1"}}]}});
        let err = edges_from_node(&node).unwrap_err();
        assert!(err.contains("mentions"), "{err}");
    }

    #[test]
    fn test_new_relation_blocked_by_swaps_ends() {
        let n = new_relation(RelationArg::BlockedBy, r("XA-1"), r("XA-2"));
        assert_eq!(
            (n.kind, n.from.key.to_string(), n.to.key.to_string()),
            (RelationKind::Blocks, "XA-2".into(), "XA-1".into())
        );
    }

    #[test]
    fn test_new_relation_duplicate_of_direction() {
        let n = new_relation(RelationArg::DuplicateOf, r("XA-1"), r("XA-2"));
        assert_eq!(
            (n.kind, n.from.key.to_string(), n.to.key.to_string()),
            (RelationKind::Duplicate, "XA-1".into(), "XA-2".into())
        );
    }

    #[test]
    fn test_normalize_relation_aliases() {
        for (s, want) in [
            ("blocks", RelationArg::Blocks),
            ("blocked-by", RelationArg::BlockedBy),
            ("blockedby", RelationArg::BlockedBy),
            ("relates", RelationArg::Related),
            ("related", RelationArg::Related),
            ("duplicate-of", RelationArg::DuplicateOf),
            ("dup", RelationArg::DuplicateOf),
            ("Duplicates", RelationArg::DuplicateOf),
        ] {
            assert_eq!(RelationArg::parse(s), Ok(want), "{s}");
        }
        assert!(
            RelationArg::parse("mentions")
                .unwrap_err()
                .contains("duplicate-of")
        );
    }

    proptest! {
        /// The same block read from A (outgoing) and from B (incoming) gives
        /// the same canonical BlockEdge.
        #[test]
        fn prop_symmetry(a in 1u32..50, b in 1u32..50) {
            prop_assume!(a != b);
            let (ka, kb) = (format!("XA-{a}"), format!("XA-{b}"));
            let from_a = json!({"relations": {"nodes": [{"type": "blocks", "relatedIssue": {"identifier": kb}}]}});
            let from_b = json!({"inverseRelations": {"nodes": [{"type": "blocks", "issue": {"identifier": ka}}]}});
            let ea = block_edges(&k(&ka), &edges_from_node(&from_a).unwrap());
            let eb = block_edges(&k(&kb), &edges_from_node(&from_b).unwrap());
            prop_assert_eq!(ea, eb);
        }
    }
}
