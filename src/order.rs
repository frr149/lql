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
    /// The nodes in this order, each with `position` and `sort_order` added.
    pub fn ranked_nodes(&self, nodes: &[Value]) -> Vec<Value> {
        self.issues
            .iter()
            .filter_map(|p| {
                let key = p.issue.key.to_string();
                let mut n = nodes
                    .iter()
                    .find(|n| n["identifier"].as_str() == Some(key.as_str()))?
                    .clone();
                n["position"] = serde_json::json!(p.rank.get());
                n["sort_order"] = serde_json::json!(p.sort_order.get());
                Some(n)
            })
            .collect()
    }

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

/// All issue nodes of a project, paginated, in response order (order them
/// with `ProjectOrder::from_nodes`, the single ranking).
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
    Ok(nodes)
}

/// Reads a project's order.
pub fn read_order(
    client: &dyn GraphQLClient,
    project: &ProjectRef,
) -> Result<ProjectOrder, String> {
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
        for node in page["nodes"]
            .as_array()
            .ok_or("Could not parse relations")?
        {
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

// ---------------------------------------------------------------------------
// M3: target of a move and a valid request
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    First,
    Last,
    After(IssueKey),
    Before(IssueKey),
}

impl Target {
    fn anchor(&self) -> Option<&IssueKey> {
        match self {
            Target::First | Target::Last => None,
            Target::After(k) | Target::Before(k) => Some(k),
        }
    }
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Target::First => f.write_str("--first"),
            Target::Last => f.write_str("--last"),
            Target::After(k) => write!(f, "--after {k}"),
            Target::Before(k) => write!(f, "--before {k}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuplicateInBlock(pub IssueKey);

impl fmt::Display for DuplicateInBlock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} is listed twice", self.0)
    }
}

/// The issues to move: non-empty, no repeats, in argument order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveBlock(Vec<IssueKey>);

impl MoveBlock {
    pub fn new(keys: Vec<IssueKey>) -> Result<Self, String> {
        if keys.is_empty() {
            return Err("nothing to move".into());
        }
        for (i, k) in keys.iter().enumerate() {
            if keys[..i].contains(k) {
                return Err(DuplicateInBlock(k.clone()).to_string());
            }
        }
        Ok(Self(keys))
    }
    pub fn keys(&self) -> &[IssueKey] {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnchorIsMoving(pub IssueKey);

/// A coherent request: the anchor is not part of the block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveRequest {
    block: MoveBlock,
    target: Target,
}

impl MoveRequest {
    pub fn new(block: MoveBlock, target: Target) -> Result<Self, AnchorIsMoving> {
        if let Some(a) = target.anchor()
            && block.keys().contains(a)
        {
            return Err(AnchorIsMoving(a.clone()));
        }
        Ok(Self { block, target })
    }
    pub fn block(&self) -> &MoveBlock {
        &self.block
    }
    pub fn target(&self) -> &Target {
        &self.target
    }
    /// The `lql epic move` arguments that perform this request.
    pub fn command(&self, epic: &str) -> String {
        let keys: Vec<String> = self.block.keys().iter().map(ToString::to_string).collect();
        format!("lql epic move {epic} {} {}", keys.join(" "), self.target)
    }
}

impl fmt::Display for AnchorIsMoving {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} is both moved and used as the anchor", self.0)
    }
}

// ---------------------------------------------------------------------------
// M4: the plan — empty vs mutations
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum MovePlan {
    /// Idempotency: zero mutations, by construction.
    AlreadyInPlace,
    Moves(NonEmpty<Mutation>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Mutation {
    pub issue: IssueRef,
    pub new_sort_order: SortOrder,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PlanError {
    NotInProject {
        missing: NonEmpty<IssueKey>,
        project: String,
    },
    AnchorNotInProject {
        anchor: IssueKey,
        project: String,
    },
    NoRoom {
        after: IssueKey,
        before: IssueKey,
    },
}

impl fmt::Display for PlanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PlanError::NotInProject { missing, project } => {
                let ks: Vec<String> = missing.iter().map(ToString::to_string).collect();
                write!(
                    f,
                    "{} not in project \"{project}\". Add it first: lql epic add <EPIC> {}",
                    ks.join(", "),
                    ks.join(" ")
                )
            }
            PlanError::AnchorNotInProject { anchor, project } => write!(
                f,
                "anchor {anchor} is not in project \"{project}\" (see lql epic view <EPIC>)"
            ),
            PlanError::NoRoom { after, before } => write!(
                f,
                "no room left between {after} and {before} (sortOrder too close). Move the block with --first or --last, then back"
            ),
        }
    }
}

/// Default gap between consecutive positions, like Linear's own (~1000).
const STEP: f64 = 1000.0;

/// Pure planner: where each issue of the block goes.
pub fn plan(order: &ProjectOrder, req: &MoveRequest) -> Result<MovePlan, PlanError> {
    let block = req.block().keys();
    let missing: Vec<IssueKey> = block
        .iter()
        .filter(|k| order.get(k).is_none())
        .cloned()
        .collect();
    if let Some(missing) = NonEmpty::new(missing) {
        return Err(PlanError::NotInProject {
            missing,
            project: order.project().name.clone(),
        });
    }
    let siblings: Vec<&Placed> = order
        .issues()
        .iter()
        .filter(|p| !block.contains(&p.issue.key))
        .collect();
    let insert_at = match req.target() {
        Target::First => 0,
        Target::Last => siblings.len(),
        Target::After(a) | Target::Before(a) => {
            let i = siblings
                .iter()
                .position(|p| &p.issue.key == a)
                .ok_or_else(|| PlanError::AnchorNotInProject {
                    anchor: a.clone(),
                    project: order.project().name.clone(),
                })?;
            if matches!(req.target(), Target::After(_)) {
                i + 1
            } else {
                i
            }
        }
    };

    // Already in place: the current sequence equals the wanted one.
    let mut wanted: Vec<&IssueKey> = siblings.iter().map(|p| &p.issue.key).collect();
    for (j, k) in block.iter().enumerate() {
        wanted.insert(insert_at + j, k);
    }
    let current: Vec<&IssueKey> = order.issues().iter().map(|p| &p.issue.key).collect();
    if wanted == current {
        return Ok(MovePlan::AlreadyInPlace);
    }

    let lo = insert_at.checked_sub(1).map(|i| siblings[i]);
    let hi = siblings.get(insert_at).copied();
    let values = gap_values(lo, hi, block.len())?;
    let muts: Vec<Mutation> = block
        .iter()
        .zip(values)
        .map(|(key, v)| Mutation {
            issue: order.get(key).expect("checked above").issue.clone(),
            new_sort_order: SortOrder::new(v).expect("finite arithmetic on finite values"),
        })
        .collect();
    Ok(MovePlan::Moves(
        NonEmpty::new(muts).expect("block is non-empty"),
    ))
}

/// `k` increasing values strictly between `lo` and `hi` (STEP apart at the
/// ends of the order; evenly spread in a gap, or `NoRoom`).
fn gap_values(lo: Option<&Placed>, hi: Option<&Placed>, k: usize) -> Result<Vec<f64>, PlanError> {
    Ok(match (lo, hi) {
        (None, None) => (0..k).map(|i| STEP * i as f64).collect(),
        (None, Some(h)) => (0..k)
            .map(|i| h.sort_order.get() - STEP * (k - i) as f64)
            .collect(),
        (Some(l), None) => (0..k)
            .map(|i| l.sort_order.get() + STEP * (i + 1) as f64)
            .collect(),
        (Some(l), Some(h)) => {
            let (lv, hv) = (l.sort_order.get(), h.sort_order.get());
            let step = (hv - lv) / (k + 1) as f64;
            let vs: Vec<f64> = (0..k).map(|i| lv + step * (i + 1) as f64).collect();
            let strictly_inside =
                vs.iter().all(|v| *v > lv && *v < hv) && vs.windows(2).all(|w| w[0] < w[1]);
            if !strictly_inside {
                return Err(PlanError::NoRoom {
                    after: l.issue.key.clone(),
                    before: h.issue.key.clone(),
                });
            }
            vs
        }
    })
}

/// `sortOrder` for one new issue at `target` (it has no key yet).
pub fn plan_new(order: &ProjectOrder, target: &Target) -> Result<SortOrder, PlanError> {
    let issues = order.issues();
    let at = match target {
        Target::First => 0,
        Target::Last => issues.len(),
        Target::After(a) | Target::Before(a) => {
            let i = issues
                .iter()
                .position(|p| &p.issue.key == a)
                .ok_or_else(|| PlanError::AnchorNotInProject {
                    anchor: a.clone(),
                    project: order.project().name.clone(),
                })?;
            if matches!(target, Target::After(_)) {
                i + 1
            } else {
                i
            }
        }
    };
    let lo = at.checked_sub(1).map(|i| &issues[i]);
    let hi = issues.get(at);
    let v = gap_values(lo, hi, 1)?[0];
    Ok(SortOrder::new(v).expect("finite"))
}

// ---------------------------------------------------------------------------
// M5: confirmation read back, not assumed
// ---------------------------------------------------------------------------

/// Proof that mutations were sent. Only `execute` returns one.
#[derive(Debug)]
pub struct WriteReceipt {
    project: ProjectRef,
    _private: (),
}

/// The order read AFTER writing. Only `reread` builds it.
#[derive(Debug, Clone)]
pub struct ReadBack(ProjectOrder);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VanishedAfterWrite(pub IssueKey);

impl fmt::Display for VanishedAfterWrite {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} is not in the project after the write (re-read)",
            self.0
        )
    }
}

/// A confirmed position. Built only from a `ReadBack`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PositionReport {
    issue: IssueKey,
    slot: Slot,
    neighbors: Neighbors,
    project: String,
    sort_order: SortOrder,
}

impl PositionReport {
    pub fn issue(&self) -> &IssueKey {
        &self.issue
    }
    pub fn slot(&self) -> Slot {
        self.slot
    }
    pub fn neighbors(&self) -> &Neighbors {
        &self.neighbors
    }

    /// `project "P": position 18/18 (last; after XA-1)`
    pub fn line(&self) -> String {
        let where_ = match &self.neighbors {
            Neighbors::Alone => "only issue".to_string(),
            Neighbors::First { before } => format!("first; before {before}"),
            Neighbors::Last { after } => format!("last; after {after}"),
            Neighbors::Between { after, before } => format!("after {after}; before {before}"),
        };
        format!(
            "project \"{}\": position {}/{} ({where_})",
            self.project,
            self.slot.rank(),
            self.slot.of()
        )
    }

    pub fn to_json(&self) -> Value {
        let (after, before) = match &self.neighbors {
            Neighbors::Alone => (None, None),
            Neighbors::First { before } => (None, Some(before)),
            Neighbors::Last { after } => (Some(after), None),
            Neighbors::Between { after, before } => (Some(after), Some(before)),
        };
        serde_json::json!({
            "project": self.project,
            "position": self.slot.rank().get(),
            "position_of": self.slot.of(),
            "after": after.map(ToString::to_string),
            "before": before.map(ToString::to_string),
            "sort_order": self.sort_order.get(),
        })
    }
}

impl ReadBack {
    pub fn order(&self) -> &ProjectOrder {
        &self.0
    }
    pub fn report(&self, key: &IssueKey) -> Result<PositionReport, VanishedAfterWrite> {
        let o = &self.0;
        match (o.slot_of(key), o.neighbors(key), o.get(key)) {
            (Some(slot), Some(neighbors), Some(placed)) => Ok(PositionReport {
                issue: key.clone(),
                slot,
                neighbors,
                project: o.project().name.clone(),
                sort_order: placed.sort_order,
            }),
            _ => Err(VanishedAfterWrite(key.clone())),
        }
    }
}

/// Where an issue ended up, for create / epic add / update outputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Placement {
    NoProject,
    Placed(PositionReport),
}

/// Sends the plan's mutations. `AlreadyInPlace` has no client call.
pub fn execute(
    client: &dyn GraphQLClient,
    project: &ProjectRef,
    plan: &MovePlan,
) -> Result<WriteReceipt, String> {
    match plan {
        MovePlan::AlreadyInPlace => {}
        MovePlan::Moves(muts) => {
            let total = muts.len().get();
            for (applied, m) in muts.iter().enumerate() {
                let partial = |why: String| {
                    format!(
                        "{why} ({applied}/{total} moves already applied in project \"{}\"; see lql epic view <EPIC> / lql epic check <EPIC>)",
                        project.name
                    )
                };
                let data = client
                    .query(
                        crate::queries::UPDATE_MUTATION,
                        serde_json::json!({
                            "id": m.issue.uuid.as_str(),
                            "input": {"sortOrder": m.new_sort_order.get()},
                        }),
                    )
                    .map_err(|e| partial(format!("moving {}: {e}", m.issue.key)))?;
                if data["issueUpdate"]["success"].as_bool() != Some(true) {
                    return Err(partial(format!(
                        "Linear rejected the new position of {}",
                        m.issue.key
                    )));
                }
            }
        }
    }
    Ok(WriteReceipt {
        project: project.clone(),
        _private: (),
    })
}

/// Receipt for a write done elsewhere in this module (e.g. `issueCreate`).
fn receipt_for(project: &ProjectRef) -> WriteReceipt {
    WriteReceipt {
        project: project.clone(),
        _private: (),
    }
}

/// The confirmed position of `key` right now (after a write elsewhere, e.g.
/// an `issueUpdate` that did not need to move it).
pub fn confirm(
    client: &dyn GraphQLClient,
    project: &ProjectRef,
    key: &IssueKey,
) -> Result<PositionReport, String> {
    reread(client, receipt_for(project))?
        .report(key)
        .map_err(|e| e.to_string())
}

pub fn reread(client: &dyn GraphQLClient, receipt: WriteReceipt) -> Result<ReadBack, String> {
    Ok(ReadBack(read_order(client, &receipt.project)?))
}

/// Moves `req` in `project`: read, plan, write, re-read. Returns the plan and
/// the order read back.
pub fn move_in_project(
    client: &dyn GraphQLClient,
    project: &ProjectRef,
    req: &MoveRequest,
) -> Result<(MovePlan, ReadBack), String> {
    let order = read_order(client, project)?;
    let plan = plan(&order, req).map_err(|e| e.to_string())?;
    let receipt = execute(client, project, &plan)?;
    Ok((plan, reread(client, receipt)?))
}

/// Creates an issue at `target` in `project`: the `sortOrder` goes in the
/// create (`preserveSortOrderOnCreate`); if Linear put it elsewhere, one
/// corrective move; the position returned is read back.
pub fn create_at(
    client: &dyn GraphQLClient,
    project: &ProjectRef,
    mut input: Value,
    target: &Target,
) -> Result<(Value, PositionReport), String> {
    let order = read_order(client, project)?;
    let so = plan_new(&order, target).map_err(|e| e.to_string())?;
    input["sortOrder"] = serde_json::json!(so.get());
    input["preserveSortOrderOnCreate"] = serde_json::json!(true);
    let data = client.query(
        crate::queries::CREATE_MUTATION,
        serde_json::json!({"input": input}),
    )?;
    let node = data
        .get("issueCreate")
        .and_then(|c| c.get("issue"))
        .filter(|n| !n.is_null())
        .cloned()
        .ok_or("Could not parse created issue from response")?;
    let key: IssueKey = node["identifier"]
        .as_str()
        .ok_or("created issue without identifier")?
        .parse()?;
    // The issue exists from here on: any later error must say so, or an
    // agent retries and creates a duplicate.
    let report = reread(client, receipt_for(project))
        .and_then(|back| ensure_at(client, project, back, &key, target))
        .map_err(|e| format!("created {key}, but its position could not be confirmed: {e}. Do not create it again; check with lql view {key}"))?;
    Ok((node, report))
}

/// Puts an existing issue of `project` at `target` and confirms it.
pub fn place_existing(
    client: &dyn GraphQLClient,
    project: &ProjectRef,
    keys: &[IssueKey],
    target: &Target,
) -> Result<Vec<PositionReport>, String> {
    let block = MoveBlock::new(keys.to_vec())?;
    let req = MoveRequest::new(block, target.clone()).map_err(|e| e.to_string())?;
    let (_, back) = move_in_project(client, project, &req)?;
    keys.iter()
        .map(|k| back.report(k).map_err(|e| e.to_string()))
        .collect()
}

/// If `key` is not where `target` says (Linear ignored the requested
/// `sortOrder`), moves it there and reads back again.
fn ensure_at(
    client: &dyn GraphQLClient,
    project: &ProjectRef,
    back: ReadBack,
    key: &IssueKey,
    target: &Target,
) -> Result<PositionReport, String> {
    let req = MoveRequest::new(MoveBlock::new(vec![key.clone()])?, target.clone())
        .map_err(|e| e.to_string())?;
    match plan(back.order(), &req).map_err(|e| e.to_string())? {
        MovePlan::AlreadyInPlace => back.report(key).map_err(|e| e.to_string()),
        fix @ MovePlan::Moves(_) => {
            let receipt = execute(client, project, &fix)?;
            reread(client, receipt)?
                .report(key)
                .map_err(|e| e.to_string())
        }
    }
}

// ---------------------------------------------------------------------------
// M7: order violations, with their proof
// ---------------------------------------------------------------------------

/// A blocking edge with both ends inside the project (built by `locate`).
#[derive(Debug, Clone, PartialEq)]
pub struct InProjectEdge {
    blocker: Placed,
    blocked: Placed,
}

impl ProjectOrder {
    /// `None` when an end is outside the project (or the edge is a self-loop).
    pub fn locate(&self, edge: &crate::domain::relations::BlockEdge) -> Option<InProjectEdge> {
        if edge.blocker == edge.blocked {
            return None;
        }
        Some(InProjectEdge {
            blocker: self.get(&edge.blocker)?.clone(),
            blocked: self.get(&edge.blocked)?.clone(),
        })
    }
}

/// Proof that the blocked issue sits above its blocker. Invariant
/// `blocked.rank < blocker.rank`, guaranteed by the private constructor.
#[derive(Debug, Clone, PartialEq)]
pub struct OrderViolation {
    blocker: Placed,
    blocked: Placed,
}

impl OrderViolation {
    fn from_edge(e: InProjectEdge) -> Option<Self> {
        (e.blocked.rank < e.blocker.rank).then_some(Self {
            blocker: e.blocker,
            blocked: e.blocked,
        })
    }
    pub fn blocker(&self) -> &Placed {
        &self.blocker
    }
    pub fn blocked(&self) -> &Placed {
        &self.blocked
    }
    /// Moves the blocked issue right after its blocker: the same request type
    /// `epic move` executes.
    pub fn fix(&self) -> MoveRequest {
        let block = MoveBlock::new(vec![self.blocked.issue.key.clone()]).expect("one key");
        MoveRequest::new(block, Target::After(self.blocker.issue.key.clone()))
            .expect("blocker != blocked (locate drops self-loops)")
    }
    pub fn line(&self) -> String {
        format!(
            "{} (#{}) is above {} (#{}), which blocks it",
            self.blocked.issue.key, self.blocked.rank, self.blocker.issue.key, self.blocker.rank
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum OrderCheck {
    Consistent { edges_checked: usize },
    Violated(NonEmpty<OrderViolation>),
}

pub fn check_order(
    order: &ProjectOrder,
    edges: &[crate::domain::relations::BlockEdge],
) -> OrderCheck {
    let mut uniq: Vec<&crate::domain::relations::BlockEdge> = Vec::new();
    for e in edges {
        if !uniq.contains(&e) {
            uniq.push(e);
        }
    }
    let located: Vec<InProjectEdge> = uniq.iter().filter_map(|e| order.locate(e)).collect();
    let checked = located.len();
    let mut violations: Vec<OrderViolation> = located
        .into_iter()
        .filter_map(OrderViolation::from_edge)
        .collect();
    violations.sort_by_key(|v| (v.blocked.rank, v.blocker.rank));
    match NonEmpty::new(violations) {
        Some(v) => OrderCheck::Violated(v),
        None => OrderCheck::Consistent {
            edges_checked: checked,
        },
    }
}

/// The sequence of moves that makes the order consistent, simulated in memory
/// (each fix can expose another, so it iterates to a fixpoint). `None` if the
/// blocking relations have a cycle (no order can satisfy them).
pub fn repair(
    order: &ProjectOrder,
    edges: &[crate::domain::relations::BlockEdge],
) -> Option<Vec<MoveRequest>> {
    let mut current = order.clone();
    let mut moves = Vec::new();
    let limit = order.len() * order.len() + 1;
    for _ in 0..limit {
        match check_order(&current, edges) {
            OrderCheck::Consistent { .. } => return Some(moves),
            OrderCheck::Violated(vs) => {
                // Fix the lowest blocker first: its blocked issue lands below
                // every other blocker it might have.
                let v = vs
                    .iter()
                    .max_by_key(|v| v.blocker.rank)
                    .expect("non-empty")
                    .clone();
                let req = v.fix();
                let p = plan(&current, &req).ok()?;
                current = current.with_applied(&p);
                moves.push(req);
            }
        }
    }
    None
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
        assert!(
            ProjectOrder::from_nodes(project(), &[node("XA-1", 1.0), node("XA-1", 2.0)]).is_err()
        );
        assert!(SortOrder::new(f64::NAN).is_none());
        assert!(
            ProjectOrder::from_nodes(project(), &[json!({"id": "u", "identifier": "XA-1"})])
                .is_err()
        );
    }

    #[test]
    fn test_neighbors_alone_first_last() {
        let o = ProjectOrder::from_nodes(project(), &[node("XA-1", 1.0)]).unwrap();
        assert_eq!(
            o.neighbors(&"XA-1".parse().unwrap()),
            Some(Neighbors::Alone)
        );
        let o =
            ProjectOrder::from_nodes(project(), &[node("XA-1", 1.0), node("XA-2", 2.0)]).unwrap();
        assert!(matches!(
            o.neighbors(&"XA-1".parse().unwrap()),
            Some(Neighbors::First { .. })
        ));
        assert!(matches!(
            o.neighbors(&"XA-2".parse().unwrap()),
            Some(Neighbors::Last { .. })
        ));
        assert_eq!(o.neighbors(&"XA-9".parse().unwrap()), None);
    }

    // --- T04: planner ---------------------------------------------------

    fn k(s: &str) -> IssueKey {
        s.parse().unwrap()
    }

    fn order_of(vals: &[f64]) -> ProjectOrder {
        let nodes: Vec<Value> = vals
            .iter()
            .enumerate()
            .map(|(i, v)| node(&format!("XA-{}", i + 1), *v))
            .collect();
        ProjectOrder::from_nodes(project(), &nodes).unwrap()
    }

    fn req(keys: &[&str], target: Target) -> MoveRequest {
        MoveRequest::new(
            MoveBlock::new(keys.iter().map(|s| k(s)).collect()).unwrap(),
            target,
        )
        .unwrap()
    }

    fn apply(o: &ProjectOrder, r: &MoveRequest) -> ProjectOrder {
        o.with_applied(&plan(o, r).unwrap())
    }

    fn keys(o: &ProjectOrder) -> Vec<String> {
        o.keys().iter().map(ToString::to_string).collect()
    }

    #[test]
    fn test_plan_after_anchor() {
        let o = order_of(&[1.0, 2.0, 3.0, 4.0]);
        let after = apply(&o, &req(&["XA-4"], Target::After(k("XA-1"))));
        assert_eq!(keys(&after), ["XA-1", "XA-4", "XA-2", "XA-3"]);
    }

    #[test]
    fn test_plan_first_last_and_already_in_place() {
        let o = order_of(&[1.0, 2.0, 3.0]);
        assert_eq!(
            keys(&apply(&o, &req(&["XA-3"], Target::First))),
            ["XA-3", "XA-1", "XA-2"]
        );
        assert_eq!(
            keys(&apply(&o, &req(&["XA-1"], Target::Last))),
            ["XA-2", "XA-3", "XA-1"]
        );
        assert_eq!(
            plan(&o, &req(&["XA-3"], Target::Last)),
            Ok(MovePlan::AlreadyInPlace)
        );
        assert_eq!(
            plan(&o, &req(&["XA-2"], Target::After(k("XA-1")))),
            Ok(MovePlan::AlreadyInPlace)
        );
    }

    #[test]
    fn test_epic_move_anchor_not_in_project_is_error() {
        let o = order_of(&[1.0, 2.0]);
        assert!(matches!(
            plan(&o, &req(&["XA-1"], Target::After(k("XA-9")))),
            Err(PlanError::AnchorNotInProject { .. })
        ));
        assert!(matches!(
            plan(&o, &req(&["XA-7"], Target::First)),
            Err(PlanError::NotInProject { .. })
        ));
    }

    #[test]
    fn test_move_request_rejects_anchor_in_block() {
        let block = MoveBlock::new(vec![k("XA-1"), k("XA-2")]).unwrap();
        assert_eq!(
            MoveRequest::new(block, Target::After(k("XA-2"))),
            Err(AnchorIsMoving(k("XA-2")))
        );
    }

    #[test]
    fn test_move_block_rejects_duplicates() {
        assert!(MoveBlock::new(vec![k("XA-1"), k("XA-1")]).is_err());
        assert!(MoveBlock::new(vec![]).is_err());
    }

    #[test]
    fn test_plan_no_room() {
        let o = order_of(&[1.0, 1.0 + f64::EPSILON, 10.0]);
        let r = req(&["XA-3"], Target::After(k("XA-1")));
        assert!(matches!(plan(&o, &r), Err(PlanError::NoRoom { .. })));
    }

    #[test]
    fn test_fixture_26nov_reorder_in_one_command() {
        // AX-15: on 26-nov six issues were placed with six raw mutations. One
        // `epic move … --first` with the decided order does the same.
        let o = order_of(&[
            -150488.0, -149525.0, -148593.0, -147654.0, -146700.0, -160000.0,
        ]);
        // XA-6 first, then 5, 4, 3, 2, 1 (the decided order).
        let r = req(
            &["XA-6", "XA-5", "XA-4", "XA-3", "XA-2", "XA-1"],
            Target::First,
        );
        assert_eq!(
            keys(&apply(&o, &r)),
            ["XA-6", "XA-5", "XA-4", "XA-3", "XA-2", "XA-1"]
        );
    }

    use proptest::prelude::*;

    fn arb_case() -> impl Strategy<Value = (Vec<f64>, Vec<usize>, u8, usize)> {
        (2usize..9).prop_flat_map(|n| {
            (
                prop::collection::vec(-1.0e6f64..1.0e6, n),
                prop::sample::subsequence((0..n).collect::<Vec<_>>(), 1..n).prop_shuffle(),
                0u8..4,
                0usize..n,
            )
        })
    }

    fn target_for(kind: u8, anchor: &str) -> Target {
        match kind {
            0 => Target::First,
            1 => Target::Last,
            2 => Target::After(k(anchor)),
            _ => Target::Before(k(anchor)),
        }
    }

    /// (order, request) with an anchor that is not moving.
    fn build(
        vals: &[f64],
        block: &[usize],
        kind: u8,
        anchor: usize,
    ) -> Option<(ProjectOrder, MoveRequest)> {
        let o = order_of(vals);
        let names: Vec<String> = block.iter().map(|i| format!("XA-{}", i + 1)).collect();
        let anchor = format!("XA-{}", anchor + 1);
        if kind >= 2 && names.contains(&anchor) {
            return None;
        }
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        Some((o, req(&refs, target_for(kind, &anchor))))
    }

    proptest! {
        #[test]
        fn prop_order_preserved((vals, block, kind, anchor) in arb_case()) {
            let Some((o, r)) = build(&vals, &block, kind, anchor) else { return Ok(()) };
            let Ok(p) = plan(&o, &r) else { return Ok(()) };
            let after = o.with_applied(&p);
            let moving = r.block().keys();
            let before_rest: Vec<IssueKey> = o.keys().into_iter().filter(|x| !moving.contains(x)).collect();
            let after_rest: Vec<IssueKey> = after.keys().into_iter().filter(|x| !moving.contains(x)).collect();
            prop_assert_eq!(before_rest, after_rest);
        }

        #[test]
        fn prop_block_contiguous_and_anchor_respected((vals, block, kind, anchor) in arb_case()) {
            let Some((o, r)) = build(&vals, &block, kind, anchor) else { return Ok(()) };
            let Ok(p) = plan(&o, &r) else { return Ok(()) };
            let after = o.with_applied(&p).keys();
            let moving = r.block().keys();
            let start = after.iter().position(|x| x == &moving[0]).unwrap();
            prop_assert_eq!(&after[start..start + moving.len()], moving);
            match r.target() {
                Target::First => prop_assert_eq!(start, 0),
                Target::Last => prop_assert_eq!(start + moving.len(), after.len()),
                Target::After(a) => prop_assert_eq!(&after[start - 1], a),
                Target::Before(b) => prop_assert_eq!(&after[start + moving.len()], b),
            }
        }

        #[test]
        fn prop_no_collision((vals, block, kind, anchor) in arb_case()) {
            let Some((o, r)) = build(&vals, &block, kind, anchor) else { return Ok(()) };
            let Ok(MovePlan::Moves(muts)) = plan(&o, &r) else { return Ok(()) };
            for m in &muts {
                for p in o.issues() {
                    if !r.block().keys().contains(&p.issue.key) {
                        prop_assert_ne!(m.new_sort_order, p.sort_order);
                    }
                }
            }
        }

        #[test]
        fn prop_idempotent((vals, block, kind, anchor) in arb_case()) {
            let Some((o, r)) = build(&vals, &block, kind, anchor) else { return Ok(()) };
            let Ok(p) = plan(&o, &r) else { return Ok(()) };
            let after = o.with_applied(&p);
            prop_assert_eq!(plan(&after, &r), Ok(MovePlan::AlreadyInPlace));
        }

        #[test]
        fn prop_round_trip((vals, block, kind, anchor) in arb_case()) {
            // Move one issue somewhere, then back after its original
            // predecessor (or first): the initial order returns.
            let Some((o, r)) = build(&vals, &block[..1], kind, anchor) else { return Ok(()) };
            let x = r.block().keys()[0].clone();
            let back_target = match o.neighbors(&x).unwrap() {
                Neighbors::Alone | Neighbors::First { .. } => Target::First,
                Neighbors::Last { after } | Neighbors::Between { after, .. } => Target::After(after),
            };
            let Ok(p) = plan(&o, &r) else { return Ok(()) };
            let moved = o.with_applied(&p);
            let back = MoveRequest::new(MoveBlock::new(vec![x]).unwrap(), back_target).unwrap();
            let Ok(p2) = plan(&moved, &back) else { return Ok(()) };
            prop_assert_eq!(moved.with_applied(&p2).keys(), o.keys());
        }

        #[test]
        fn prop_composition(vals in prop::collection::vec(-1.0e6f64..1.0e6, 4..9)) {
            // move X --after Y, then move Z --after X == move X Z --after Y
            let o = order_of(&vals);
            let (y, x, z) = (k("XA-1"), k("XA-3"), k("XA-4"));
            let one = MoveRequest::new(MoveBlock::new(vec![x.clone()]).unwrap(), Target::After(y.clone())).unwrap();
            let two = MoveRequest::new(MoveBlock::new(vec![z.clone()]).unwrap(), Target::After(x.clone())).unwrap();
            let both = MoveRequest::new(MoveBlock::new(vec![x, z]).unwrap(), Target::After(y)).unwrap();
            let (Ok(p1), Ok(pb)) = (plan(&o, &one), plan(&o, &both)) else { return Ok(()) };
            let mid = o.with_applied(&p1);
            let Ok(p2) = plan(&mid, &two) else { return Ok(()) };
            prop_assert_eq!(mid.with_applied(&p2).keys(), o.with_applied(&pb).keys());
        }
    }

    // --- T06: order vs blocking relations -----------------------------------

    use crate::domain::relations::BlockEdge;

    fn edge(blocker: &str, blocked: &str) -> BlockEdge {
        BlockEdge {
            blocker: k(blocker),
            blocked: k(blocked),
        }
    }

    #[test]
    fn test_check_order_detects_blocked_above_blocker() {
        let o = order_of(&[1.0, 2.0, 3.0]);
        let check = check_order(&o, &[edge("XA-3", "XA-1"), edge("XA-1", "XA-2")]);
        let OrderCheck::Violated(vs) = check else {
            panic!("expected a violation")
        };
        assert_eq!(vs.len().get(), 1);
        let v = vs.first();
        assert_eq!(
            (
                v.blocked().issue.key.to_string(),
                v.blocker().issue.key.to_string()
            ),
            ("XA-1".into(), "XA-3".into())
        );
        assert_eq!(v.line(), "XA-1 (#1) is above XA-3 (#3), which blocks it");
        assert_eq!(v.fix().command("E"), "lql epic move E XA-1 --after XA-3");
        assert_eq!(
            check_order(&o, &[edge("XA-1", "XA-2")]),
            OrderCheck::Consistent { edges_checked: 1 }
        );
    }

    #[test]
    fn test_locate_drops_external_edges() {
        let o = order_of(&[1.0, 2.0]);
        assert!(o.locate(&edge("XA-9", "XA-1")).is_none());
        assert!(o.locate(&edge("XA-1", "XA-1")).is_none());
        assert!(o.locate(&edge("XA-2", "XA-1")).is_some());
        assert_eq!(
            check_order(&o, &[edge("XA-9", "XA-1")]),
            OrderCheck::Consistent { edges_checked: 0 }
        );
    }

    /// Random DAG on n nodes (edges only from lower to higher label) and a
    /// random order of the labels.
    fn arb_dag() -> impl Strategy<Value = (Vec<f64>, Vec<(usize, usize)>)> {
        (2usize..8).prop_flat_map(|n| {
            (
                prop::collection::vec(-1.0e4f64..1.0e4, n),
                prop::collection::vec((0..n, 0..n), 0..10),
            )
        })
    }

    proptest! {
        #[test]
        fn prop_linear_extension_has_no_violation(n in 2usize..9, raw in prop::collection::vec((0usize..8, 0usize..8), 0..12)) {
            // Order = labels 1..n by position; edges i -> j only with i < j.
            let o = order_of(&(0..n).map(|i| i as f64).collect::<Vec<_>>());
            let edges: Vec<BlockEdge> = raw.into_iter().filter(|(a, b)| a < b && *b < n)
                .map(|(a, b)| edge(&format!("XA-{}", a + 1), &format!("XA-{}", b + 1))).collect();
            let consistent = matches!(check_order(&o, &edges), OrderCheck::Consistent { .. });
            prop_assert!(consistent);
        }

        #[test]
        fn prop_exactness((vals, raw) in arb_dag()) {
            let o = order_of(&vals);
            let n = vals.len();
            let edges: Vec<BlockEdge> = raw.iter().map(|(a, b)| edge(&format!("XA-{}", a + 1), &format!("XA-{}", b + 1))).collect();
            // Oracle: pairs (a blocks b) with pos(b) < pos(a), a != b, deduped.
            let pos = |x: usize| o.slot_of(&k(&format!("XA-{}", x + 1))).unwrap().rank().get();
            let mut want: Vec<(String, String)> = raw.iter().filter(|(a, b)| a != b && *a < n && *b < n && pos(*b) < pos(*a))
                .map(|(a, b)| (format!("XA-{}", b + 1), format!("XA-{}", a + 1))).collect();
            want.sort(); want.dedup();
            let mut got: Vec<(String, String)> = match check_order(&o, &edges) {
                OrderCheck::Consistent { .. } => vec![],
                OrderCheck::Violated(vs) => vs.iter().map(|v| (v.blocked().issue.key.to_string(), v.blocker().issue.key.to_string())).collect(),
            };
            got.sort();
            prop_assert_eq!(got, want);
        }

        #[test]
        fn prop_fix_converges((vals, raw) in arb_dag()) {
            // Acyclic: only edges from lower to higher label.
            let o = order_of(&vals);
            let edges: Vec<BlockEdge> = raw.iter().filter(|(a, b)| a < b)
                .map(|(a, b)| edge(&format!("XA-{}", a + 1), &format!("XA-{}", b + 1))).collect();
            let moves = repair(&o, &edges).expect("a DAG can always be repaired");
            let mut cur = o.clone();
            for m in &moves {
                cur = cur.with_applied(&plan(&cur, m).unwrap());
            }
            let consistent = matches!(check_order(&cur, &edges), OrderCheck::Consistent { .. });
            prop_assert!(consistent);
        }
    }
}
