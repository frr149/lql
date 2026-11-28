//! Linear's manual order of a project (PRD M2–M5, M7).
//!
//! The order of an epic is the ascending `sortOrder` of its backing project's
//! issues (PRD D1). Everything here is built from what Linear returned:
//! [`ProjectOrder`] only exists sorted, ranked and without duplicates; a
//! position printed as confirmed only exists after re-reading (see
//! [`ReadBack`]).

use crate::client::GraphQLClient;
use crate::domain::ids::{IssueKey, IssueRef, IssueUuid, ProjectRef};
use serde::Serialize;
use serde_json::Value;
use std::cmp::Ordering;
use std::fmt;
use std::num::NonZeroUsize;

// ---------------------------------------------------------------------------
// NonEmpty
// ---------------------------------------------------------------------------

/// A `Vec` that cannot be empty.
#[derive(Debug, Clone, PartialEq)]
pub struct NonEmpty<T>(Vec<T>);

impl<T> NonEmpty<T> {
    pub fn new(v: Vec<T>) -> Option<Self> {
        if v.is_empty() { None } else { Some(Self(v)) }
    }
    pub fn as_slice(&self) -> &[T] {
        &self.0
    }
    pub fn first(&self) -> &T {
        &self.0[0]
    }
    pub fn len(&self) -> NonZeroUsize {
        NonZeroUsize::new(self.0.len()).expect("non-empty")
    }
    pub fn into_vec(self) -> Vec<T> {
        self.0
    }
    pub fn iter(&self) -> std::slice::Iter<'_, T> {
        self.0.iter()
    }
}

impl<'a, T> IntoIterator for &'a NonEmpty<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

// ---------------------------------------------------------------------------
// M2: value and position in the manual order
// ---------------------------------------------------------------------------

/// A finite `sortOrder`. NaN cannot be built, so comparisons are total.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(transparent)]
pub struct SortOrder(f64);

impl SortOrder {
    pub fn new(v: f64) -> Option<Self> {
        v.is_finite().then_some(Self(v))
    }
    pub fn get(self) -> f64 {
        self.0
    }
}

impl Eq for SortOrder {}
impl PartialOrd for SortOrder {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for SortOrder {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.total_cmp(&other.0)
    }
}

/// Position 1..N. There is no position 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub struct Rank(NonZeroUsize);

impl Rank {
    pub fn get(self) -> usize {
        self.0.get()
    }
}

/// `rank` of `of`; invariant `rank <= of` (private constructor).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Slot {
    rank: Rank,
    of: NonZeroUsize,
}

impl Slot {
    pub fn rank(&self) -> Rank {
        self.rank
    }
    pub fn of(&self) -> usize {
        self.of.get()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    pub issue: IssueRef,
    pub sort_order: SortOrder,
    pub rank: Rank,
}

/// The neighbours of an issue in the order. `Alone` is a domain case, not a
/// pair of `None`s.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Neighbors {
    Alone,
    First { before: IssueKey },
    Last { after: IssueKey },
    Between { after: IssueKey, before: IssueKey },
}

/// The order of a project as Linear returned it: sorted by `SortOrder`,
/// ranked 1..N, no repeated key. Only `from_nodes` builds it.
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectOrder {
    project: ProjectRef,
    issues: Vec<Placed>,
}

impl ProjectOrder {
    /// Parses issue nodes (`id`, `identifier`, `sortOrder`) of one project.
    pub fn from_nodes(project: ProjectRef, nodes: &[Value]) -> Result<Self, String> {
        let mut parsed: Vec<(IssueRef, SortOrder)> = Vec::with_capacity(nodes.len());
        for n in nodes {
            let key: IssueKey = n["identifier"]
                .as_str()
                .ok_or("issue node without identifier")?
                .parse()?;
            let uuid = IssueUuid::from_linear(n["id"].as_str().ok_or("issue node without id")?);
            let so = n["sortOrder"]
                .as_f64()
                .and_then(SortOrder::new)
                .ok_or_else(|| format!("{key}: missing or non-finite sortOrder"))?;
            if parsed.iter().any(|(r, _)| r.key == key) {
                return Err(format!("{key} appears twice in project {}", project.name));
            }
            parsed.push((IssueRef { key, uuid }, so));
        }
        Ok(Self::from_parsed(project, parsed))
    }

    fn from_parsed(project: ProjectRef, mut parsed: Vec<(IssueRef, SortOrder)>) -> Self {
        // Ties (equal sortOrder) are broken by key, so the order is total and
        // independent of the response order.
        parsed.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.key.cmp(&b.0.key)));
        let issues = parsed
            .into_iter()
            .enumerate()
            .map(|(i, (issue, sort_order))| Placed {
                issue,
                sort_order,
                rank: Rank(NonZeroUsize::new(i + 1).expect("i + 1 > 0")),
            })
            .collect();
        Self { project, issues }
    }

    pub fn project(&self) -> &ProjectRef {
        &self.project
    }
    pub fn issues(&self) -> &[Placed] {
        &self.issues
    }
    pub fn len(&self) -> usize {
        self.issues.len()
    }
    pub fn is_empty(&self) -> bool {
        self.issues.is_empty()
    }
    pub fn keys(&self) -> Vec<IssueKey> {
        self.issues.iter().map(|p| p.issue.key.clone()).collect()
    }
    pub fn get(&self, key: &IssueKey) -> Option<&Placed> {
        self.issues.iter().find(|p| &p.issue.key == key)
    }

    /// `None` = the issue is not in the project (a real absence).
    pub fn slot_of(&self, key: &IssueKey) -> Option<Slot> {
        let p = self.get(key)?;
        Some(Slot {
            rank: p.rank,
            of: NonZeroUsize::new(self.issues.len()).expect("contains key"),
        })
    }

    pub fn neighbors(&self, key: &IssueKey) -> Option<Neighbors> {
        let i = self.issues.iter().position(|p| &p.issue.key == key)?;
        let prev = i.checked_sub(1).map(|j| self.issues[j].issue.key.clone());
        let next = self.issues.get(i + 1).map(|p| p.issue.key.clone());
        Some(match (prev, next) {
            (None, None) => Neighbors::Alone,
            (None, Some(before)) => Neighbors::First { before },
            (Some(after), None) => Neighbors::Last { after },
            (Some(after), Some(before)) => Neighbors::Between { after, before },
        })
    }

    /// Applies planned mutations in memory (for `fix` convergence and tests).
    pub fn with_applied(&self, plan: &MovePlan) -> ProjectOrder {
        let MovePlan::Moves(muts) = plan else {
            return self.clone();
        };
        let parsed = self
            .issues
            .iter()
            .map(|p| {
                let so = muts
                    .iter()
                    .find(|m| m.issue.key == p.issue.key)
                    .map_or(p.sort_order, |m| m.new_sort_order);
                (p.issue.clone(), so)
            })
            .collect();
        Self::from_parsed(self.project.clone(), parsed)
    }
}

// ---------------------------------------------------------------------------
// Reading the order from Linear
// ---------------------------------------------------------------------------

/// All issue nodes of a project, paginated, sorted by `sortOrder`.
pub fn fetch_project_nodes(
    client: &dyn GraphQLClient,
    project_id: &str,
) -> Result<Vec<Value>, String> {
    let mut nodes = Vec::new();
    let mut after: Option<String> = None;
    loop {
        let data = client.query(
            crate::queries::PROJECT_ORDER_QUERY,
            serde_json::json!({"projectId": project_id, "first": 250, "after": after}),
        )?;
        let page = &data["issues"];
        let page_nodes = page["nodes"]
            .as_array()
            .ok_or("Could not parse project issues from response")?;
        nodes.extend(page_nodes.iter().cloned());
        if page["pageInfo"]["hasNextPage"].as_bool() == Some(true) {
            after = page["pageInfo"]["endCursor"].as_str().map(str::to_string);
            if after.is_none() {
                return Err("Linear reported another page without a cursor".into());
            }
        } else {
            break;
        }
    }
    nodes.sort_by(|a, b| {
        let so = |n: &Value| n["sortOrder"].as_f64().unwrap_or(f64::NAN);
        so(a).total_cmp(&so(b)).then_with(|| {
            a["identifier"]
                .as_str()
                .unwrap_or("")
                .cmp(b["identifier"].as_str().unwrap_or(""))
        })
    });
    Ok(nodes)
}

/// Reads a project's order.
pub fn read_order(client: &dyn GraphQLClient, project: &ProjectRef) -> Result<ProjectOrder, String> {
    let nodes = fetch_project_nodes(client, project.id.as_str())?;
    ProjectOrder::from_nodes(project.clone(), &nodes)
}

/// Relations (both directions) of every issue of a project: one root-level,
/// bounded query per page, plus one follow-up per issue whose relation page
/// Linear truncated.
pub fn read_relations(
    client: &dyn GraphQLClient,
    project_id: &str,
) -> Result<Vec<(IssueKey, Vec<crate::domain::relations::Edge>)>, String> {
    use crate::domain::relations::{edges_from_node, relations_truncated};
    let mut out = Vec::new();
    let mut after: Option<String> = None;
    loop {
        let data = client.query(
            crate::queries::EPIC_RELATIONS_QUERY,
            serde_json::json!({"projectId": project_id, "first": 100, "after": after}),
        )?;
        let page = &data["issues"];
        for node in page["nodes"].as_array().ok_or("Could not parse relations")? {
            let key: IssueKey = node["identifier"]
                .as_str()
                .ok_or("relation node without identifier")?
                .parse()?;
            let edges = if relations_truncated(node) {
                let full = client.query(
                    crate::queries::ISSUE_RELATIONS_QUERY,
                    serde_json::json!({"filter": {
                        "team": {"key": {"eq": key.team().as_str()}},
                        "number": {"eq": key.number()},
                    }}),
                )?;
                let full_node = &full["issues"]["nodes"][0];
                edges_from_node(full_node)?
            } else {
                edges_from_node(node)?
            };
            out.push((key, edges));
        }
        if page["pageInfo"]["hasNextPage"].as_bool() == Some(true) {
            after = page["pageInfo"]["endCursor"].as_str().map(str::to_string);
            if after.is_none() {
                return Err("Linear reported another page without a cursor".into());
            }
        } else {
            break;
        }
    }
    Ok(out)
}

impl fmt::Display for Rank {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

// Placeholder for M4 (filled in by T04); referenced by `with_applied`.
#[derive(Debug, Clone, PartialEq)]
pub enum MovePlan {
    AlreadyInPlace,
    Moves(NonEmpty<Mutation>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Mutation {
    pub issue: IssueRef,
    pub new_sort_order: SortOrder,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::ids::ProjectId;
    use serde_json::json;

    pub(crate) fn project() -> ProjectRef {
        ProjectRef {
            id: ProjectId::from_linear("p"),
            name: "P".into(),
        }
    }

    fn node(key: &str, so: f64) -> Value {
        json!({"id": format!("uuid-{key}"), "identifier": key, "sortOrder": so})
    }

    #[test]
    fn test_project_order_from_nodes_sorts_and_ranks() {
        let o = ProjectOrder::from_nodes(
            project(),
            &[node("XA-1", -1.0), node("XA-2", -3.0), node("XA-3", -2.0)],
        )
        .unwrap();
        let keys: Vec<String> = o.keys().iter().map(ToString::to_string).collect();
        assert_eq!(keys, ["XA-2", "XA-3", "XA-1"]);
        let ranks: Vec<usize> = o.issues().iter().map(|p| p.rank.get()).collect();
        assert_eq!(ranks, [1, 2, 3]);
        let k: IssueKey = "XA-3".parse().unwrap();
        assert_eq!(o.slot_of(&k).unwrap().rank().get(), 2);
        assert_eq!(o.slot_of(&k).unwrap().of(), 3);
        assert_eq!(
            o.neighbors(&k),
            Some(Neighbors::Between {
                after: "XA-2".parse().unwrap(),
                before: "XA-1".parse().unwrap()
            })
        );
    }

    #[test]
    fn test_project_order_rejects_duplicates_and_nan() {
        assert!(ProjectOrder::from_nodes(project(), &[node("XA-1", 1.0), node("XA-1", 2.0)]).is_err());
        assert!(SortOrder::new(f64::NAN).is_none());
        assert!(ProjectOrder::from_nodes(project(), &[json!({"id": "u", "identifier": "XA-1"})]).is_err());
    }

    #[test]
    fn test_neighbors_alone_first_last() {
        let o = ProjectOrder::from_nodes(project(), &[node("XA-1", 1.0)]).unwrap();
        assert_eq!(o.neighbors(&"XA-1".parse().unwrap()), Some(Neighbors::Alone));
        let o = ProjectOrder::from_nodes(project(), &[node("XA-1", 1.0), node("XA-2", 2.0)]).unwrap();
        assert!(matches!(o.neighbors(&"XA-1".parse().unwrap()), Some(Neighbors::First { .. })));
        assert!(matches!(o.neighbors(&"XA-2".parse().unwrap()), Some(Neighbors::Last { .. })));
        assert_eq!(o.neighbors(&"XA-9".parse().unwrap()), None);
    }
}
