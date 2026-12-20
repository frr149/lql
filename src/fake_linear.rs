//! `FakeLinear`: the single test double of the Linear API (PRD T00b, P21).
//!
//! An in-memory Linear that **applies** the mutations lql sends and answers its
//! queries with Linear's shape. It is the only other `GraphQLClient` besides the
//! real `Client` (enforced by `tests/meta_tests.rs::test_single_linear_double`):
//! a test that needs Linear to behave in a particular way configures this fake
//! (state, faults, adverse options) instead of writing a new mock.
//!
//! Every Linear behaviour it models cites where it was observed:
//!
//! - **A new issue goes to the top**: Linear gives it a `sortOrder` about 1000
//!   below the team minimum. Source: `tests/fixtures/epic_order_28nov.json`
//!   (consecutive creations −160930, −161838, −162849…; also for an issue
//!   created without a project).
//! - **`issueUpdate { projectId }` keeps the previous `sortOrder`**. Source:
//!   same fixture, the two issues moved into the project with `update --project`
//!   kept −133696 and −75503 and landed at the bottom.
//! - **"Query too complex"** for an `issues` connection nested under `projects`.
//!   Source: `tests/fixtures/raw_cases/22..25-epic-order.json` (28-nov); the same
//!   data asked with root-level `issues(filter: {project…})` succeeded.
//! - **`issueCreate` honours `sortOrder` with `preserveSortOrderOnCreate`**:
//!   assumed from the schema field name (`docs/linear-schema.md`); checked
//!   against the real API by `contract_linear_sort_order_on_create` (`#[ignore]`).
//!   `ignore_create_sort_order` simulates Linear not honouring it.
//!
//! Compiled only for tests.

use crate::client::GraphQLClient;
use crate::queries as q;
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

/// A canned deviation for one root field (`issueCreate`, `issues`, …).
#[derive(Debug, Clone)]
pub enum Fault {
    /// The request fails (transport or GraphQL error).
    Error(String),
    /// Linear answers `{ <root>: { success: false } }`.
    Reject,
    /// Linear answers this exact `data` (e.g. a malformed or partial response).
    Respond(Value),
}

#[derive(Debug, Clone)]
pub struct FakeIssue {
    pub uuid: String,
    pub team: String,
    pub number: u32,
    pub title: String,
    pub description: Option<String>,
    pub sort_order: f64,
    pub project: Option<String>,
    pub state: String,
    pub priority: u64,
    pub due: Option<String>,
    pub labels: Vec<String>,
    pub created_at: String,
    pub updated_at: String,
    pub canceled_at: Option<String>,
}

#[derive(Debug, Clone)]
pub struct FakeRelation {
    pub id: String,
    pub kind: String,
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone)]
pub struct FakeProject {
    pub id: String,
    pub slug: String,
    pub name: String,
    pub teams: Vec<String>,
    pub status_type: String,
    /// Short summary (Linear `description`).
    pub description: Option<String>,
}

#[derive(Debug, Clone)]
pub struct FakeInitiative {
    pub id: String,
    pub slug: String,
    pub name: String,
    pub description: Option<String>,
    pub content: Option<String>,
    pub status: String,
    pub projects: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct FakeState {
    pub id: String,
    pub name: String,
    pub kind: String,
}

#[derive(Debug, Clone)]
pub struct FakeTeam {
    pub id: String,
    pub key: String,
    pub name: String,
    pub states: Vec<FakeState>,
}

#[derive(Debug, Clone)]
pub struct FakeLabel {
    pub id: String,
    pub name: String,
    pub team: Option<String>,
}

#[derive(Debug, Default, Clone)]
pub struct State {
    pub teams: Vec<FakeTeam>,
    pub labels: Vec<FakeLabel>,
    pub projects: Vec<FakeProject>,
    pub initiatives: Vec<FakeInitiative>,
    pub issues: Vec<FakeIssue>,
    pub relations: Vec<FakeRelation>,
    pub history: Vec<(String, Value)>,
    pub attachments: Vec<(String, String, String)>,
    next_id: u64,
    clock: u64,
}

impl State {
    fn new_id(&mut self, prefix: &str) -> String {
        self.next_id += 1;
        if prefix == "uuid" {
            format!("00000000-0000-4000-8000-{:012}", 900_000 + self.next_id)
        } else {
            format!("{prefix}-{}", self.next_id)
        }
    }

    fn tick(&mut self) -> String {
        self.clock += 1;
        format!(
            "2026-11-28T10:{:02}:{:02}.000Z",
            (self.clock / 60) % 60,
            self.clock % 60
        )
    }

    pub fn issue(&self, key: &str) -> Option<&FakeIssue> {
        self.issues
            .iter()
            .find(|i| format!("{}-{}", i.team, i.number).eq_ignore_ascii_case(key))
    }

    fn issue_by_uuid(&self, uuid: &str) -> Option<&FakeIssue> {
        self.issues.iter().find(|i| i.uuid == uuid)
    }

    fn state_of(&self, team: &str, state_id: &str) -> Option<&FakeState> {
        self.teams
            .iter()
            .find(|t| t.key == team)
            .and_then(|t| t.states.iter().find(|s| s.id == state_id))
    }

    fn key_of(&self, uuid: &str) -> String {
        self.issue_by_uuid(uuid)
            .map(|i| format!("{}-{}", i.team, i.number))
            .unwrap_or_else(|| "?".into())
    }
}

/// Adverse behaviours, off by default.
#[derive(Debug, Default, Clone)]
pub struct Adverse {
    /// `issueCreate` ignores the requested `sortOrder` (new issue to the top).
    pub ignore_create_sort_order: bool,
    /// Every stored `sortOrder` from an `issueUpdate` is shifted by this.
    pub store_sort_order_offset: Option<f64>,
    /// Maximum page size for issue connections (forces pagination).
    pub page_size: Option<usize>,
    /// After this many successful mutations, every mutation fails.
    pub fail_mutations_after: Option<usize>,
    /// Maximum relations per page in `EPIC_RELATIONS_QUERY` (forces follow-up).
    pub relation_page_size: Option<usize>,
    /// `(root, n)`: the first n requests of that root succeed, the rest fail.
    pub fail_root_after: Option<(String, usize)>,
}

pub struct FakeLinear {
    pub state: RefCell<State>,
    pub adverse: RefCell<Adverse>,
    faults: RefCell<HashMap<String, Fault>>,
    calls: RefCell<Vec<(String, Value)>>,
    mutations_done: Cell<usize>,
}

const TEAM: &str = "XA";

fn standard_states(team: &str) -> Vec<FakeState> {
    [
        ("Backlog", "backlog"),
        ("Todo", "unstarted"),
        ("In Progress", "started"),
        ("Done", "completed"),
        ("Canceled", "canceled"),
        ("Duplicate", "duplicate"),
    ]
    .iter()
    .map(|(n, k)| FakeState {
        id: format!("state-{team}-{}", n.to_lowercase().replace(' ', "-")),
        name: (*n).into(),
        kind: (*k).into(),
    })
    .collect()
}

impl Default for FakeLinear {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeLinear {
    /// A workspace with one team `XA` and Linear's default workflow states.
    pub fn new() -> Self {
        let state = State {
            teams: vec![FakeTeam {
                id: "team-xa".into(),
                key: TEAM.into(),
                name: "Team A".into(),
                states: standard_states(TEAM),
            }],
            ..State::default()
        };
        Self::with_state(state)
    }

    /// Teams, states, projects and labels of the legacy `meta.json` fixture
    /// (for tests that rely on its label names).
    pub fn from_meta_fixture() -> Self {
        let path = crate::fixtures::fixtures_dir().join("meta.json");
        let meta: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let data = &meta["data"];
        let mut state = State::default();
        for t in data["teams"]["nodes"].as_array().unwrap() {
            let key = t["key"].as_str().unwrap().to_string();
            state.teams.push(FakeTeam {
                id: t["id"].as_str().unwrap().into(),
                key: key.clone(),
                name: t["name"].as_str().unwrap_or("").into(),
                states: t["states"]["nodes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|s| FakeState {
                        id: s["id"].as_str().unwrap().into(),
                        name: s["name"].as_str().unwrap().into(),
                        kind: s["type"].as_str().unwrap().into(),
                    })
                    .collect(),
            });
            for p in t["projects"]["nodes"].as_array().unwrap() {
                let id = p["id"].as_str().unwrap().to_string();
                if let Some(existing) = state.projects.iter_mut().find(|x| x.id == id) {
                    existing.teams.push(key.clone());
                } else {
                    state.projects.push(FakeProject {
                        slug: id.clone(),
                        id,
                        name: p["name"].as_str().unwrap().into(),
                        teams: vec![key.clone()],
                        status_type: "started".into(),
                        description: None,
                    });
                }
            }
        }
        for l in data["issueLabels"]["nodes"].as_array().unwrap() {
            state.labels.push(FakeLabel {
                id: l["id"].as_str().unwrap().into(),
                name: l["name"].as_str().unwrap().into(),
                team: l["team"]["key"].as_str().map(Into::into),
            });
        }
        Self::with_state(state)
    }

    pub fn with_state(state: State) -> Self {
        Self {
            state: RefCell::new(state),
            adverse: RefCell::new(Adverse::default()),
            faults: RefCell::new(HashMap::new()),
            calls: RefCell::new(Vec::new()),
            mutations_done: Cell::new(0),
        }
    }

    // --- configuration ----------------------------------------------------

    pub fn fault(&self, root: &str, fault: Fault) -> &Self {
        self.faults.borrow_mut().insert(root.to_string(), fault);
        self
    }

    pub fn adverse(&self, f: impl FnOnce(&mut Adverse)) -> &Self {
        f(&mut self.adverse.borrow_mut());
        self
    }

    /// Root fields of every request received, in order.
    pub fn calls(&self) -> Vec<String> {
        self.calls.borrow().iter().map(|(r, _)| r.clone()).collect()
    }

    pub fn calls_with_vars(&self) -> Vec<(String, Value)> {
        self.calls.borrow().clone()
    }

    pub fn mutation_count(&self) -> usize {
        self.calls().iter().filter(|r| is_mutation_root(r)).count()
    }

    // --- seeding ----------------------------------------------------------

    pub fn add_project(&self, name: &str) -> String {
        let mut s = self.state.borrow_mut();
        let id = s.new_id("uuid");
        let slug = format!("slug{:08}", s.next_id);
        s.projects.push(FakeProject {
            id: id.clone(),
            slug,
            name: name.into(),
            teams: vec![TEAM.into()],
            status_type: "started".into(),
            description: None,
        });
        id
    }

    /// An epic (initiative) backed by one new project. Returns (slug, project id).
    pub fn add_epic(&self, name: &str) -> (String, String) {
        let project = self.add_project(name);
        let mut s = self.state.borrow_mut();
        let id = s.new_id("uuid");
        let slug = format!("epic{:08}", s.next_id);
        s.initiatives.push(FakeInitiative {
            id,
            slug: slug.clone(),
            name: name.into(),
            description: None,
            content: Some("Line 1\nLine 2\nLine 3".into()),
            status: "Active".into(),
            projects: vec![project.clone()],
        });
        (slug, project)
    }

    /// Seeds an issue with an explicit `sortOrder`. Returns its key (`XA-n`).
    pub fn add_issue(&self, title: &str, project: Option<&str>, sort_order: f64) -> String {
        let mut s = self.state.borrow_mut();
        let number = s.issues.iter().filter(|i| i.team == TEAM).count() as u32 + 1;
        let uuid = s.new_id("uuid");
        let now = s.tick();
        s.issues.push(FakeIssue {
            uuid,
            team: TEAM.into(),
            number,
            title: title.into(),
            description: None,
            sort_order,
            project: project.map(Into::into),
            state: format!("state-{TEAM}-backlog"),
            priority: 0,
            due: None,
            labels: vec![],
            created_at: now.clone(),
            updated_at: now,
            canceled_at: None,
        });
        format!("{TEAM}-{number}")
    }

    /// Seeds a relation `from <kind> to` (Linear direction: `from` is `issueId`).
    pub fn add_relation(&self, from: &str, kind: &str, to: &str) {
        let mut s = self.state.borrow_mut();
        let f = s.issue(from).unwrap().uuid.clone();
        let t = s.issue(to).unwrap().uuid.clone();
        let id = s.new_id("rel");
        s.relations.push(FakeRelation {
            id,
            kind: kind.into(),
            from: f,
            to: t,
        });
    }

    pub fn uuid_of(&self, key: &str) -> String {
        self.state.borrow().issue(key).unwrap().uuid.clone()
    }

    pub fn sort_order_of(&self, key: &str) -> f64 {
        self.state.borrow().issue(key).unwrap().sort_order
    }

    /// Keys of a project's issues in Linear's manual order (ascending sortOrder).
    pub fn order_of(&self, project: &str) -> Vec<String> {
        let s = self.state.borrow();
        let mut v: Vec<&FakeIssue> = s
            .issues
            .iter()
            .filter(|i| i.project.as_deref() == Some(project))
            .collect();
        v.sort_by(|a, b| a.sort_order.total_cmp(&b.sort_order));
        v.iter()
            .map(|i| format!("{}-{}", i.team, i.number))
            .collect()
    }
}

/// Id of the fake `InitiativeToProject` link between an initiative and a project.
fn link_id(initiative: &str, project: &str) -> String {
    format!("itp:{initiative}|{project}")
}

fn is_mutation_root(root: &str) -> bool {
    [
        "issueCreate",
        "issueUpdate",
        "issueRelationCreate",
        "issueRelationDelete",
        "commentCreate",
        "commentDelete",
        "initiativeCreate",
        "initiativeDelete",
        "initiativeUpdate",
        "projectCreate",
        "projectDelete",
        "projectUpdate",
        "initiativeToProjectCreate",
        "initiativeToProjectDelete",
        "issueLabelCreate",
        "issueLabelDelete",
        "fileUpload",
        "attachmentCreate",
        "issueBatch",
    ]
    .contains(&root)
}

/// The root field a known lql query asks for.
fn root_of(query: &str) -> Option<&'static str> {
    let table: &[(&str, &'static str)] = &[
        (q::META_QUERY, "meta"),
        (q::ISSUES_QUERY, "issues"),
        (q::PROJECT_ISSUE_COUNTS_QUERY, "issues"),
        (q::CREATE_MUTATION, "issueCreate"),
        (q::UPDATE_MUTATION, "issueUpdate"),
        (q::ISSUE_BY_IDENTIFIER, "issueByIdentifier"),
        (q::SEARCH_QUERY, "searchIssues"),
        (q::COMMENT_MUTATION, "commentCreate"),
        (q::COMMENT_DELETE_MUTATION, "commentDelete"),
        (q::RELATION_MUTATION, "issueRelationCreate"),
        (q::ISSUE_RELATIONS_QUERY, "issueRelations"),
        (q::RELATION_DELETE_MUTATION, "issueRelationDelete"),
        (q::INITIATIVES_QUERY, "initiatives"),
        (q::INITIATIVE_BY_REF_QUERY, "initiativeByRef"),
        (q::INITIATIVE_CREATE_MUTATION, "initiativeCreate"),
        (q::INITIATIVE_DELETE_MUTATION, "initiativeDelete"),
        (q::PROJECT_DELETE_MUTATION, "projectDelete"),
        (q::PROJECT_CREATE_MUTATION, "projectCreate"),
        (
            q::INITIATIVE_TO_PROJECT_CREATE_MUTATION,
            "initiativeToProjectCreate",
        ),
        (
            q::INITIATIVE_TO_PROJECT_DELETE_MUTATION,
            "initiativeToProjectDelete",
        ),
        (q::PROJECT_LINKS_QUERY, "projectLinks"),
        (q::LABEL_CREATE_MUTATION, "issueLabelCreate"),
        (q::LABEL_DELETE_MUTATION, "issueLabelDelete"),
        (q::VIEWER_QUERY, "viewer"),
        (q::INITIATIVE_UPDATE_MUTATION, "initiativeUpdate"),
        (q::PROJECT_UPDATE_MUTATION, "projectUpdate"),
        (q::PROJECT_BY_REF_QUERY, "projectByRef"),
        (q::PROJECT_ORDER_QUERY, "projectOrder"),
        (q::EPIC_RELATIONS_QUERY, "projectRelations"),
        (q::PROJECT_STATUSES_QUERY, "projectStatuses"),
        (q::ISSUE_HISTORY_QUERY, "issueHistory"),
        (q::FILE_UPLOAD_MUTATION, "fileUpload"),
        (q::ATTACHMENT_CREATE_MUTATION, "attachmentCreate"),
    ];
    table
        .iter()
        .find(|(text, _)| *text == query)
        .map(|(_, r)| *r)
}

/// Observed rule (raw_cases 22..25): an `issues` connection under `projects`
/// is rejected as too complex.
pub fn too_complex(query: &str) -> bool {
    let Some(p) = query.find("projects") else {
        return false;
    };
    query[p..].contains("issues")
}

impl GraphQLClient for FakeLinear {
    fn query(&self, query: &str, variables: Value) -> Result<Value, String> {
        if too_complex(query) {
            self.calls
                .borrow_mut()
                .push(("tooComplex".into(), variables));
            return Err("Linear API error: Query too complex".into());
        }
        let root = root_of(query)
            .map(str::to_string)
            .unwrap_or_else(|| panic!("FakeLinear does not model this query:\n{query}"));
        self.calls
            .borrow_mut()
            .push((root.clone(), variables.clone()));

        if let Some((r, n)) = self.adverse.borrow().fail_root_after.clone()
            && r == root
            && self.calls().iter().filter(|c| **c == root).count() > n
        {
            return Err("Linear API error: simulated failure after earlier success".into());
        }
        if let Some(fault) = self.faults.borrow().get(&root).cloned() {
            return match fault {
                Fault::Error(e) => Err(e),
                Fault::Reject => Ok(json!({ root.clone(): { "success": false } })),
                Fault::Respond(v) => Ok(v),
            };
        }
        if is_mutation_root(&root) {
            if let Some(limit) = self.adverse.borrow().fail_mutations_after
                && self.mutations_done.get() >= limit
            {
                return Err("Linear API error: simulated failure mid-batch".into());
            }
            self.mutations_done.set(self.mutations_done.get() + 1);
        }
        let data = self.handle(&root, &variables)?;
        Ok(prune_to_selection(data, &selection_tree(query)))
    }
}

/// The selection set of a GraphQL document as a tree: field name → its own
/// selection (aliases resolved to the field, arguments and literals skipped).
#[derive(Debug, Default, Clone)]
pub struct Selection(std::collections::HashMap<String, Selection>);

pub fn selection_tree(query: &str) -> Selection {
    // Tokens: names and the punctuation that shapes the tree.
    let cs: Vec<char> = query.chars().collect();
    let mut toks: Vec<String> = Vec::new();
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        if c == '"' {
            i += 1;
            while i < cs.len() && cs[i] != '"' {
                if cs[i] == '\\' {
                    i += 1;
                }
                i += 1;
            }
            i += 1;
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let st = i;
            while i < cs.len() && (cs[i].is_ascii_alphanumeric() || cs[i] == '_') {
                i += 1;
            }
            toks.push(cs[st..i].iter().collect());
            continue;
        }
        if "{}():".contains(c) {
            toks.push(c.to_string());
        }
        i += 1;
    }
    // Skip everything up to the first '{' (operation name, variables).
    let start = toks
        .iter()
        .position(|t| t == "{")
        .map_or(toks.len(), |p| p + 1);
    let mut pos = start;
    parse_selection(&toks, &mut pos)
}

fn parse_selection(toks: &[String], pos: &mut usize) -> Selection {
    let mut sel = Selection::default();
    let mut last: Option<String> = None;
    while *pos < toks.len() {
        let t = toks[*pos].clone();
        *pos += 1;
        match t.as_str() {
            "}" => break,
            "{" => {
                let child = parse_selection(toks, pos);
                if let Some(name) = &last {
                    let entry = sel.0.entry(name.clone()).or_default();
                    entry.0.extend(child.0);
                }
            }
            "(" => {
                let mut depth = 1;
                while *pos < toks.len() && depth > 0 {
                    match toks[*pos].as_str() {
                        "(" => depth += 1,
                        ")" => depth -= 1,
                        _ => {}
                    }
                    *pos += 1;
                }
            }
            ":" | ")" => {}
            name => {
                // `alias: field` → the field name is the next token.
                if toks.get(*pos).map(String::as_str) == Some(":") {
                    *pos += 1;
                    continue;
                }
                sel.0.entry(name.to_string()).or_default();
                last = Some(name.to_string());
            }
        }
    }
    sel
}

/// Like Linear, return exactly the selected fields, path by path: a field
/// lql did not ask for (e.g. `project.id` when only `project { name }` was
/// selected) is absent from the response.
fn prune_to_selection(v: Value, sel: &Selection) -> Value {
    match v {
        Value::Object(map) => Value::Object(
            map.into_iter()
                .filter_map(|(k, v)| sel.0.get(&k).map(|child| (k, prune_child(v, child))))
                .collect(),
        ),
        Value::Array(items) => Value::Array(
            items
                .into_iter()
                .map(|i| prune_to_selection(i, sel))
                .collect(),
        ),
        other => other,
    }
}

fn prune_child(v: Value, sel: &Selection) -> Value {
    if sel.0.is_empty() {
        // A leaf selection: scalars pass; objects would be a GraphQL error.
        v
    } else {
        prune_to_selection(v, sel)
    }
}

// ---------------------------------------------------------------------------
// Response shaping
// ---------------------------------------------------------------------------

impl FakeLinear {
    fn issue_node(&self, s: &State, i: &FakeIssue) -> Value {
        let st = s.state_of(&i.team, &i.state);
        let project = i
            .project
            .as_ref()
            .and_then(|p| s.projects.iter().find(|x| &x.id == p))
            .map(|p| json!({"id": p.id, "name": p.name}))
            .unwrap_or(Value::Null);
        let labels: Vec<Value> = i
            .labels
            .iter()
            .filter_map(|l| s.labels.iter().find(|x| &x.id == l))
            .map(|l| json!({"id": l.id, "name": l.name}))
            .collect();
        let rel = |dir_out: bool| -> Value {
            let nodes: Vec<Value> = s
                .relations
                .iter()
                .filter(|r| {
                    if dir_out {
                        r.from == i.uuid
                    } else {
                        r.to == i.uuid
                    }
                })
                .map(|r| {
                    if dir_out {
                        json!({"id": r.id, "type": r.kind,
                               "relatedIssue": {"identifier": s.key_of(&r.to), "title": ""}})
                    } else {
                        json!({"id": r.id, "type": r.kind,
                               "issue": {"identifier": s.key_of(&r.from)}})
                    }
                })
                .collect();
            json!({"pageInfo": {"hasNextPage": false}, "nodes": nodes})
        };
        json!({
            "id": i.uuid,
            "identifier": format!("{}-{}", i.team, i.number),
            "title": i.title,
            "description": i.description,
            "priority": i.priority,
            "sortOrder": i.sort_order,
            "state": st.map(|s| json!({"id": s.id, "name": s.name, "type": s.kind})),
            "labels": {"nodes": labels},
            "project": project,
            "team": {"key": i.team},
            "createdAt": i.created_at,
            "updatedAt": i.updated_at,
            "startedAt": null,
            "completedAt": null,
            "canceledAt": i.canceled_at,
            "dueDate": i.due,
            "url": format!("https://linear.example/issue/{}-{}", i.team, i.number),
            "relations": rel(true),
            "inverseRelations": rel(false),
            "comments": {"nodes": []},
        })
    }

    fn matches(&self, s: &State, i: &FakeIssue, filter: &Value) -> bool {
        let Some(obj) = filter.as_object() else {
            return true;
        };
        for (k, cond) in obj {
            let ok = match k.as_str() {
                "team" => cond["key"]["eq"]
                    .as_str()
                    .is_none_or(|t| t.eq_ignore_ascii_case(&i.team)),
                "number" => cond["eq"].as_u64().is_none_or(|n| n == u64::from(i.number)),
                "id" => cond["in"]
                    .as_array()
                    .is_none_or(|ids| ids.iter().any(|x| x.as_str() == Some(&i.uuid))),
                "project" => {
                    let pid = i.project.as_deref();
                    if let Some(eq) = cond["id"]["eq"].as_str() {
                        pid == Some(eq)
                    } else if let Some(ids) = cond["id"]["in"].as_array() {
                        ids.iter().any(|x| x.as_str() == pid)
                    } else {
                        true
                    }
                }
                "state" => {
                    let kind = s.state_of(&i.team, &i.state).map(|x| x.kind.clone());
                    if let Some(kinds) = cond["type"]["in"].as_array() {
                        kinds.iter().any(|x| x.as_str() == kind.as_deref())
                    } else if let Some(ors) = cond["type"]["or"].as_array() {
                        ors.iter().any(|o| o["eq"].as_str() == kind.as_deref())
                    } else {
                        true
                    }
                }
                "canceledAt" => {
                    let at = i.canceled_at.as_deref();
                    match (at, cond["gte"].as_str()) {
                        (Some(a), Some(g)) => a >= g,
                        (None, Some(_)) => false,
                        _ => true,
                    }
                }
                "priority" => cond["eq"].as_u64().is_none_or(|p| p == i.priority),
                _ => true,
            };
            if !ok {
                return false;
            }
        }
        true
    }

    fn page(&self, items: Vec<Value>, vars: &Value) -> Value {
        let first = vars["first"].as_u64().unwrap_or(50) as usize;
        let cap = self.adverse.borrow().page_size.unwrap_or(usize::MAX);
        let size = first.min(cap);
        let start: usize = vars["after"]
            .as_str()
            .and_then(|c| c.parse().ok())
            .unwrap_or(0);
        let end = (start + size).min(items.len());
        let has_next = end < items.len();
        json!({
            "nodes": items[start.min(items.len())..end].to_vec(),
            "pageInfo": {"hasNextPage": has_next, "endCursor": if has_next { Value::from(end.to_string()) } else { Value::Null }},
        })
    }

    fn handle(&self, root: &str, vars: &Value) -> Result<Value, String> {
        match root {
            "meta" => Ok(self.meta()),
            "issues" | "projectOrder" | "projectRelations" => {
                let s = self.state.borrow();
                let filter = match vars["projectId"].as_str() {
                    Some(p) => json!({"project": {"id": {"eq": p}}}),
                    None => vars["filter"].clone(),
                };
                let mut found: Vec<&FakeIssue> = s
                    .issues
                    .iter()
                    .filter(|i| self.matches(&s, i, &filter))
                    .collect();
                if vars["orderBy"].as_str() == Some("createdAt") {
                    found.sort_by(|a, b| b.created_at.cmp(&a.created_at));
                } else {
                    found.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
                }
                let cap = self.adverse.borrow().relation_page_size;
                let nodes = found
                    .iter()
                    .map(|i| {
                        let mut n = self.issue_node(&s, i);
                        if root == "projectRelations"
                            && let Some(cap) = cap
                        {
                            for f in ["relations", "inverseRelations"] {
                                let all = n[f]["nodes"].as_array().cloned().unwrap_or_default();
                                if all.len() > cap {
                                    n[f]["nodes"] = Value::Array(all[..cap].to_vec());
                                    n[f]["pageInfo"]["hasNextPage"] = json!(true);
                                }
                            }
                        }
                        n
                    })
                    .collect();
                Ok(json!({ "issues": self.page(nodes, vars) }))
            }
            "issueByIdentifier" | "issueRelations" => {
                let s = self.state.borrow();
                let found: Vec<Value> = s
                    .issues
                    .iter()
                    .filter(|i| self.matches(&s, i, &vars["filter"]))
                    .take(1)
                    .map(|i| self.issue_node(&s, i))
                    .collect();
                Ok(json!({ "issues": { "nodes": found } }))
            }
            "searchIssues" => {
                let s = self.state.borrow();
                let term = vars["term"].as_str().unwrap_or("").to_lowercase();
                let found: Vec<Value> = s
                    .issues
                    .iter()
                    .filter(|i| i.title.to_lowercase().contains(&term))
                    .filter(|i| self.matches(&s, i, &vars["filter"]))
                    .map(|i| self.issue_node(&s, i))
                    .collect();
                Ok(json!({ "searchIssues": { "nodes": found } }))
            }
            "issueCreate" => self.issue_create(&vars["input"]),
            "issueUpdate" => self.issue_update(vars["id"].as_str().unwrap_or(""), &vars["input"]),
            "issueRelationCreate" => {
                let mut s = self.state.borrow_mut();
                let input = &vars["input"];
                let id = s.new_id("rel");
                s.relations.push(FakeRelation {
                    id,
                    kind: input["type"].as_str().unwrap_or("").into(),
                    from: input["issueId"].as_str().unwrap_or("").into(),
                    to: input["relatedIssueId"].as_str().unwrap_or("").into(),
                });
                Ok(json!({"issueRelationCreate": {"success": true}}))
            }
            "issueRelationDelete" => {
                let mut s = self.state.borrow_mut();
                let id = vars["id"].as_str().unwrap_or("");
                s.relations.retain(|r| r.id != id);
                Ok(json!({"issueRelationDelete": {"success": true}}))
            }
            "commentCreate" => {
                Ok(json!({"commentCreate": {"success": true, "comment": {"id": "comment-1"}}}))
            }
            "commentDelete" => Ok(json!({"commentDelete": {"success": true}})),
            "initiativeByRef" | "initiatives" => Ok(self.initiatives(vars)),
            "initiativeCreate" => {
                let mut s = self.state.borrow_mut();
                let id = s.new_id("uuid");
                let slug = format!("epic{:08}", s.next_id);
                let input = &vars["input"];
                let ini = FakeInitiative {
                    id: id.clone(),
                    slug: slug.clone(),
                    name: input["name"].as_str().unwrap_or("").into(),
                    description: input["description"].as_str().map(Into::into),
                    content: input["content"].as_str().map(Into::into),
                    status: "Planned".into(),
                    projects: vec![],
                };
                s.initiatives.push(ini);
                Ok(json!({"initiativeCreate": {"success": true, "initiative": {
                    "id": id, "slugId": slug, "name": input["name"], "status": "Planned",
                    "url": format!("https://linear.example/initiative/{slug}")}}}))
            }
            "initiativeDelete" => {
                let id = vars["id"].as_str().unwrap_or("").to_string();
                self.state.borrow_mut().initiatives.retain(|i| i.id != id);
                Ok(json!({"initiativeDelete": {"success": true}}))
            }
            "projectCreate" => {
                let input = &vars["input"];
                let mut s = self.state.borrow_mut();
                let id = s.new_id("uuid");
                let slug = format!("slug{:08}", s.next_id);
                s.projects.push(FakeProject {
                    id: id.clone(),
                    slug: slug.clone(),
                    name: input["name"].as_str().unwrap_or("").into(),
                    teams: vec![TEAM.into()],
                    status_type: "planned".into(),
                    description: input["description"].as_str().map(Into::into),
                });
                Ok(json!({"projectCreate": {"success": true, "project": {
                    "id": id, "name": input["name"], "slugId": slug,
                    "url": format!("https://linear.example/project/{slug}"),
                    "teams": {"nodes": [{"key": TEAM}]}}}}))
            }
            "projectDelete" => {
                let id = vars["id"].as_str().unwrap_or("").to_string();
                self.state.borrow_mut().projects.retain(|p| p.id != id);
                Ok(json!({"projectDelete": {"success": true}}))
            }
            "initiativeToProjectCreate" => {
                let input = &vars["input"];
                let mut s = self.state.borrow_mut();
                let ini = input["initiativeId"].as_str().unwrap_or("").to_string();
                let pid = input["projectId"].as_str().unwrap_or("").to_string();
                let Some(i) = s.initiatives.iter_mut().find(|i| i.id == ini) else {
                    return Err("Linear API error: Entity not found".into());
                };
                if !i.projects.contains(&pid) {
                    i.projects.push(pid.clone());
                }
                Ok(
                    json!({"initiativeToProjectCreate": {"success": true, "initiativeToProject": {"id": link_id(&ini, &pid)}}}),
                )
            }
            "initiativeToProjectDelete" => {
                let id = vars["id"].as_str().unwrap_or("");
                let (ini, pid) = id
                    .strip_prefix("itp:")
                    .and_then(|r| r.split_once('|'))
                    .ok_or("Linear API error: Entity not found")?;
                let mut s = self.state.borrow_mut();
                let i = s
                    .initiatives
                    .iter_mut()
                    .find(|i| i.id == ini && i.projects.iter().any(|p| p == pid))
                    .ok_or("Linear API error: Entity not found")?;
                i.projects.retain(|p| p != pid);
                Ok(json!({"initiativeToProjectDelete": {"success": true}}))
            }
            "projectLinks" => {
                let s = self.state.borrow();
                let ors = vars["filter"]["or"].as_array().cloned().unwrap_or_default();
                let hit = |p: &FakeProject| {
                    ors.iter().any(|o| {
                        o["slugId"]["eq"].as_str() == Some(p.slug.as_str())
                            || o["id"]["eq"].as_str() == Some(p.id.as_str())
                            || o["name"]["eqIgnoreCase"]
                                .as_str()
                                .is_some_and(|n| n.to_lowercase() == p.name.to_lowercase())
                    })
                };
                let nodes: Vec<Value> = s
                    .projects
                    .iter()
                    .filter(|p| hit(p))
                    .take(10)
                    .map(|p| {
                        let links: Vec<Value> = s
                            .initiatives
                            .iter()
                            .filter(|i| i.projects.contains(&p.id))
                            .map(|i| {
                                json!({"id": link_id(&i.id, &p.id),
                                "initiative": {"id": i.id, "slugId": i.slug, "name": i.name}})
                            })
                            .collect();
                        json!({"id": p.id, "slugId": p.slug, "name": p.name,
                               "description": p.description,
                               "url": format!("https://linear.example/project/{}", p.slug),
                               "initiativeToProjects": {"nodes": links}})
                    })
                    .collect();
                Ok(json!({"projects": {"nodes": nodes}}))
            }
            "initiativeUpdate" => {
                let id = vars["id"].as_str().unwrap_or("").to_string();
                let input = &vars["input"];
                let mut s = self.state.borrow_mut();
                let Some(ini) = s.initiatives.iter_mut().find(|i| i.id == id) else {
                    return Err("Linear API error: Entity not found".into());
                };
                if let Some(st) = input["status"].as_str() {
                    ini.status = st.into();
                }
                if let Some(n) = input["name"].as_str() {
                    ini.name = n.into();
                }
                if let Some(c) = input["content"].as_str() {
                    ini.content = Some(c.into());
                }
                if let Some(d) = input["description"].as_str() {
                    ini.description = Some(d.into());
                }
                let ini = ini.clone();
                Ok(json!({"initiativeUpdate": {"success": true, "initiative": {
                    "id": ini.id, "slugId": ini.slug, "name": ini.name, "status": ini.status,
                    "description": ini.description, "content": ini.content,
                    "url": format!("https://linear.example/initiative/{}", ini.slug)}}}))
            }
            "projectUpdate" => {
                let id = vars["id"].as_str().unwrap_or("").to_string();
                let input = &vars["input"];
                let mut s = self.state.borrow_mut();
                let Some(p) = s.projects.iter_mut().find(|p| p.id == id) else {
                    return Err("Linear API error: Entity not found".into());
                };
                if let Some(n) = input["name"].as_str() {
                    p.name = n.into();
                }
                if let Some(d) = input["description"].as_str() {
                    p.description = Some(d.into());
                }
                if let Some(st) = input["statusId"].as_str() {
                    // Fake status ids are "project-status-<type>".
                    p.status_type = st.trim_start_matches("project-status-").into();
                }
                let p = p.clone();
                Ok(json!({"projectUpdate": {"success": true, "project": {
                    "id": p.id, "slugId": p.slug, "name": p.name, "status": {"type": p.status_type},
                    "url": format!("https://linear.example/project/{}", p.slug),
                    "teams": {"nodes": p.teams.iter().map(|t| json!({"key": t})).collect::<Vec<_>>()}}}}))
            }
            "issueLabelCreate" => {
                let input = &vars["input"];
                let mut s = self.state.borrow_mut();
                let id = s.new_id("label");
                let name = input["name"].as_str().unwrap_or("").to_string();
                s.labels.push(FakeLabel {
                    id: id.clone(),
                    name: name.clone(),
                    team: None,
                });
                Ok(
                    json!({"issueLabelCreate": {"success": true, "issueLabel": {"id": id, "name": name, "color": input["color"]}}}),
                )
            }
            "issueLabelDelete" => {
                let id = vars["id"].as_str().unwrap_or("").to_string();
                self.state.borrow_mut().labels.retain(|l| l.id != id);
                Ok(json!({"issueLabelDelete": {"success": true}}))
            }
            "viewer" => Ok(
                json!({"viewer": {"id": "user-1", "name": "Name 1", "email": "user-1@example.com"}}),
            ),
            "projectStatuses" => {
                let nodes: Vec<Value> = [
                    "backlog",
                    "planned",
                    "started",
                    "paused",
                    "completed",
                    "canceled",
                ]
                .iter()
                .map(|t| json!({"id": format!("project-status-{t}"), "name": t, "type": t}))
                .collect();
                Ok(json!({"projectStatuses": {"nodes": nodes}}))
            }
            "issueHistory" => {
                let s = self.state.borrow();
                let found: Vec<Value> = s
                    .issues
                    .iter()
                    .filter(|i| self.matches(&s, i, &vars["filter"]))
                    .take(1)
                    .map(|i| {
                        let key = format!("{}-{}", i.team, i.number);
                        let mut nodes: Vec<Value> = s
                            .history
                            .iter()
                            .filter(|(k, _)| k == &key)
                            .map(|(_, h)| h.clone())
                            .collect();
                        // Linear lists the most recent first.
                        nodes.reverse();
                        let st = s.state_of(&i.team, &i.state).map(|x| x.name.clone());
                        let more = nodes.len() > 100;
                        nodes.truncate(100);
                        json!({"identifier": key, "state": {"name": st},
                               "history": {"pageInfo": {"hasNextPage": more}, "nodes": nodes}})
                    })
                    .collect();
                Ok(json!({"issues": {"nodes": found}}))
            }
            "fileUpload" => Ok(json!({"fileUpload": {"success": true, "uploadFile": {
                "uploadUrl": "https://upload.linear.example/put/1",
                "assetUrl": format!("https://linear.example/asset/{}", vars["filename"].as_str().unwrap_or("f")),
                "headers": [{"key": "x-test", "value": "1"}]}}})),
            "attachmentCreate" => {
                let input = &vars["input"];
                let mut s = self.state.borrow_mut();
                let id = s.new_id("attachment");
                s.attachments.push((
                    input["issueId"].as_str().unwrap_or("").into(),
                    input["title"].as_str().unwrap_or("").into(),
                    input["url"].as_str().unwrap_or("").into(),
                ));
                Ok(
                    json!({"attachmentCreate": {"success": true, "attachment": {"id": id, "title": input["title"], "url": input["url"]}}}),
                )
            }
            other => panic!("FakeLinear has no handler for root {other}"),
        }
    }

    fn meta(&self) -> Value {
        let s = self.state.borrow();
        let teams: Vec<Value> = s
            .teams
            .iter()
            .map(|t| {
                json!({
                    "id": t.id, "key": t.key, "name": t.name,
                    "states": {"nodes": t.states.iter().map(|st| json!({"id": st.id, "name": st.name, "type": st.kind})).collect::<Vec<_>>()},
                    "projects": {"nodes": s.projects.iter().filter(|p| p.teams.contains(&t.key)).map(|p| json!({"id": p.id, "name": p.name})).collect::<Vec<_>>()},
                })
            })
            .collect();
        let labels: Vec<Value> = s
            .labels
            .iter()
            .map(|l| json!({"id": l.id, "name": l.name, "team": l.team.as_ref().map(|k| json!({"key": k}))}))
            .collect();
        json!({"teams": {"nodes": teams}, "issueLabels": {"nodes": labels}})
    }

    fn initiatives(&self, vars: &Value) -> Value {
        let s = self.state.borrow();
        let f = &vars["filter"];
        let wanted_slug = f["slugId"]["eq"].as_str().or_else(|| {
            f["or"]
                .as_array()
                .and_then(|ors| ors.iter().find_map(|o| o["slugId"]["eq"].as_str()))
        });
        let wanted_id = f["id"]["eq"].as_str().or_else(|| {
            f["or"]
                .as_array()
                .and_then(|ors| ors.iter().find_map(|o| o["id"]["eq"].as_str()))
        });
        // Linear's `eqIgnoreCase`: equality after Unicode lowercasing (so
        // "ÚNICA" matches "única"; accents are not folded away).
        let wanted_name = f["name"]["eqIgnoreCase"].as_str().or_else(|| {
            f["or"]
                .as_array()
                .and_then(|ors| ors.iter().find_map(|o| o["name"]["eqIgnoreCase"].as_str()))
        });
        let wanted_name = wanted_name.map(str::to_lowercase);
        let nodes: Vec<Value> = s
            .initiatives
            .iter()
            .filter(|i| {
                (wanted_slug.is_none() && wanted_id.is_none() && wanted_name.is_none())
                    || wanted_slug == Some(i.slug.as_str())
                    || wanted_id == Some(i.id.as_str())
                    || wanted_name.as_deref() == Some(i.name.to_lowercase().as_str())
            })
            .map(|i| {
                let projects: Vec<Value> = i
                    .projects
                    .iter()
                    .filter_map(|pid| s.projects.iter().find(|p| &p.id == pid))
                    .map(|p| json!({"id": p.id, "name": p.name, "slugId": p.slug,
                                    "description": p.description,
                                    "url": format!("https://linear.example/project/{}", p.slug),
                                    "status": {"type": p.status_type},
                                    "teams": {"nodes": p.teams.iter().map(|t| json!({"key": t})).collect::<Vec<_>>()}}))
                    .collect();
                json!({"id": i.id, "slugId": i.slug, "name": i.name, "description": i.description,
                       "content": i.content, "status": i.status, "targetDate": null,
                       "createdAt": "2026-11-25T12:00:00.000Z",
                       "url": format!("https://linear.example/initiative/{}", i.slug),
                       "projects": {"nodes": projects}})
            })
            .collect();
        json!({"initiatives": {"nodes": nodes}})
    }

    fn issue_create(&self, input: &Value) -> Result<Value, String> {
        let adverse = self.adverse.borrow().clone();
        let mut s = self.state.borrow_mut();
        let team = s
            .teams
            .iter()
            .find(|t| Some(t.id.as_str()) == input["teamId"].as_str())
            .map(|t| t.key.clone())
            .unwrap_or_else(|| TEAM.into());
        let min = s
            .issues
            .iter()
            .filter(|i| i.team == team)
            .map(|i| i.sort_order)
            .fold(f64::INFINITY, f64::min);
        let top = if min.is_finite() {
            min - 1000.0
        } else {
            -1000.0
        };
        let preserve = input["preserveSortOrderOnCreate"].as_bool() == Some(true);
        let sort_order = match input["sortOrder"].as_f64() {
            Some(so) if preserve && !adverse.ignore_create_sort_order => so,
            _ => top,
        };
        let number = s.issues.iter().filter(|i| i.team == team).count() as u32 + 1;
        let uuid = s.new_id("uuid");
        let now = s.tick();
        let state = input["stateId"]
            .as_str()
            .map(Into::into)
            .unwrap_or_else(|| format!("state-{team}-backlog"));
        let issue = FakeIssue {
            uuid,
            team,
            number,
            title: input["title"].as_str().unwrap_or("").into(),
            description: input["description"].as_str().map(Into::into),
            sort_order,
            project: input["projectId"].as_str().map(Into::into),
            state,
            priority: input["priority"].as_u64().unwrap_or(0),
            due: input["dueDate"].as_str().map(Into::into),
            labels: input["labelIds"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(Into::into))
                        .collect()
                })
                .unwrap_or_default(),
            created_at: now.clone(),
            updated_at: now,
            canceled_at: None,
        };
        s.issues.push(issue.clone());
        let node = self.issue_node(&s, &issue);
        Ok(json!({"issueCreate": {"success": true, "issue": node}}))
    }

    fn issue_update(&self, id: &str, input: &Value) -> Result<Value, String> {
        let adverse = self.adverse.borrow().clone();
        let mut s = self.state.borrow_mut();
        let now = s.tick();
        let idx = s
            .issues
            .iter()
            .position(|i| i.uuid == id || format!("{}-{}", i.team, i.number) == id)
            .ok_or("Linear API error: Entity not found")?;
        let before = s.issues[idx].clone();
        if input["stateId"].is_string() {
            let st = input["stateId"].as_str().unwrap().to_string();
            let team = s.issues[idx].team.clone();
            let kind = s
                .state_of(&team, &st)
                .map(|x| (x.name.clone(), x.kind.clone()));
            if let Some((_, k)) = &kind
                && k == "duplicate"
            {
                let uuid = s.issues[idx].uuid.clone();
                if !s
                    .relations
                    .iter()
                    .any(|r| r.kind == "duplicate" && r.from == uuid)
                {
                    return Err("Linear API error: missing duplicate relation".into());
                }
            }
            if kind
                .as_ref()
                .is_some_and(|(_, k)| k == "canceled" || k == "duplicate")
            {
                s.issues[idx].canceled_at = Some(now.clone());
            }
            s.issues[idx].state = st;
        }
        let issue = &mut s.issues[idx];
        if let Some(t) = input["title"].as_str() {
            issue.title = t.into();
        }
        if let Some(d) = input["description"].as_str() {
            issue.description = Some(d.into());
        }
        if let Some(p) = input["priority"].as_u64() {
            issue.priority = p;
        }
        if let Some(p) = input["projectId"].as_str() {
            // Observed: the previous sortOrder is kept.
            issue.project = Some(p.into());
        }
        if input.get("dueDate").is_some() {
            issue.due = input["dueDate"].as_str().map(Into::into);
        }
        if let Some(so) = input["sortOrder"].as_f64() {
            issue.sort_order = so + adverse.store_sort_order_offset.unwrap_or(0.0);
        }
        if let Some(ls) = input["labelIds"].as_array() {
            issue.labels = ls
                .iter()
                .filter_map(|x| x.as_str().map(Into::into))
                .collect();
        }
        if let Some(t) = input["teamId"].as_str()
            && let Some(team) = s.teams.iter().find(|x| x.id == t).map(|x| x.key.clone())
        {
            s.issues[idx].team = team;
        }
        s.issues[idx].updated_at = now.clone();
        let key = format!("{}-{}", s.issues[idx].team, s.issues[idx].number);
        let after = s.issues[idx].clone();
        let name_of_state =
            |st: &State, i: &FakeIssue| st.state_of(&i.team, &i.state).map(|x| x.name.clone());
        let name_of_project = |st: &State, p: &Option<String>| {
            p.as_ref()
                .and_then(|id| st.projects.iter().find(|x| &x.id == id))
                .map(|x| x.name.clone())
        };
        let entry = json!({
            "createdAt": now,
            "actor": {"name": "Name 1"},
            "fromState": if before.state != after.state { json!({"name": name_of_state(&s, &before)}) } else { Value::Null },
            "toState": if before.state != after.state { json!({"name": name_of_state(&s, &after)}) } else { Value::Null },
            "fromProject": if before.project != after.project { json!({"name": name_of_project(&s, &before.project)}) } else { Value::Null },
            "toProject": if before.project != after.project { json!({"name": name_of_project(&s, &after.project)}) } else { Value::Null },
            "fromTitle": if before.title != after.title { json!(before.title) } else { Value::Null },
            "toTitle": if before.title != after.title { json!(after.title) } else { Value::Null },
            "fromDueDate": if before.due != after.due { json!(before.due) } else { Value::Null },
            "toDueDate": if before.due != after.due { json!(after.due) } else { Value::Null },
        });
        s.history.push((key, entry));
        let issue = s.issues[idx].clone();
        let node = self.issue_node(&s, &issue);
        Ok(json!({"issueUpdate": {"success": true, "issue": node}}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::{Anonymized, Fixture};
    use proptest::prelude::*;

    #[test]
    fn test_fake_new_issue_goes_to_top_like_linear() {
        // Source: the creations of 27-nov in the fixture, each ~1000 below the
        // previous team minimum.
        let f = Fixture::<Anonymized>::load("epic_order_28nov.json");
        let nodes = f.json()["response"]["issues"]["nodes"]
            .as_array()
            .unwrap()
            .clone();
        let fake = FakeLinear::new();
        let p = fake.add_project("Project A");
        for n in &nodes {
            fake.add_issue("Issue", Some(&p), n["sortOrder"].as_f64().unwrap());
        }
        let min = nodes
            .iter()
            .map(|n| n["sortOrder"].as_f64().unwrap())
            .fold(f64::INFINITY, f64::min);
        let data = fake
            .query(
                q::CREATE_MUTATION,
                json!({"input": {"title": "new", "teamId": "team-xa", "projectId": p}}),
            )
            .unwrap();
        let so = data["issueCreate"]["issue"]["sortOrder"].as_f64().unwrap();
        assert!(so < min, "new issue must go above everything");
        assert!((min - so - 1000.0).abs() < 1.0);
        // Gaps observed in the fixture between consecutive creations are ~1000.
        let mut created: Vec<f64> = nodes[..8]
            .iter()
            .map(|n| n["sortOrder"].as_f64().unwrap())
            .collect();
        created.sort_by(f64::total_cmp);
        for w in created.windows(2) {
            assert!((900.0..1100.0).contains(&(w[1] - w[0])), "{w:?}");
        }
    }

    #[test]
    fn test_fake_rejects_nested_project_issue_query() {
        let f = Fixture::<Anonymized>::load("raw_cases/23-epic-order.json");
        let failing = f.json()["queries"][0].as_str().unwrap().to_string();
        assert_eq!(f.json()["error"], "Query too complex");
        let fake = FakeLinear::new();
        let err = fake.query(&failing, json!({})).unwrap_err();
        assert!(err.contains("Query too complex"));
    }

    #[test]
    fn test_fake_update_project_keeps_sort_order() {
        let fake = FakeLinear::new();
        let p = fake.add_project("P");
        let k = fake.add_issue("old", None, -75503.0);
        let uuid = fake.uuid_of(&k);
        fake.query(
            q::UPDATE_MUTATION,
            json!({"id": uuid, "input": {"projectId": p}}),
        )
        .unwrap();
        assert_eq!(fake.sort_order_of(&k), -75503.0);
    }

    #[test]
    fn test_fake_prunes_by_path_like_linear() {
        // Review finding: `project { name }` must not return `project.id`
        // just because `id` is selected elsewhere in the query.
        let q = "query Q($filter: IssueFilter) { issues(filter: $filter, first: 1) { nodes { id identifier project { name } } } }";
        let data = json!({"issues": {"nodes": [{"id": "u", "identifier": "XA-1", "title": "t", "project": {"id": "p", "name": "P"}}]}});
        let pruned = prune_to_selection(data, &selection_tree(q));
        let node = &pruned["issues"]["nodes"][0];
        assert_eq!(node["project"]["name"], "P");
        assert!(node["project"].get("id").is_none(), "{node}");
        assert!(node.get("title").is_none(), "{node}");
        assert!(node.get("id").is_some());
    }

    #[test]
    fn test_fake_faults() {
        let fake = FakeLinear::new();
        fake.fault("issueLabelCreate", Fault::Reject);
        let r = fake
            .query(q::LABEL_CREATE_MUTATION, json!({"input": {"name": "x"}}))
            .unwrap();
        assert_eq!(r["issueLabelCreate"]["success"], false);
    }

    /// Reference model: a list ordered by sortOrder.
    #[derive(Debug, Clone)]
    enum Op {
        Create,
        SetSort(usize, i32),
        Relate(usize, usize),
    }

    fn arb_ops() -> impl Strategy<Value = Vec<Op>> {
        prop::collection::vec(
            prop_oneof![
                Just(Op::Create),
                (0usize..8, -5000i32..5000).prop_map(|(i, s)| Op::SetSort(i, s)),
                (0usize..8, 0usize..8).prop_map(|(a, b)| Op::Relate(a, b)),
            ],
            0..30,
        )
    }

    proptest! {
        #[test]
        fn prop_fake_is_a_model(ops in arb_ops()) {
            let fake = FakeLinear::new();
            let p = fake.add_project("P");
            let mut model: Vec<(String, f64)> = Vec::new();
            let mut rels: Vec<(String, String)> = Vec::new();
            for op in ops {
                match op {
                    Op::Create => {
                        let d = fake.query(q::CREATE_MUTATION, json!({"input": {"title": "t", "teamId": "team-xa", "projectId": p}})).unwrap();
                        let key = d["issueCreate"]["issue"]["identifier"].as_str().unwrap().to_string();
                        let min = model.iter().map(|m| m.1).fold(f64::INFINITY, f64::min);
                        model.push((key, if min.is_finite() { min - 1000.0 } else { -1000.0 }));
                    }
                    Op::SetSort(i, so) if !model.is_empty() => {
                        let i = i % model.len();
                        let uuid = fake.uuid_of(&model[i].0);
                        fake.query(q::UPDATE_MUTATION, json!({"id": uuid, "input": {"sortOrder": f64::from(so)}})).unwrap();
                        model[i].1 = f64::from(so);
                    }
                    Op::Relate(a, b) if !model.is_empty() => {
                        let (a, b) = (a % model.len(), b % model.len());
                        let (ua, ub) = (fake.uuid_of(&model[a].0), fake.uuid_of(&model[b].0));
                        fake.query(q::RELATION_MUTATION, json!({"input": {"issueId": ua, "relatedIssueId": ub, "type": "blocks"}})).unwrap();
                        rels.push((model[a].0.clone(), model[b].0.clone()));
                    }
                    _ => {}
                }
            }
            let mut expected = model.clone();
            expected.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
            let mut got: Vec<(String, f64)> = fake.order_of(&p).iter().map(|k| (k.clone(), fake.sort_order_of(k))).collect();
            got.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
            prop_assert_eq!(got, expected);
            let s = fake.state.borrow();
            let got_rels: Vec<(String, String)> = s.relations.iter().map(|r| (s.key_of(&r.from), s.key_of(&r.to))).collect();
            prop_assert_eq!(got_rels, rels);
        }
    }
}
