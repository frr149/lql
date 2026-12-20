use crate::cli::{
    EpicAction, EpicAddOpts, EpicCommentOpts, EpicCreateOpts, EpicLintOpts, EpicListOpts, EpicOpts,
    EpicUpdateOpts, EpicViewOpts,
};
use crate::client::{Client, GraphQLClient, LinearMeta};
use crate::commands::comment::{CommentSource, resolve_body_from_source};
use crate::commands::create::get_description_from_args;
use crate::commands::update::find_issue_by_identifier;
use crate::config::Config;
use crate::format;
use serde_json::Value;
use std::io::IsTerminal;

pub fn run(config: &Config, opts: &EpicOpts) -> Result<(), String> {
    match &opts.action {
        EpicAction::Create(opts) => run_create(config, opts),
        EpicAction::List(opts) => run_list(config, opts),
        EpicAction::View(opts) => run_view(config, opts),
        EpicAction::Add(opts) => run_add(config, opts),
        EpicAction::Link(opts) => {
            let client = Client::new(&config.auth)?;
            let out = link_output(&client, &opts.epic_id, &opts.project, opts.link_mode.mode())?;
            println!("{out}");
            Ok(())
        }
        EpicAction::Unlink(opts) => {
            let client = Client::new(&config.auth)?;
            println!("{}", unlink_output(&client, &opts.epic_id, &opts.project)?);
            Ok(())
        }
        EpicAction::Update(opts) => run_update(config, opts),
        EpicAction::Comment(opts) => run_comment(config, opts),
        EpicAction::Move(opts) => {
            let client = Client::new(&config.auth)?;
            println!("{}", move_output(&client, opts)?);
            Ok(())
        }
        EpicAction::Check(opts) => {
            let client = Client::new(&config.auth)?;
            let (out, consistent) = check_output(&client, &opts.epic_id)?;
            println!("{out}");
            if consistent {
                Ok(())
            } else {
                Err("epic order contradicts its blocking relations".into())
            }
        }
        EpicAction::Lint(opts) => {
            let client = Client::new(&config.auth)?;
            let (out, clean) = lint_output(&client, opts)?;
            println!("{out}");
            if clean {
                Ok(())
            } else {
                Err("epics have problems".into())
            }
        }
    }
}

/// `lql epic check`: the report and whether the order is consistent.
pub(crate) fn check_output(
    client: &dyn GraphQLClient,
    epic_ref: &crate::domain::ids::EpicRef,
) -> Result<(String, bool), String> {
    let epic = find_epic_by_ref(client, epic_ref)?;
    let epic_ref = &epic_ref.to_string();
    let project = epic_project(&epic, epic_ref)?;
    let order = crate::order::read_order(client, &project)?;
    let edges = project_block_edges(client, &project)?;
    Ok(render_check(&order, &edges, epic_ref))
}

pub(crate) fn project_block_edges(
    client: &dyn GraphQLClient,
    project: &crate::domain::ids::ProjectRef,
) -> Result<Vec<crate::domain::relations::BlockEdge>, String> {
    let relations = crate::order::read_relations(client, project.id.as_str())?;
    Ok(relations
        .iter()
        .flat_map(|(k, e)| crate::domain::relations::block_edges(k, e))
        .collect())
}

pub(crate) fn render_check(
    order: &crate::order::ProjectOrder,
    edges: &[crate::domain::relations::BlockEdge],
    epic_ref: &str,
) -> (String, bool) {
    use crate::order::{OrderCheck, check_order, repair};
    match check_order(order, edges) {
        OrderCheck::Consistent { edges_checked } => (
            format!("✓ order consistent with {edges_checked} blocking relations"),
            true,
        ),
        OrderCheck::Violated(vs) => {
            let mut lines = vec![format!(
                "✗ {} issues are above an issue that blocks them:",
                vs.len()
            )];
            for v in &vs {
                lines.push(format!("  {}", v.line()));
            }
            match repair(order, edges) {
                Some(moves) => {
                    lines.push("Fix (in this order):".into());
                    for m in moves {
                        lines.push(format!("  {}", m.command(epic_ref)));
                    }
                }
                None => lines.push("No order satisfies these relations (a blocking cycle).".into()),
            }
            (lines.join("\n"), false)
        }
    }
}

/// After placing `keys`, the blocking relations they now contradict (one
/// relations read). Printed on stderr by the callers.
pub(crate) fn order_warnings(
    client: &dyn GraphQLClient,
    project: &crate::domain::ids::ProjectRef,
    keys: &[crate::domain::ids::IssueKey],
    epic: Option<&str>,
) -> Result<Vec<String>, String> {
    use crate::order::{OrderCheck, check_order, read_order};
    let edges: Vec<_> = project_block_edges(client, project)?
        .into_iter()
        .filter(|e| keys.contains(&e.blocker) || keys.contains(&e.blocked))
        .collect();
    if edges.is_empty() {
        return Ok(Vec::new());
    }
    let order = read_order(client, project)?;
    Ok(match check_order(&order, &edges) {
        OrderCheck::Consistent { .. } => Vec::new(),
        OrderCheck::Violated(vs) => vs.iter().map(|v| fix_line(v, epic)).collect(),
    })
}

/// `<violation>. Fix: lql epic move …`, with the real epic when it is known.
pub(crate) fn fix_line(v: &crate::order::OrderViolation, epic: Option<&str>) -> String {
    match epic {
        Some(e) => format!("{}. Fix: {}", v.line(), v.fix().command(e)),
        None => format!(
            "{}. Fix: {} (find <EPIC> with lql epic list)",
            v.line(),
            v.fix().command("<EPIC>")
        ),
    }
}

/// The single backing project of an epic, as a typed reference.
pub(crate) fn epic_project(
    epic: &Value,
    epic_ref: &str,
) -> Result<crate::domain::ids::ProjectRef, String> {
    let id = require_backing_project_id(epic, epic_ref)?;
    let name = epic["projects"]["nodes"][0]["name"]
        .as_str()
        .unwrap_or("project")
        .to_string();
    Ok(crate::domain::ids::ProjectRef {
        id: crate::domain::ids::ProjectId::from_linear(id),
        name,
    })
}

/// `lql epic move`: read, plan, write, re-read; prints the order read back.
pub(crate) fn move_output(
    client: &dyn GraphQLClient,
    opts: &crate::cli::EpicMoveOpts,
) -> Result<String, String> {
    use crate::order::{MoveBlock, MovePlan, MoveRequest, move_in_project};
    // Validated before any request: block and anchor (M3).
    let block = MoveBlock::new(opts.issue_ids.clone())?;
    let req = MoveRequest::new(block, opts.position.target()).map_err(|e| e.to_string())?;
    let epic = find_epic_by_ref(client, &opts.epic_id)?;
    let project = epic_project(&epic, &opts.epic_id.to_string())?;
    let (plan, back) = move_in_project(client, &project, &req)?;
    let mut lines = Vec::new();
    for key in req.block().keys() {
        let report = back.report(key).map_err(|e| e.to_string())?;
        let verb = match plan {
            MovePlan::AlreadyInPlace => "already in place",
            MovePlan::Moves(_) => "moved",
        };
        lines.push(format!("✓ {key} {verb}: {}", report.line()));
    }
    for p in back.order().issues() {
        let mark = if req.block().keys().contains(&p.issue.key) {
            "*"
        } else {
            " "
        };
        lines.push(format!("  {mark}{:>3} {}", p.rank, p.issue.key));
    }
    Ok(lines.join("\n"))
}

fn run_create(config: &Config, opts: &EpicCreateOpts) -> Result<(), String> {
    if let Some(project) = &opts.project {
        let client = Client::new(&config.auth)?;
        let body =
            get_description_from_args(opts.description.as_ref(), opts.description_file.as_ref())?;
        let epic = create_epic_with_project(
            &client,
            &opts.title,
            body.as_deref(),
            project,
            opts.link_mode.mode(),
        )?;
        return print_created_epic(&epic, opts.json);
    }
    let cwd = std::env::current_dir().map_err(|e| format!("Could not get cwd: {e}"))?;
    let client = Client::new(&config.auth)?;
    let meta = LinearMeta::fetch(&client)?;

    let team_keys = if let Some(team_keys) = &opts.team {
        // An explicit --team must be rejected if retired, same as everywhere else
        // (a retired team must never resolve as live).
        for key in team_keys {
            if let Some(msg) = config.retired_team_message(key) {
                return Err(format!("Team {key} is retired. {msg}"));
            }
        }
        team_keys.clone()
    } else {
        let (team_key, _project, _label, team_source) = config.resolve_team(None, &cwd)?;
        if team_source == crate::config::TeamSource::Default {
            crate::print_warning(
                &crate::config::team_fallback_warning(&team_key),
                crate::cli::machine_mode(),
            );
        }
        vec![team_key]
    };
    let team_ids = resolve_team_ids(&meta, &team_keys)?;

    let body =
        get_description_from_args(opts.description.as_ref(), opts.description_file.as_ref())?;

    let epic = create_epic(&client, &opts.title, body.as_deref(), &team_ids)?;
    print_created_epic(&epic, opts.json)
}

fn print_created_epic(epic: &Value, json: bool) -> Result<(), String> {
    if json {
        println!("{}", serde_json::to_string_pretty(epic).unwrap_or_default());
    } else {
        println!("{}", format::format_epic_created(epic));
    }
    Ok(())
}

/// Creates an epic atomically: initiative + backing project + link.
///
/// If the backing project cannot be created or linked, every entity created so
/// far is rolled back, so a failed `epic create` never leaves an orphan
/// initiative or project behind (and a retry always starts clean). The returned
/// epic is built entirely from the create mutation's own payload — there is no
/// read-back, which keeps the create path off Linear's GraphQL complexity limit.
fn create_epic(
    client: &dyn GraphQLClient,
    title: &str,
    body: Option<&str>,
    team_ids: &[String],
) -> Result<Value, String> {
    let input = build_initiative_input(title, body);
    let epic_data = client.query(
        crate::queries::INITIATIVE_CREATE_MUTATION,
        serde_json::json!({ "input": input }),
    )?;

    let success = epic_data
        .get("initiativeCreate")
        .and_then(|c| c.get("success"))
        .and_then(|s| s.as_bool())
        .unwrap_or(false);
    if !success {
        return Err("Failed to create epic.".to_string());
    }

    let mut epic = epic_data
        .get("initiativeCreate")
        .and_then(|c| c.get("initiative"))
        .cloned()
        .ok_or("Could not parse created epic from response")?;
    let epic_id = epic
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or("Epic has no id")?
        .to_string();
    let epic_slug = epic
        .get("slugId")
        .and_then(|v| v.as_str())
        .unwrap_or(&epic_id)
        .to_string();

    let project = match ensure_backing_project(client, title, body, team_ids, &epic_id) {
        Ok(project) => project,
        Err(err) => {
            // The initiative exists but has no usable backing project. Roll it
            // back so `epic create` is all-or-nothing.
            return Err(match delete_initiative(client, &epic_id) {
                Ok(()) => {
                    format!("Epic backing project failed: {err}. Rolled back epic {epic_slug}.")
                }
                Err(rollback_err) => format!(
                    "Epic backing project failed: {err}. \
                     WARNING: could not roll back epic {epic_slug}: {rollback_err}"
                ),
            });
        }
    };

    // Attach the backing project we just created (not a read-back) so `--json`
    // output is complete while the create path stays atomic.
    epic["projects"] = serde_json::json!({ "nodes": [project] });
    Ok(epic)
}

fn run_list(config: &Config, opts: &EpicListOpts) -> Result<(), String> {
    let client = Client::new(&config.auth)?;
    println!("{}", list_output(&client, opts)?);
    Ok(())
}

/// The whole `epic list` output, without I/O: testable against `FakeLinear`.
pub(crate) fn list_output(
    client: &dyn GraphQLClient,
    opts: &EpicListOpts,
) -> Result<String, String> {
    let limit = if opts.all {
        250
    } else {
        opts.limit.unwrap_or(50)
    };
    let epics = fetch_epics(client, opts.team.as_deref(), limit)?;

    if opts.json {
        Ok(epics
            .iter()
            .map(format::format_epic_json)
            .collect::<Vec<_>>()
            .join("\n"))
    } else {
        let refs: Vec<&Value> = epics.iter().collect();
        Ok(format!(
            "{}\n{}",
            format::format_epics_toon(&refs),
            format::format_epics_footer(&epics, limit)
        ))
    }
}

/// Most epics `epic lint` reads (Linear's page maximum).
const LINT_LIMIT: u32 = 250;

/// `lql epic lint`: the report and whether no epic has a problem.
pub(crate) fn lint_output(
    client: &dyn GraphQLClient,
    opts: &EpicLintOpts,
) -> Result<(String, bool), String> {
    use crate::domain::epic_lint::{EpicFacts, lint};
    let nodes = fetch_epics(client, None, LINT_LIMIT)?;
    let epics = nodes
        .iter()
        .map(EpicFacts::from_node)
        .collect::<Result<Vec<_>, _>>()?;
    let problems = lint(&epics);
    let clean = problems.is_empty();
    let mut lines: Vec<String> = Vec::new();
    if opts.json {
        for p in &problems {
            lines.push(serde_json::to_string(p).map_err(|e| e.to_string())?);
        }
    } else if clean {
        lines.push(format!("✓ {} epics, no problems", epics.len()));
    } else {
        lines.push(format!(
            "✗ {} problems in {} epics:",
            problems.len(),
            epics.len()
        ));
        lines.extend(problems.iter().map(|p| format!("  {}", p.line())));
    }
    if epics.len() >= LINT_LIMIT as usize {
        eprintln!("⚠ read only the first {LINT_LIMIT} epics; the rest were not checked");
    }
    Ok((lines.join("\n"), clean))
}

/// Up to `limit` epics, most recently updated first.
fn fetch_epics(
    client: &dyn GraphQLClient,
    team: Option<&str>,
    limit: u32,
) -> Result<Vec<Value>, String> {
    let mut filter = serde_json::json!({});
    if let Some(team) = team {
        filter["teams"] = serde_json::json!({"some": {"key": {"eq": team.to_uppercase()}}});
    }
    let data = client.query(
        crate::queries::INITIATIVES_QUERY,
        serde_json::json!({
            "filter": filter,
            "first": limit,
            "orderBy": "updatedAt",
        }),
    )?;
    let epics = data
        .get("initiatives")
        .and_then(|i| i.get("nodes"))
        .and_then(|n| n.as_array())
        .ok_or("Could not parse epics from response")?
        .clone();
    attach_issue_counts(client, epics)
}

/// Sets `issueCount` on every project node of `epics`, from a few root-level
/// pages of issues (never one request per epic: Linear's complexity budget).
fn attach_issue_counts(
    client: &dyn GraphQLClient,
    mut epics: Vec<Value>,
) -> Result<Vec<Value>, String> {
    let project_ids: Vec<String> = epics
        .iter()
        .flat_map(|e| {
            e["projects"]["nodes"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .filter_map(|p| p["id"].as_str().map(str::to_string))
        .collect();
    let mut counts: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
    if !project_ids.is_empty() {
        let mut after: Option<String> = None;
        loop {
            let data = client.query(
                crate::queries::PROJECT_ISSUE_COUNTS_QUERY,
                serde_json::json!({
                    "filter": {"project": {"id": {"in": project_ids}}},
                    "first": 250,
                    "after": after,
                }),
            )?;
            let page = &data["issues"];
            let nodes = page["nodes"]
                .as_array()
                .ok_or("Could not parse issue counts from response")?;
            for n in nodes {
                if let Some(pid) = n["project"]["id"].as_str() {
                    *counts.entry(pid.to_string()).or_default() += 1;
                }
            }
            if page["pageInfo"]["hasNextPage"].as_bool() != Some(true) {
                break;
            }
            after = page["pageInfo"]["endCursor"].as_str().map(str::to_string);
            if after.is_none() {
                return Err("Linear reported another page without a cursor".into());
            }
        }
    }
    for epic in &mut epics {
        if let Some(projects) = epic["projects"]["nodes"].as_array_mut() {
            for p in projects {
                let n = p["id"].as_str().and_then(|id| counts.get(id)).copied();
                p["issueCount"] = serde_json::json!(n.unwrap_or(0));
            }
        }
    }
    Ok(epics)
}

fn run_view(config: &Config, opts: &EpicViewOpts) -> Result<(), String> {
    let client = Client::new(&config.auth)?;
    println!("{}", view_output(&client, opts)?);
    Ok(())
}

/// The whole `epic view` output, without I/O: testable against `FakeLinear`.
pub(crate) fn view_output(
    client: &dyn GraphQLClient,
    opts: &EpicViewOpts,
) -> Result<String, String> {
    let mut epic = find_epic_by_ref(client, &opts.epic_id)?;
    attach_epic_issues(client, &mut epic)?;
    if opts.relations {
        attach_epic_relations(client, &mut epic)?;
    }
    if opts.json {
        Ok(serde_json::to_string_pretty(&epic).unwrap_or_default())
    } else {
        let mut out = format::format_epic_view(&epic, opts.body);
        if opts.relations
            && let Ok(project) = epic_project(&epic, &opts.epic_id.to_string())
        {
            // Reuses what was already read: no extra request.
            let nodes = epic["projects"]["nodes"][0]["issues"]["nodes"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let order = crate::order::ProjectOrder::from_nodes(project, &nodes)?;
            let mut edges = Vec::new();
            for n in &nodes {
                let Ok(this) = n["identifier"]
                    .as_str()
                    .unwrap_or("")
                    .parse::<crate::domain::ids::IssueKey>()
                else {
                    continue;
                };
                for other in n["blocks"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                {
                    if let Ok(blocked) = other.parse() {
                        edges.push(crate::domain::relations::BlockEdge {
                            blocker: this.clone(),
                            blocked,
                        });
                    }
                }
            }
            let (check, consistent) = render_check(&order, &edges, &opts.epic_id.to_string());
            if !consistent {
                out.push('\n');
                out.push_str(&check);
            }
        }
        Ok(out)
    }
}

fn run_add(config: &Config, opts: &EpicAddOpts) -> Result<(), String> {
    let client = Client::new(&config.auth)?;
    println!("{}", add_output(&client, opts)?);
    // Advisory, after a successful write: a failure here is a warning, never
    // a failed command (an agent would retry the write).
    let mode = crate::cli::machine_mode();
    let warnings = find_epic_by_ref(&client, &opts.epic_id)
        .and_then(|epic| epic_project(&epic, &opts.epic_id.to_string()))
        .and_then(|project| {
            order_warnings(
                &client,
                &project,
                &opts.issue_ids,
                Some(&opts.epic_id.to_string()),
            )
        });
    match warnings {
        Ok(ws) => ws.iter().for_each(|w| crate::print_warning(w, mode)),
        Err(e) => crate::print_warning(&format!("could not check the order: {e}"), mode),
    }
    Ok(())
}

pub(crate) fn add_output(client: &dyn GraphQLClient, opts: &EpicAddOpts) -> Result<String, String> {
    let meta = LinearMeta::fetch(client)?;
    let epic = find_epic_by_ref(client, &opts.epic_id)?;
    let epic_id = epic
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or("Epic has no id")?;
    let epic_ref_text = opts.epic_id.to_string();
    let epic_slug = epic
        .get("slugId")
        .and_then(|v| v.as_str())
        .unwrap_or(&epic_ref_text);
    let epic_name = epic.get("name").and_then(|v| v.as_str()).unwrap_or("Epic");

    let mut issues = Vec::new();
    for issue_id in &opts.issue_ids {
        issues.push(find_issue_by_identifier(client, &issue_id.to_string())?);
    }

    let project = match epic
        .get("projects")
        .and_then(|p| p.get("nodes"))
        .and_then(|n| n.as_array())
        .map(|nodes| nodes.len())
        .unwrap_or(0)
    {
        0 => {
            let team_ids = resolve_issue_team_ids(&meta, &issues)?;
            ensure_backing_project(client, epic_name, None, &team_ids, epic_id)?
        }
        1 => epic
            .get("projects")
            .and_then(|p| p.get("nodes"))
            .and_then(|n| n.as_array())
            .and_then(|nodes| nodes.first())
            .cloned()
            .ok_or("Could not read epic project")?,
        count => {
            return Err(format!(
                "Epic \"{epic_slug}\" has {count} projects. `lql epic add` only works when the epic has a single backing project."
            ));
        }
    };

    let project_id = project
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or("Epic project has no id")?;
    let project_name = project
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("project");

    let mut updated = Vec::new();
    let mut skipped = Vec::new();
    for issue in &issues {
        let issue_id = issue
            .get("id")
            .and_then(|v| v.as_str())
            .ok_or("Issue has no id")?;
        let identifier = issue
            .get("identifier")
            .and_then(|v| v.as_str())
            .ok_or("Issue has no identifier")?;
        let current_project_id = issue
            .get("project")
            .and_then(|p| p.get("id"))
            .and_then(|v| v.as_str());

        if current_project_id == Some(project_id) {
            skipped.push(identifier.to_string());
            continue;
        }

        let data = client.query(
            crate::queries::UPDATE_MUTATION,
            serde_json::json!({
                "id": issue_id,
                "input": {"projectId": project_id},
            }),
        )?;
        let success = data
            .get("issueUpdate")
            .and_then(|u| u.get("success"))
            .and_then(|s| s.as_bool())
            .unwrap_or(false);
        if !success {
            return Err(format!(
                "Failed to assign {identifier} to epic {epic_slug}."
            ));
        }
        updated.push(identifier.to_string());
    }

    // Placement (D2): the newly assigned go to the end by default; with an
    // explicit position, every listed issue goes there, together.
    let explicit = opts.position.target();
    let to_place: Vec<crate::domain::ids::IssueKey> = match explicit {
        Some(_) => opts.issue_ids.clone(),
        None => opts
            .issue_ids
            .iter()
            .filter(|k| updated.contains(&k.to_string()))
            .cloned()
            .collect(),
    };
    let target = explicit.unwrap_or(crate::order::Target::Last);
    let project_ref = crate::domain::ids::ProjectRef {
        id: crate::domain::ids::ProjectId::from_linear(project_id),
        name: project_name.to_string(),
    };
    let reports = if to_place.is_empty() {
        Vec::new()
    } else {
        crate::order::place_existing(client, &project_ref, &to_place, &target)?
    };

    let mut lines = vec![format!(
        "✓ {epic_slug} assigned {} issues via project {project_name}",
        updated.len()
    )];
    if !updated.is_empty() {
        lines.push(format!("  {}", updated.join(", ")));
    }
    if !skipped.is_empty() {
        lines.push(format!("  Already assigned: {}", skipped.join(", ")));
    }
    for r in &reports {
        lines.push(format!("  {}: {}", r.issue(), r.line()));
    }
    Ok(lines.join("\n"))
}

fn run_update(config: &Config, opts: &EpicUpdateOpts) -> Result<(), String> {
    let client = Client::new(&config.auth)?;
    println!("{}", update_output(&client, opts)?);
    Ok(())
}

/// Project status id for a status type, from the workspace's statuses.
fn project_status_id(
    client: &dyn GraphQLClient,
    wanted: crate::domain::status::ProjectStatusType,
) -> Result<String, String> {
    let data = client.query_no_vars(crate::queries::PROJECT_STATUSES_QUERY)?;
    let nodes = data["projectStatuses"]["nodes"]
        .as_array()
        .ok_or("Could not read project statuses")?;
    for n in nodes {
        let ty: Option<crate::domain::status::ProjectStatusType> =
            serde_json::from_value(n["type"].clone()).ok();
        if ty == Some(wanted) {
            return n["id"]
                .as_str()
                .map(str::to_string)
                .ok_or_else(|| "project status without id".into());
        }
    }
    Err(format!(
        "The workspace has no project status of type {wanted:?}"
    ))
}

pub(crate) fn update_output(
    client: &dyn GraphQLClient,
    opts: &EpicUpdateOpts,
) -> Result<String, String> {
    let mut inputs = build_epic_update_inputs(opts)?;
    if let Some(ps) = inputs.project_status {
        inputs.project["statusId"] = Value::String(project_status_id(client, ps)?);
    }

    let epic = find_epic_by_ref(client, &opts.epic_id)?;
    let epic_id = epic
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or("Epic has no id")?
        .to_string();
    let epic_ref_text = opts.epic_id.to_string();
    let epic_slug = epic
        .get("slugId")
        .and_then(|v| v.as_str())
        .unwrap_or(&epic_ref_text)
        .to_string();

    // Per scope decision: do not silently auto-create a backing project. The
    // missing-backing-project case is rare for `lql`-managed epics, and the
    // failure message points to `lql epic add`, which is the supported way.
    let project_id = require_backing_project_id(&epic, &epic_slug)?;

    let updated_initiative =
        run_initiative_update(client, &epic_id, &inputs.initiative, &epic_slug)?;
    let updated_project = if inputs.project.as_object().is_some_and(|o| !o.is_empty()) {
        run_project_update(client, &project_id, &inputs.project).map_err(|e| {
            format!(
                "epic {epic_slug} updated ({}), but its backing project was not: {e}",
                inputs.fields.join(", ")
            )
        })?
    } else {
        Value::Null
    };

    if opts.json {
        let payload = serde_json::json!({
            "initiative": updated_initiative,
            "project": updated_project,
            "fields": inputs.fields,
        });
        Ok(serde_json::to_string_pretty(&payload).unwrap_or_default())
    } else {
        let mut out = format::format_epic_updated(&epic_slug, &inputs.fields);
        if inputs.project_status.is_some() {
            // Confirmation read from the responses, not from the request.
            out.push_str(&format!(
                "\n  status: epic {} | project {}",
                updated_initiative["status"].as_str().unwrap_or("?"),
                updated_project["status"]["type"].as_str().unwrap_or("?")
            ));
        }
        Ok(out)
    }
}

fn run_comment(config: &Config, opts: &EpicCommentOpts) -> Result<(), String> {
    let client = Client::new(&config.auth)?;

    let is_terminal = std::io::stdin().is_terminal();
    let body = resolve_body_from_source(
        &CommentSource {
            body: opts.body.as_deref(),
            body_flag: opts.body_flag.as_deref(),
            file: opts.file.as_deref(),
            usage_hint: "lql epic comment ID \"text\" or --file or stdin",
        },
        &mut std::io::stdin(),
        is_terminal,
    )?;

    let epic = find_epic_by_ref(&client, &opts.epic_id)?;
    let epic_id = epic
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or("Epic has no id")?
        .to_string();
    let epic_ref_text = opts.epic_id.to_string();
    let epic_slug = epic
        .get("slugId")
        .and_then(|v| v.as_str())
        .unwrap_or(&epic_ref_text)
        .to_string();

    let project_id = resolve_single_backing_project_id(&epic, &epic_slug)?;

    create_comment(
        &client,
        serde_json::json!({ "initiativeId": epic_id, "body": body }),
        &format!("epic {epic_slug}"),
    )?;

    if let Some(project_id) = &project_id {
        create_comment(
            &client,
            serde_json::json!({ "projectId": project_id, "body": body }),
            &format!("backing project of {epic_slug}"),
        )?;
        println!("✓ Comment added to {epic_slug} (initiative + backing project)");
    } else {
        println!("✓ Comment added to {epic_slug}");
    }

    Ok(())
}

/// Inputs split per target (initiative + optional backing project) plus the
/// human-readable list of fields actually changed.
#[derive(Debug)]
pub(crate) struct EpicUpdateInputs {
    pub initiative: Value,
    pub project: Value,
    pub fields: Vec<String>,
    /// Resolved to a `statusId` against the workspace's project statuses.
    pub project_status: Option<crate::domain::status::ProjectStatusType>,
}

/// Translates `EpicUpdateOpts` into the two `*UpdateInput` payloads.
///
/// Rules enforced here so the runtime can stay focused on the API call:
/// - at least one update flag is required,
/// - `--description` and `--description-file` are mutually exclusive,
/// - the long markdown body goes to `content`, never to the length-capped
///   `description`,
/// - `--summary` updates the short Linear `description`,
/// - `--target-date` is shallow-validated as `YYYY-MM-DD`,
/// - title updates apply the initiative name verbatim and the truncated
///   backing-project name.
pub(crate) fn build_epic_update_inputs(opts: &EpicUpdateOpts) -> Result<EpicUpdateInputs, String> {
    if opts.description.is_some() && opts.description_file.is_some() {
        return Err("--description and --description-file are mutually exclusive".to_string());
    }

    let body = crate::commands::create::explicit_body_from_args(
        opts.description.as_ref(),
        opts.description_file.as_ref(),
    )?;

    let mut initiative = serde_json::Map::new();
    let mut project = serde_json::Map::new();
    let mut fields: Vec<String> = Vec::new();

    if let Some(title) = opts.title.as_deref() {
        initiative.insert("name".to_string(), Value::String(title.to_string()));
        project.insert("name".to_string(), Value::String(project_name_for(title)));
        fields.push("title".to_string());
    }
    if let Some(body) = body {
        initiative.insert("content".to_string(), Value::String(body.clone()));
        project.insert("content".to_string(), Value::String(body));
        fields.push("content".to_string());
    }
    if let Some(summary) = opts.summary.as_deref() {
        initiative.insert(
            "description".to_string(),
            Value::String(summary.to_string()),
        );
        project.insert(
            "description".to_string(),
            Value::String(summary.to_string()),
        );
        fields.push("summary".to_string());
    }
    if let Some(target) = opts.target_date.as_deref() {
        validate_target_date(target)?;
        initiative.insert("targetDate".to_string(), Value::String(target.to_string()));
        project.insert("targetDate".to_string(), Value::String(target.to_string()));
        fields.push("targetDate".to_string());
    }

    let mut project_status = None;
    if let Some(status) = opts.status {
        let (ini, proj) = crate::domain::status::epic_status_targets(status);
        initiative.insert(
            "status".to_string(),
            Value::String(ini.api_name().to_string()),
        );
        project_status = Some(proj);
        fields.push("status".to_string());
    }

    if fields.is_empty() {
        return Err(
            "No update fields provided. Pass at least one of --title, --description, \
             --description-file, --summary, --target-date, --status."
                .to_string(),
        );
    }

    Ok(EpicUpdateInputs {
        initiative: Value::Object(initiative),
        project: Value::Object(project),
        fields,
        project_status,
    })
}

fn run_initiative_update(
    client: &dyn GraphQLClient,
    epic_uuid: &str,
    input: &Value,
    epic_slug: &str,
) -> Result<Value, String> {
    let data = client.query(
        crate::queries::INITIATIVE_UPDATE_MUTATION,
        serde_json::json!({ "id": epic_uuid, "input": input }),
    )?;
    let success = data
        .get("initiativeUpdate")
        .and_then(|u| u.get("success"))
        .and_then(|s| s.as_bool())
        .unwrap_or(false);
    if !success {
        return Err(format!("Failed to update epic {epic_slug}."));
    }
    data.get("initiativeUpdate")
        .and_then(|u| u.get("initiative"))
        .cloned()
        .ok_or_else(|| "Could not parse updated initiative from response".to_string())
}

pub(crate) fn run_project_update(
    client: &dyn GraphQLClient,
    project_uuid: &str,
    input: &Value,
) -> Result<Value, String> {
    let data = client.query(
        crate::queries::PROJECT_UPDATE_MUTATION,
        serde_json::json!({ "id": project_uuid, "input": input }),
    )?;
    let success = data
        .get("projectUpdate")
        .and_then(|u| u.get("success"))
        .and_then(|s| s.as_bool())
        .unwrap_or(false);
    if !success {
        return Err(format!("Failed to update project {project_uuid}."));
    }
    data.get("projectUpdate")
        .and_then(|u| u.get("project"))
        .cloned()
        .ok_or_else(|| "Could not parse updated project from response".to_string())
}

pub(crate) fn create_comment(
    client: &dyn GraphQLClient,
    input: Value,
    target: &str,
) -> Result<(), String> {
    let data = client.query(
        crate::queries::COMMENT_MUTATION,
        serde_json::json!({ "input": input }),
    )?;
    let success = data
        .get("commentCreate")
        .and_then(|c| c.get("success"))
        .and_then(|s| s.as_bool())
        .unwrap_or(false);
    if success {
        Ok(())
    } else {
        Err(format!("Failed to add comment to {target}"))
    }
}

/// Returns the UUID of the epic's single backing project, or:
/// - `Ok(None)` if the epic has zero backing projects (caller decides what to do),
/// - `Err(...)` if it has more than one.
///
/// MVP rejects the multi-project case loud: `lql` cannot pick the right target
/// on the user's behalf, and silently writing to the first one would be a
/// surprise.
fn resolve_single_backing_project_id(
    epic: &Value,
    epic_slug: &str,
) -> Result<Option<String>, String> {
    let projects = epic
        .get("projects")
        .and_then(|p| p.get("nodes"))
        .and_then(|n| n.as_array())
        .cloned()
        .unwrap_or_default();
    match projects.len() {
        0 => Ok(None),
        1 => Ok(Some(
            projects[0]
                .get("id")
                .and_then(|v| v.as_str())
                .ok_or("Epic project has no id")?
                .to_string(),
        )),
        n => Err(format!(
            "Epic \"{epic_slug}\" has {n} backing projects. \
             `lql epic update`/`comment` only work when the epic has a single backing project."
        )),
    }
}

/// Returns an error if the epic has no backing project — for callers that
/// require one (update, comment). Suggests `lql epic add` so the user has a
/// clear path forward without `lql` silently creating projects on their
/// behalf.
fn require_backing_project_id(epic: &Value, epic_slug: &str) -> Result<String, String> {
    resolve_single_backing_project_id(epic, epic_slug)?.ok_or_else(|| {
        format!(
            "Epic \"{epic_slug}\" has no backing project. \
                 Run `lql epic add {epic_slug} <ISSUE-ID>` to create one, or use `lql epic create`."
        )
    })
}

/// Shallow check: TimelessDate is `YYYY-MM-DD`. Linear will reject impossible
/// dates anyway; we just block obvious typos before the API round-trip.
pub(crate) fn validate_target_date(date: &str) -> Result<(), String> {
    let bytes = date.as_bytes();
    let well_shaped = bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(i, &c)| matches!(i, 4 | 7) || c.is_ascii_digit());
    if !well_shaped {
        return Err(format!("--target-date must be YYYY-MM-DD (got \"{date}\")"));
    }
    Ok(())
}

/// Builds the `InitiativeFilter` OR-clause for an epic reference.
///
/// `slugId` accepts any string, but `id` is validated as a UUID — passing a
/// 12-char slug to `id.eq` is rejected by Linear with an "Argument Validation
/// Error". So the `id` branch is only added when the ref actually looks like a
/// UUID. Extracted as a pure function so this PR #12 regression is guarded by a
/// network-free unit test (TOOL-128), not only by the live `epic` smoke test.
fn build_epic_ref_filter(epic_ref: &crate::domain::ids::EpicRef) -> Value {
    use crate::domain::ids::EpicRef;
    let or_conditions = match epic_ref {
        // A slug-shaped word may also be a one-word name.
        EpicRef::Slug(slug) => vec![
            serde_json::json!({"slugId": {"eq": slug.as_str()}}),
            serde_json::json!({"name": {"eqIgnoreCase": slug.as_str()}}),
        ],
        EpicRef::Id(id) => vec![
            serde_json::json!({"slugId": {"eq": id.as_str()}}),
            serde_json::json!({"id": {"eq": id.as_str()}}),
        ],
        EpicRef::Name(name) => vec![serde_json::json!({"name": {"eqIgnoreCase": name}})],
    };
    serde_json::json!({ "or": or_conditions })
}

fn find_epic_by_ref(
    client: &dyn GraphQLClient,
    epic_ref: &crate::domain::ids::EpicRef,
) -> Result<Value, String> {
    let filter = build_epic_ref_filter(epic_ref);

    let data = client.query(
        crate::queries::INITIATIVE_BY_REF_QUERY,
        serde_json::json!({ "filter": filter }),
    )?;

    let nodes = data
        .get("initiatives")
        .and_then(|i| i.get("nodes"))
        .and_then(|n| n.as_array())
        .cloned()
        .unwrap_or_default();
    pick_epic(nodes, epic_ref)
}

/// The epic a reference names among the candidates Linear returned. An exact
/// slug or id wins over a name; two epics with the same name are ambiguous
/// (never silently the first one).
fn pick_epic(nodes: Vec<Value>, epic_ref: &crate::domain::ids::EpicRef) -> Result<Value, String> {
    let wanted = epic_ref.to_string();
    let by_key = |n: &Value| {
        n.get("slugId").and_then(Value::as_str) == Some(wanted.as_str())
            || n.get("id").and_then(Value::as_str) == Some(wanted.as_str())
    };
    if let Some(exact) = nodes.iter().find(|n| by_key(n)) {
        return Ok(exact.clone());
    }
    match nodes.as_slice() {
        [] => Err(format!(
            "Epic \"{epic_ref}\" not found (by slug, UUID or name; see lql epic list)."
        )),
        [one] => Ok(one.clone()),
        many => {
            let slugs: Vec<&str> = many
                .iter()
                .filter_map(|n| n.get("slugId").and_then(Value::as_str))
                .collect();
            Err(format!(
                "{} epics are named \"{epic_ref}\": {}. Use the slug.",
                many.len(),
                slugs.join(", ")
            ))
        }
    }
}

/// Fetches the issues of every backing project and nests them back under each
/// project node, so the formatter sees the shape it expects.
///
/// `INITIATIVE_BY_REF_QUERY` no longer nests `issues` under each project — that
/// extra connection level multiplied page sizes past Linear's complexity
/// budget. `epic view` fetches them here instead, with a flat, project-filtered
/// `ISSUES_QUERY` that stays comfortably within budget.
/// Adds `blocked_by` / `blocks` (issue keys) to every issue node of the epic.
fn attach_epic_relations(client: &dyn GraphQLClient, epic: &mut Value) -> Result<(), String> {
    use crate::domain::relations::{Meaning, meaning};
    let Some(projects) = epic
        .get_mut("projects")
        .and_then(|p| p.get_mut("nodes"))
        .and_then(|n| n.as_array_mut())
    else {
        return Ok(());
    };
    for project in projects {
        let Some(project_id) = project
            .get("id")
            .and_then(|v| v.as_str())
            .map(str::to_string)
        else {
            continue;
        };
        let relations = crate::order::read_relations(client, &project_id)?;
        if let Some(nodes) = project["issues"]["nodes"].as_array_mut() {
            for node in nodes {
                let key = node["identifier"].as_str().unwrap_or("").to_string();
                let edges = relations
                    .iter()
                    .find(|(k, _)| k.to_string() == key)
                    .map(|(_, e)| e.clone())
                    .unwrap_or_default();
                let pick = |m: Meaning| -> Vec<String> {
                    edges
                        .iter()
                        .filter(|e| meaning(e.kind, e.direction) == m)
                        .map(|e| e.other.to_string())
                        .collect()
                };
                node["blocked_by"] = serde_json::json!(pick(Meaning::BlockedBy));
                node["blocks"] = serde_json::json!(pick(Meaning::Blocks));
            }
        }
    }
    Ok(())
}

fn attach_epic_issues(client: &dyn GraphQLClient, epic: &mut Value) -> Result<(), String> {
    let Some(projects) = epic
        .get_mut("projects")
        .and_then(|p| p.get_mut("nodes"))
        .and_then(|n| n.as_array_mut())
    else {
        return Ok(());
    };
    for project in projects {
        let Some(project_id) = project
            .get("id")
            .and_then(|v| v.as_str())
            .map(str::to_string)
        else {
            continue;
        };
        // Manual order (PRD D1), ranked by the single ProjectOrder: a node
        // without a finite sortOrder fails loud instead of being placed.
        let nodes = crate::order::fetch_project_nodes(client, &project_id)?;
        let project_ref = crate::domain::ids::ProjectRef {
            id: crate::domain::ids::ProjectId::from_linear(project_id.clone()),
            name: project
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("project")
                .to_string(),
        };
        let order = crate::order::ProjectOrder::from_nodes(project_ref, &nodes)?;
        project["issues"] = serde_json::json!({ "nodes": order.ranked_nodes(&nodes) });
    }
    Ok(())
}

fn resolve_team_ids(meta: &LinearMeta, team_keys: &[String]) -> Result<Vec<String>, String> {
    let mut team_ids = Vec::new();
    for key in team_keys {
        let team = meta.find_team(key)?;
        if !team_ids.iter().any(|id| id == &team.id) {
            team_ids.push(team.id.clone());
        }
    }
    Ok(team_ids)
}

fn resolve_issue_team_ids(meta: &LinearMeta, issues: &[Value]) -> Result<Vec<String>, String> {
    let team_keys: Vec<String> = issues
        .iter()
        .filter_map(|issue| {
            issue
                .get("team")
                .and_then(|t| t.get("key"))
                .and_then(|v| v.as_str())
                .map(ToOwned::to_owned)
        })
        .collect();
    resolve_team_ids(meta, &team_keys)
}

/// Builds the `InitiativeCreateInput` for a new epic.
///
/// The long markdown body goes in `content`. It must NOT go in `description`:
/// Linear caps `InitiativeCreateInput.description` at ~255 chars and rejects
/// anything longer with an "Argument Validation Error".
fn build_initiative_input(title: &str, body: Option<&str>) -> Value {
    let mut input = serde_json::json!({ "name": title });
    if let Some(body) = body {
        input["content"] = serde_json::json!(body);
    }
    input
}

/// Linear caps `ProjectCreateInput.name` at 80 characters.
pub(crate) const PROJECT_NAME_MAX: usize = 80;

/// The backing project's name, truncated to Linear's 80-char limit.
///
/// `ProjectCreateInput.name` is rejected with an "Argument Validation Error"
/// above 80 chars — and epic titles routinely run longer. The backing project
/// only has to identify the epic, so a truncated title (with an ellipsis to
/// signal it) is fine; the full title lives on the initiative.
fn project_name_for(title: &str) -> String {
    if title.chars().count() <= PROJECT_NAME_MAX {
        return title.to_string();
    }
    let truncated: String = title.chars().take(PROJECT_NAME_MAX - 1).collect();
    format!("{truncated}…")
}

/// Builds the `ProjectCreateInput` for an epic's backing project.
///
/// As with the initiative, the long body belongs in `content`, never in the
/// length-capped `description`. The `name` is truncated to fit Linear's
/// 80-char project-name limit.
fn build_project_input(title: &str, body: Option<&str>, team_ids: &[String]) -> Value {
    let mut input = serde_json::json!({
        "name": project_name_for(title),
        "teamIds": team_ids,
    });
    if let Some(body) = body {
        input["content"] = serde_json::json!(body);
    }
    input
}

fn ensure_backing_project(
    client: &dyn GraphQLClient,
    title: &str,
    body: Option<&str>,
    team_ids: &[String],
    epic_id: &str,
) -> Result<Value, String> {
    let input = build_project_input(title, body, team_ids);
    let project_data = client.query(
        crate::queries::PROJECT_CREATE_MUTATION,
        serde_json::json!({ "input": input }),
    )?;

    let success = project_data
        .get("projectCreate")
        .and_then(|c| c.get("success"))
        .and_then(|s| s.as_bool())
        .unwrap_or(false);
    if !success {
        return Err("Linear rejected the backing project".to_string());
    }

    let project = project_data
        .get("projectCreate")
        .and_then(|c| c.get("project"))
        .cloned()
        .ok_or("Could not parse created project from response")?;
    let project_id = project
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or("Backing project has no id")?;

    let link_result = client.query(
        crate::queries::INITIATIVE_TO_PROJECT_CREATE_MUTATION,
        serde_json::json!({
            "input": {
                "initiativeId": epic_id,
                "projectId": project_id,
            }
        }),
    );

    let linked = link_result
        .as_ref()
        .ok()
        .and_then(|d| d.get("initiativeToProjectCreate"))
        .and_then(|c| c.get("success"))
        .and_then(|s| s.as_bool())
        .unwrap_or(false);

    if !linked {
        // The project exists but is not linked to the epic. Roll it back so the
        // caller can roll back the initiative and leave nothing behind.
        let reason = match link_result {
            Ok(_) => "could not link the backing project to the epic".to_string(),
            Err(e) => format!("could not link the backing project to the epic: {e}"),
        };
        return Err(match delete_project(client, project_id) {
            Ok(()) => reason,
            Err(rollback_err) => {
                format!("{reason} (and could not roll back project {project_id}: {rollback_err})")
            }
        });
    }

    Ok(project)
}

/// An existing project and the epics it hangs from.
struct LinkedProject {
    id: String,
    slug: String,
    name: String,
    summary: Option<String>,
    url: String,
    links: Vec<crate::domain::epic_link::EpicLink>,
}

impl LinkedProject {
    fn label(&self) -> String {
        format!("{} ({})", self.name, self.slug)
    }

    /// The project node `epic create --json` prints under the epic.
    fn node(&self) -> Value {
        serde_json::json!({"id": self.id, "name": self.name, "slugId": self.slug, "url": self.url})
    }
}

/// What a project reference names: a Linear project URL
/// (`…/project/<name>-<slugId>`) is reduced to its slugId.
fn project_key(project_ref: &str) -> String {
    let trimmed = project_ref.trim().trim_end_matches('/');
    match trimmed.split_once("/project/") {
        Some((_, rest)) => {
            let segment = rest.split('/').next().unwrap_or(rest);
            segment
                .rsplit_once('-')
                .map_or(segment, |(_, slug)| slug)
                .to_string()
        }
        None => trimmed.to_string(),
    }
}

/// Resolves a project by slugId, UUID, URL or name (any case) with its epics.
/// An exact slug or id wins; two projects with the same name are ambiguous.
fn find_project_links(
    client: &dyn GraphQLClient,
    project_ref: &str,
) -> Result<LinkedProject, String> {
    use crate::domain::epic_link::EpicLink;
    let key = project_key(project_ref);
    let mut or = vec![
        serde_json::json!({"slugId": {"eq": key}}),
        serde_json::json!({"name": {"eqIgnoreCase": key}}),
    ];
    if crate::domain::ids::looks_like_uuid(&key) {
        or.push(serde_json::json!({"id": {"eq": key}}));
    }
    let data = client.query(
        crate::queries::PROJECT_LINKS_QUERY,
        serde_json::json!({"filter": {"or": or}}),
    )?;
    let nodes = data["projects"]["nodes"]
        .as_array()
        .ok_or("Could not parse projects from response")?;
    let exact = nodes
        .iter()
        .find(|n| n["slugId"].as_str() == Some(&key) || n["id"].as_str() == Some(&key));
    let node = match (exact, nodes.as_slice()) {
        (Some(n), _) => n,
        (None, []) => {
            return Err(format!(
                "Project \"{project_ref}\" not found (by slug, UUID, URL or name)."
            ));
        }
        (None, [one]) => one,
        (None, many) => {
            let slugs: Vec<&str> = many.iter().filter_map(|n| n["slugId"].as_str()).collect();
            return Err(format!(
                "{} projects are named \"{project_ref}\": {}. Use the slug.",
                many.len(),
                slugs.join(", ")
            ));
        }
    };
    let id = node["id"].as_str().ok_or("Project has no id")?.to_string();
    let links = node["initiativeToProjects"]["nodes"]
        .as_array()
        .ok_or("Could not parse the project's epics from response")?
        .iter()
        .map(|l| {
            Ok(EpicLink {
                link_id: l["id"].as_str().ok_or("epic link without id")?.to_string(),
                epic_id: l["initiative"]["id"]
                    .as_str()
                    .ok_or("epic link without epic")?
                    .to_string(),
                epic_slug: l["initiative"]["slugId"].as_str().unwrap_or("").to_string(),
                epic_name: l["initiative"]["name"].as_str().unwrap_or("").to_string(),
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(LinkedProject {
        slug: node["slugId"].as_str().unwrap_or(&id).to_string(),
        name: node["name"].as_str().unwrap_or("").to_string(),
        summary: node["description"].as_str().map(str::to_string),
        url: node["url"].as_str().unwrap_or("").to_string(),
        id,
        links,
    })
}

/// Plans the link for `project`: `target` is the epic id (`None`: not created yet).
fn plan_project_link(
    project: &LinkedProject,
    target: Option<&str>,
    mode: crate::domain::epic_link::LinkMode,
) -> Result<crate::domain::epic_link::LinkPlan, String> {
    use crate::domain::epic_link::{has_shared_marker, plan_link};
    plan_link(
        &project.links,
        target,
        mode,
        has_shared_marker(project.summary.as_deref()),
        &project.label(),
    )
}

/// Checks the marker fits before anything is written (Linear caps the summary).
fn shared_summary(
    project: &LinkedProject,
    plan: &crate::domain::epic_link::LinkPlan,
) -> Result<Option<String>, String> {
    if plan.mark_shared {
        crate::domain::epic_link::summary_with_marker(project.summary.as_deref())
    } else {
        Ok(None)
    }
}

fn link_project(client: &dyn GraphQLClient, epic_id: &str, project_id: &str) -> Result<(), String> {
    let data = client.query(
        crate::queries::INITIATIVE_TO_PROJECT_CREATE_MUTATION,
        serde_json::json!({"input": {"initiativeId": epic_id, "projectId": project_id}}),
    )?;
    if data["initiativeToProjectCreate"]["success"].as_bool() == Some(true) {
        Ok(())
    } else {
        Err("Linear rejected the link between epic and project".into())
    }
}

fn unlink_project(client: &dyn GraphQLClient, link_id: &str) -> Result<(), String> {
    let data = client.query(
        crate::queries::INITIATIVE_TO_PROJECT_DELETE_MUTATION,
        serde_json::json!({"id": link_id}),
    )?;
    if data["initiativeToProjectDelete"]["success"].as_bool() == Some(true) {
        Ok(())
    } else {
        Err("Linear rejected removing the project from the epic".into())
    }
}

/// The writes after the link (removals for --move, marker for --shared). The
/// link is created first, so a failure here never leaves the project in no
/// epic; the error says what was done and what was not.
fn finish_link(
    client: &dyn GraphQLClient,
    project: &LinkedProject,
    plan: &crate::domain::epic_link::LinkPlan,
    summary: Option<String>,
    lines: &mut Vec<String>,
) -> Result<(), String> {
    for old in &plan.remove {
        unlink_project(client, &old.link_id).map_err(|e| {
            format!(
                "{}\nCould not remove project {} from epic {}: {e}. \
                 Retry with `lql epic unlink {} {}`.",
                lines.join("\n"),
                project.label(),
                old.epic_slug,
                old.epic_slug,
                project.slug
            )
        })?;
        lines.push(format!(
            "  removed from epic {} {}",
            old.epic_slug, old.epic_name
        ));
    }
    if let Some(summary) = summary {
        run_project_update(
            client,
            &project.id,
            &serde_json::json!({"description": summary}),
        )
        .map_err(|e| {
            format!(
                "{}\nCould not mark project {} as shared: {e}. \
                     `epic lint` will report it until its summary contains {}.",
                lines.join("\n"),
                project.label(),
                crate::domain::epic_link::SHARED_MARKER
            )
        })?;
        lines.push(format!(
            "  marked {} (in several epics on purpose)",
            crate::domain::epic_link::SHARED_MARKER
        ));
    }
    Ok(())
}

/// `lql epic link`: links an existing project to an epic.
pub(crate) fn link_output(
    client: &dyn GraphQLClient,
    epic_ref: &crate::domain::ids::EpicRef,
    project_ref: &str,
    mode: crate::domain::epic_link::LinkMode,
) -> Result<String, String> {
    let epic = find_epic_by_ref(client, epic_ref)?;
    let epic_id = epic["id"].as_str().ok_or("Epic has no id")?;
    let epic_slug = epic["slugId"].as_str().unwrap_or(epic_id);
    let epic_name = epic["name"].as_str().unwrap_or("");
    let project = find_project_links(client, project_ref)?;
    let plan = plan_project_link(&project, Some(epic_id), mode)?;
    let summary = shared_summary(&project, &plan)?;
    let mut lines = Vec::new();
    if plan.create {
        link_project(client, epic_id, &project.id)?;
        lines.push(format!(
            "✓ project {} linked to epic {epic_slug} {epic_name}",
            project.label()
        ));
    } else {
        lines.push(format!(
            "✓ project {} already in epic {epic_slug} {epic_name}",
            project.label()
        ));
    }
    finish_link(client, &project, &plan, summary, &mut lines)?;
    Ok(lines.join("\n"))
}

/// `lql epic unlink`: takes a project out of an epic.
pub(crate) fn unlink_output(
    client: &dyn GraphQLClient,
    epic_ref: &crate::domain::ids::EpicRef,
    project_ref: &str,
) -> Result<String, String> {
    let epic = find_epic_by_ref(client, epic_ref)?;
    let epic_id = epic["id"].as_str().ok_or("Epic has no id")?;
    let epic_slug = epic["slugId"].as_str().unwrap_or(epic_id);
    let epic_name = epic["name"].as_str().unwrap_or("");
    let project = find_project_links(client, project_ref)?;
    let link = crate::domain::epic_link::plan_unlink(
        &project.links,
        epic_id,
        &project.label(),
        epic_slug,
    )?;
    unlink_project(client, &link.link_id)?;
    let mut out = format!(
        "✓ project {} removed from epic {epic_slug} {epic_name}",
        project.label()
    );
    let left = epic["projects"]["nodes"].as_array().map_or(0, |n| {
        n.iter()
            .filter(|p| p["id"].as_str() != Some(&project.id))
            .count()
    });
    if left == 0 {
        out.push_str(&format!(
            "\n  ⚠ epic {epic_slug} has no project left: `lql epic link {epic_slug} <PROJECT>` gives it one"
        ));
    }
    Ok(out)
}

/// `lql epic create --project`: a new epic over an existing project. Every
/// check runs before the epic is created; if the link fails, the epic is
/// rolled back (the existing project is never touched).
fn create_epic_with_project(
    client: &dyn GraphQLClient,
    title: &str,
    body: Option<&str>,
    project_ref: &str,
    mode: crate::domain::epic_link::LinkMode,
) -> Result<Value, String> {
    let project = find_project_links(client, project_ref)?;
    let plan = plan_project_link(&project, None, mode)?;
    let summary = shared_summary(&project, &plan)?;

    let data = client.query(
        crate::queries::INITIATIVE_CREATE_MUTATION,
        serde_json::json!({"input": build_initiative_input(title, body)}),
    )?;
    if data["initiativeCreate"]["success"].as_bool() != Some(true) {
        return Err("Failed to create epic.".to_string());
    }
    let mut epic = data["initiativeCreate"]["initiative"].clone();
    let epic_id = epic["id"].as_str().ok_or("Epic has no id")?.to_string();
    let epic_slug = epic["slugId"].as_str().unwrap_or(&epic_id).to_string();

    if let Err(err) = link_project(client, &epic_id, &project.id) {
        return Err(match delete_initiative(client, &epic_id) {
            Ok(()) => format!(
                "Linking project {} failed: {err}. Rolled back epic {epic_slug}.",
                project.label()
            ),
            Err(rollback) => format!(
                "Linking project {} failed: {err}. WARNING: could not roll back epic {epic_slug}: {rollback}",
                project.label()
            ),
        });
    }
    let mut lines = vec![format!(
        "✓ {epic_slug} created and linked to project {}",
        project.label()
    )];
    finish_link(client, &project, &plan, summary, &mut lines)?;
    for line in lines.iter().skip(1) {
        eprintln!("{line}");
    }
    epic["projects"] = serde_json::json!({"nodes": [project.node()]});
    Ok(epic)
}

/// Deletes an initiative — used to roll back a partially-created epic.
fn delete_initiative(client: &dyn GraphQLClient, initiative_id: &str) -> Result<(), String> {
    let data = client.query(
        crate::queries::INITIATIVE_DELETE_MUTATION,
        serde_json::json!({ "id": initiative_id }),
    )?;
    if data
        .get("initiativeDelete")
        .and_then(|d| d.get("success"))
        .and_then(|s| s.as_bool())
        .unwrap_or(false)
    {
        Ok(())
    } else {
        Err("initiativeDelete reported failure".to_string())
    }
}

/// Deletes a project — used to roll back a partially-created epic.
fn delete_project(client: &dyn GraphQLClient, project_id: &str) -> Result<(), String> {
    let data = client.query(
        crate::queries::PROJECT_DELETE_MUTATION,
        serde_json::json!({ "id": project_id }),
    )?;
    if data
        .get("projectDelete")
        .and_then(|d| d.get("success"))
        .and_then(|s| s.as_bool())
        .unwrap_or(false)
    {
        Ok(())
    } else {
        Err("projectDelete reported failure".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_linear::{FakeLinear, Fault};

    fn list_opts(json: bool) -> EpicListOpts {
        EpicListOpts {
            team: None,
            limit: None,
            all: true,
            json,
        }
    }

    #[test]
    fn test_epic_lint_reports_problems_and_fails() {
        let fake = FakeLinear::new();
        let (a, pa) = fake.add_epic("Twin");
        let (b, pb) = fake.add_epic("twin");
        fake.add_issue("i", Some(&pa), 1.0);
        fake.add_issue("j", Some(&pb), 1.0);
        let (empty, _) = fake.add_epic("Nothing yet");
        let (out, clean) = lint_output(&fake, &EpicLintOpts { json: false }).unwrap();
        assert!(!clean, "{out}");
        assert!(out.starts_with("✗ 2 problems in 3 epics:"), "{out}");
        assert!(
            out.contains(&format!("duplicate-name    \"Twin\": {a}, {b}")),
            "{out}"
        );
        assert!(
            out.contains(&format!("no-issues         {empty} Nothing yet")),
            "{out}"
        );
        // One request for the epics and one page of issues: not one per epic.
        assert_eq!(fake.calls(), ["initiatives", "issues"]);

        let (json, _) = lint_output(&fake, &EpicLintOpts { json: true }).unwrap();
        let kinds: Vec<String> = json
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap()["kind"].to_string())
            .collect();
        assert_eq!(kinds, ["\"duplicate-name\"", "\"no-issues\""]);
    }

    #[test]
    fn test_epic_lint_clean_workspace_passes() {
        let fake = FakeLinear::new();
        let (_, p) = fake.add_epic("Fine");
        fake.add_issue("i", Some(&p), 1.0);
        let (out, clean) = lint_output(&fake, &EpicLintOpts { json: false }).unwrap();
        assert!(clean);
        assert_eq!(out, "✓ 1 epics, no problems");
    }

    // 28-nov: `epic list --json` said `issues: 0` for all 37 real epics, which
    // do have issues: INITIATIVES_QUERY cannot nest `issues` under `projects`
    // (too complex), so nothing was ever counted.
    #[test]
    fn test_epic_list_json_counts_the_issues_of_each_epic() {
        let fake = FakeLinear::new();
        let (a, pa) = fake.add_epic("A");
        let (b, _) = fake.add_epic("B");
        fake.add_issue("a1", Some(&pa), 1.0);
        fake.add_issue("a2", Some(&pa), 2.0);
        fake.add_issue("loose", None, 3.0);
        let out = list_output(&fake, &list_opts(true)).unwrap();
        let count = |slug: &str| -> u64 {
            out.lines()
                .map(|l| serde_json::from_str::<Value>(l).unwrap())
                .find(|v| v["id"] == slug)
                .unwrap()["issues"]
                .as_u64()
                .unwrap()
        };
        assert_eq!(count(&a), 2, "{out}");
        assert_eq!(count(&b), 0, "{out}");
    }

    // PR #12 regression (TOOL-128), guarded without the network: a slug ref must
    // NOT add the UUID-validated `id` filter, or Linear rejects it with an
    // "Argument Validation Error". Only a real UUID gets the `id` branch.
    #[test]
    fn epic_ref_filter_omits_id_for_slug() {
        let filter = build_epic_ref_filter(&"d9994a56fc60".parse().unwrap());
        let or = filter["or"].as_array().expect("filter has an `or` array");
        assert_eq!(
            or.len(),
            2,
            "a slug ref produces the slugId clause and the one-word-name clause"
        );
        assert!(or[0].get("slugId").is_some());
        assert_eq!(or[1]["name"]["eqIgnoreCase"], "d9994a56fc60");
        assert!(
            or.iter().all(|c| c.get("id").is_none()),
            "no `id` clause may be sent for a non-UUID slug: {filter}"
        );
    }

    #[test]
    fn epic_ref_filter_includes_id_for_uuid() {
        let filter =
            build_epic_ref_filter(&"bac8bf6d-b199-4a74-91a9-657adeac8ab4".parse().unwrap());
        let or = filter["or"].as_array().expect("filter has an `or` array");
        assert_eq!(or.len(), 2, "a UUID ref queries both slugId and id");
        assert!(or.iter().any(|c| c.get("id").is_some()));
    }

    #[test]
    fn epic_ref_filter_extracts_slug_from_url() {
        let filter = build_epic_ref_filter(
            &"https://linear.app/example-org/initiative/pre-locale/title"
                .parse()
                .unwrap(),
        );
        let or = filter["or"].as_array().unwrap();
        assert_eq!(or[0]["slugId"]["eq"], "pre-locale");
        assert!(
            or.iter().all(|c| c.get("id").is_none()),
            "a slug extracted from a URL is not a UUID: {filter}"
        );
    }

    // --- Bug 2: a long body must go to `content`, never the capped `description` ---

    #[test]
    fn build_initiative_input_routes_long_body_to_content() {
        // A body well past the ~255-char `description` cap — the case that
        // crashed `epic create` with "Argument Validation Error".
        let body = "x".repeat(5000);
        let input = build_initiative_input("My epic", Some(&body));
        assert_eq!(input["name"], "My epic");
        assert_eq!(input["content"], serde_json::json!(body));
        assert!(
            input.get("description").is_none(),
            "the long body must not land in the length-capped `description` field"
        );
    }

    #[test]
    fn build_initiative_input_without_body_sets_only_name() {
        let input = build_initiative_input("My epic", None);
        assert_eq!(input["name"], "My epic");
        assert!(input.get("content").is_none());
        assert!(input.get("description").is_none());
    }

    #[test]
    fn build_project_input_routes_long_body_to_content() {
        let body = "y".repeat(5000);
        let team_ids = vec!["team-1".to_string(), "team-2".to_string()];
        let input = build_project_input("My epic", Some(&body), &team_ids);
        assert_eq!(input["name"], "My epic");
        assert_eq!(input["content"], serde_json::json!(body));
        assert_eq!(input["teamIds"], serde_json::json!(team_ids));
        assert!(input.get("description").is_none());
    }

    #[test]
    fn build_project_input_truncates_name_to_linear_limit() {
        // Linear rejects a `ProjectCreateInput.name` over 80 chars — and epic
        // titles routinely run longer.
        let long_title = "X".repeat(200);
        let input = build_project_input(&long_title, None, &[]);
        let name = input["name"].as_str().unwrap();
        assert!(
            name.chars().count() <= 80,
            "project name must fit Linear's 80-char cap, got {}",
            name.chars().count()
        );
        assert!(name.ends_with('…'), "a truncated name should signal it");
    }

    #[test]
    fn build_project_input_keeps_short_name_verbatim() {
        let input = build_project_input("Short epic title", None, &[]);
        assert_eq!(input["name"], "Short epic title");
    }

    #[test]
    fn project_name_truncation_is_char_safe_for_multibyte_titles() {
        // The epic that exposed this bug had a 92-char title full of `—`/`·`.
        let title = "TOK: Setup Lab — inteligencia de configuración en bucle cerrado (audit · measure · optimize)";
        let name = project_name_for(title);
        assert!(name.chars().count() <= 80);
        // Must not panic or split a multi-byte char — round-tripping proves it.
        assert!(name.is_char_boundary(name.len()));
    }

    // --- T01: `epic view` shows the real order, compact ---

    fn view_opts(epic: &str) -> EpicViewOpts {
        EpicViewOpts {
            epic_id: epic.parse().unwrap(),
            body: false,
            relations: false,
            json: false,
        }
    }

    /// Issue rows of the TOON list, in printed order.
    fn listed_keys(out: &str) -> Vec<String> {
        out.lines()
            .filter_map(|l| l.split('"').nth(1))
            .filter(|k| crate::domain::ids::looks_like_issue_key(k))
            .map(str::to_string)
            .collect()
    }

    #[test]
    fn test_epic_view_orders_by_sort_order_not_updated_at() {
        let fake = FakeLinear::new();
        let (epic, p) = fake.add_epic("E");
        // Added (and so updated) in this order; sortOrder says the reverse.
        let a = fake.add_issue("a", Some(&p), 30.0);
        let b = fake.add_issue("b", Some(&p), 10.0);
        let c = fake.add_issue("c", Some(&p), 20.0);
        let out = view_output(&fake, &view_opts(&epic)).unwrap();
        assert_eq!(listed_keys(&out), [b.clone(), c.clone(), a.clone()]);
        // A position column 1..N.
        let row_b = out
            .lines()
            .find(|l| l.contains(&format!("\"{b}\"")))
            .unwrap();
        assert!(row_b.trim_start().starts_with("1,"), "{row_b}");
    }

    #[test]
    fn test_epic_view_hides_body_by_default() {
        let fake = FakeLinear::new();
        let (epic, p) = fake.add_epic("E");
        fake.add_issue("a", Some(&p), 1.0);
        let out = view_output(&fake, &view_opts(&epic)).unwrap();
        assert!(!out.contains("Line 2"), "{out}");
        assert!(out.contains("body: 3 lines (use --body)"), "{out}");
        let list_at = out
            .lines()
            .position(|l| l.contains("]{"))
            .unwrap_or_else(|| panic!("{out}"));
        assert!(list_at < 6, "list must start before line 6:\n{out}");
    }

    #[test]
    fn test_epic_view_body_flag_shows_full_body() {
        let fake = FakeLinear::new();
        let (epic, _) = fake.add_epic("E");
        let mut opts = view_opts(&epic);
        opts.body = true;
        let out = view_output(&fake, &opts).unwrap();
        assert!(
            out.contains("Line 1") && out.contains("Line 2") && out.contains("Line 3"),
            "{out}"
        );
    }

    #[test]
    fn test_epic_view_node_without_sort_order_fails_loud() {
        let fake = FakeLinear::new();
        let (epic, _) = fake.add_epic("E");
        fake.fault(
            "projectOrder",
            Fault::Respond(serde_json::json!({"issues": {
            "nodes": [{"id": "u1", "identifier": "XA-1", "title": "a"}],
            "pageInfo": {"hasNextPage": false, "endCursor": null}}})),
        );
        let err = view_output(&fake, &view_opts(&epic)).unwrap_err();
        assert!(err.contains("sortOrder"), "{err}");
    }

    #[test]
    fn test_project_order_query_paginates() {
        let fake = FakeLinear::new();
        let (epic, p) = fake.add_epic("E");
        for i in 0..5 {
            fake.add_issue("x", Some(&p), f64::from(i));
        }
        fake.adverse(|a| a.page_size = Some(2));
        let out = view_output(&fake, &view_opts(&epic)).unwrap();
        assert_eq!(listed_keys(&out).len(), 5, "{out}");
        assert_eq!(
            fake.calls().iter().filter(|c| *c == "projectOrder").count(),
            3
        );
    }

    #[test]
    fn test_epic_view_json_has_position_and_sort_order() {
        let fake = FakeLinear::new();
        let (epic, p) = fake.add_epic("E");
        fake.add_issue("a", Some(&p), 5.0);
        fake.add_issue("b", Some(&p), -5.0);
        let mut opts = view_opts(&epic);
        opts.json = true;
        let v: Value = serde_json::from_str(&view_output(&fake, &opts).unwrap()).unwrap();
        let issues = &v["projects"]["nodes"][0]["issues"]["nodes"];
        assert_eq!(issues[0]["position"], 1);
        assert_eq!(issues[0]["sort_order"], -5.0);
        assert_eq!(issues[1]["position"], 2);
    }

    #[test]
    fn test_epic_view_fixture_28nov_order() {
        // The real order of 28-nov (anonymized): 8 new issues above the 7 that
        // had been ordered by hand, then the 2 moved in with update --project.
        let f =
            crate::fixtures::Fixture::<crate::fixtures::Anonymized>::load("epic_order_28nov.json");
        let nodes = f.json()["response"]["issues"]["nodes"]
            .as_array()
            .unwrap()
            .clone();
        let fake = FakeLinear::new();
        let (epic, p) = fake.add_epic("E");
        let mut expected = Vec::new();
        for n in &nodes {
            expected.push(fake.add_issue("x", Some(&p), n["sortOrder"].as_f64().unwrap()));
        }
        let out = view_output(&fake, &view_opts(&epic)).unwrap();
        // The fixture is listed in sortOrder already; the view must keep it.
        assert_eq!(listed_keys(&out), expected);
    }

    // --- T03: `epic view --relations` ---

    fn row<'a>(out: &'a str, key: &str) -> &'a str {
        let quoted = format!("\"{key}\"");
        out.lines()
            .find(|l| l.trim_start().split(',').nth(1) == Some(quoted.as_str()))
            .unwrap_or_else(|| panic!("{key} not in:\n{out}"))
    }

    #[test]
    fn test_epic_view_relations_columns() {
        let fake = FakeLinear::new();
        let (epic, p) = fake.add_epic("E");
        let a = fake.add_issue("a", Some(&p), 1.0);
        let b = fake.add_issue("b", Some(&p), 2.0);
        let c = fake.add_issue("c", Some(&p), 3.0);
        fake.add_relation(&a, "blocks", &b);
        fake.add_relation(&c, "blocks", &b);
        let mut opts = view_opts(&epic);
        opts.relations = true;
        let out = view_output(&fake, &opts).unwrap();
        assert!(out.contains("blocked_by,blocks"), "{out}");
        assert!(row(&out, &b).contains(&format!("{a};{c}")), "{out}");
        assert!(row(&out, &a).ends_with(&format!("\"{b}\"")), "{out}");
        let requests = fake
            .calls()
            .iter()
            .filter(|c| *c == "projectOrder" || *c == "projectRelations")
            .count();
        assert!(requests <= 2, "{:?}", fake.calls());
        assert!(!fake.calls().contains(&"tooComplex".to_string()));
    }

    #[test]
    fn test_epic_relations_query_is_root_level_and_bounded() {
        let q = crate::queries::EPIC_RELATIONS_QUERY;
        assert!(!crate::fake_linear::too_complex(q));
        let body = &q[q.find('{').unwrap() + 1..];
        assert!(
            body.trim_start().starts_with("issues("),
            "issues must be the root field"
        );
        for conn in ["relations(", "inverseRelations("] {
            let at = q.find(conn).unwrap();
            assert!(q[at..at + 30].contains("first:"), "{conn} must be bounded");
        }
    }

    #[test]
    fn test_epic_relations_follows_up_truncated_issue() {
        let fake = FakeLinear::new();
        let (epic, p) = fake.add_epic("E");
        let target = fake.add_issue("t", Some(&p), 0.0);
        let mut blockers = Vec::new();
        for i in 0..3 {
            let k = fake.add_issue("b", Some(&p), f64::from(i) - 10.0);
            fake.add_relation(&k, "blocks", &target);
            blockers.push(k);
        }
        fake.adverse(|a| a.relation_page_size = Some(1));
        let mut opts = view_opts(&epic);
        opts.relations = true;
        let out = view_output(&fake, &opts).unwrap();
        let r = row(&out, &target);
        for k in &blockers {
            assert!(r.contains(k.as_str()), "{k} lost: {r}");
        }
        assert!(fake.calls().contains(&"issueRelations".to_string()));
    }

    // --- T04: `epic move` ---

    fn move_opts(epic: &str, args: &[&str]) -> crate::cli::EpicMoveOpts {
        use clap::Parser;
        let mut argv = vec!["lql", "epic", "move", epic];
        argv.extend_from_slice(args);
        match crate::cli::Cli::try_parse_from(argv).unwrap().command {
            crate::cli::Command::Epic(e) => match e.action {
                EpicAction::Move(m) => m,
                _ => unreachable!(),
            },
            _ => unreachable!(),
        }
    }

    fn seeded(n: usize) -> (FakeLinear, String, String, Vec<String>) {
        let fake = FakeLinear::new();
        let (epic, p) = fake.add_epic("E");
        let keys = (0..n)
            .map(|i| fake.add_issue("x", Some(&p), 1000.0 * i as f64))
            .collect();
        (fake, epic, p, keys)
    }

    #[test]
    fn test_epic_move_after_and_idempotent() {
        let (fake, epic, p, k) = seeded(4);
        let opts = move_opts(&epic, &[&k[3], "--after", &k[0]]);
        let out = move_output(&fake, &opts).unwrap();
        assert_eq!(
            fake.order_of(&p),
            [k[0].clone(), k[3].clone(), k[1].clone(), k[2].clone()]
        );
        assert!(
            out.contains(&format!(
                "{} moved: project \"E\": position 2/4 (after {}; before {})",
                k[3], k[0], k[1]
            )),
            "{out}"
        );
        let before = fake.mutation_count();
        let again = move_output(&fake, &opts).unwrap();
        assert!(again.contains("already in place"), "{again}");
        assert_eq!(
            fake.mutation_count(),
            before,
            "a repeated move sends no mutation"
        );
    }

    #[test]
    fn test_epic_move_anchor_not_in_epic_mutates_nothing() {
        let (fake, epic, _, k) = seeded(2);
        let outsider = fake.add_issue("outside", None, 0.0);
        let err =
            move_output(&fake, &move_opts(&epic, &[&k[0], "--after", &outsider])).unwrap_err();
        assert!(
            err.contains("not in project") && err.contains("\"E\""),
            "{err}"
        );
        assert_eq!(fake.mutation_count(), 0);
        let err = move_output(&fake, &move_opts(&epic, &[&outsider, "--first"])).unwrap_err();
        assert!(err.contains("lql epic add"), "{err}");
    }

    #[test]
    fn test_epic_move_output_reads_back() {
        // Linear stores another value than requested: the output must show
        // where the issue really is, not where the plan put it.
        let (fake, epic, p, k) = seeded(3);
        // Plan: first (-1000). Stored: -1000 + 1500 = 500, between k0 and k1.
        fake.adverse(|a| a.store_sort_order_offset = Some(1500.0));
        let out = move_output(&fake, &move_opts(&epic, &[&k[2], "--first"])).unwrap();
        assert_eq!(fake.order_of(&p)[1], k[2]);
        assert!(
            out.contains("position 2/3"),
            "neither the plan (1) nor the old place (3): {out}"
        );
    }

    #[test]
    fn test_epic_move_requires_exactly_one_position() {
        use clap::Parser;
        assert!(crate::cli::Cli::try_parse_from(["lql", "epic", "move", "E", "XA-1"]).is_err());
        assert!(
            crate::cli::Cli::try_parse_from([
                "lql", "epic", "move", "E", "XA-1", "--first", "--last"
            ])
            .is_err()
        );
        assert!(
            crate::cli::Cli::try_parse_from(["lql", "epic", "move", "E", "nope", "--first"])
                .is_err()
        );
    }

    // --- T06: `epic check` ---

    /// The 28-nov epic with its real blocking relations (anonymized).
    fn fixture_epic() -> (
        FakeLinear,
        String,
        String,
        std::collections::HashMap<String, String>,
    ) {
        let f =
            crate::fixtures::Fixture::<crate::fixtures::Anonymized>::load("epic_order_28nov.json");
        let nodes = f.json()["response"]["issues"]["nodes"]
            .as_array()
            .unwrap()
            .clone();
        let fake = FakeLinear::new();
        let (epic, p) = fake.add_epic("E");
        let mut map = std::collections::HashMap::new();
        for n in &nodes {
            let key = fake.add_issue("x", Some(&p), n["sortOrder"].as_f64().unwrap());
            map.insert(n["identifier"].as_str().unwrap().to_string(), key);
        }
        for n in &nodes {
            for r in n["relations"]["nodes"].as_array().unwrap() {
                let other = r["relatedIssue"]["identifier"]
                    .as_str()
                    .unwrap()
                    .to_string();
                if !map.contains_key(&other) {
                    let k = fake.add_issue("outside", None, 0.0);
                    map.insert(other.clone(), k);
                }
                fake.add_relation(
                    &map[n["identifier"].as_str().unwrap()],
                    r["type"].as_str().unwrap(),
                    &map[&other],
                );
            }
        }
        (fake, epic, p, map)
    }

    #[test]
    fn test_epic_check_accepts_the_epic_name_any_case() {
        let (fake, _, _, _) = fixture_epic();
        let (slug, _) = fake.add_epic("Fuente única y calendarios");
        for name in ["Fuente única y calendarios", "fuente ÚNICA y calendarios"] {
            let (out, _) = check_output(&fake, &name.parse().unwrap()).unwrap();
            assert!(
                out.contains("consistent") || out.contains("blocks"),
                "{out}"
            );
        }
        // Like Linear (checked live): case folds, accents do not.
        let err = check_output(&fake, &"Fuente unica y calendarios".parse().unwrap()).unwrap_err();
        assert!(err.contains("not found"), "{err}");
        let by_name = view_output(&fake, &view_opts("Fuente única y calendarios")).unwrap();
        assert_eq!(by_name, view_output(&fake, &view_opts(&slug)).unwrap());
    }

    #[test]
    fn test_epic_name_shared_by_two_epics_is_ambiguous() {
        let fake = FakeLinear::new();
        let (a, _) = fake.add_epic("Twin");
        let (b, _) = fake.add_epic("Twin");
        let err = check_output(&fake, &"Twin".parse().unwrap()).unwrap_err();
        assert!(
            err.contains(&a) && err.contains(&b) && err.contains("slug"),
            "{err}"
        );
        // The slug still picks exactly one.
        assert!(check_output(&fake, &a.parse().unwrap()).is_ok());
    }

    #[test]
    fn test_unknown_epic_name_is_not_found() {
        let fake = FakeLinear::new();
        let err = check_output(&fake, &"No such epic".parse().unwrap()).unwrap_err();
        assert!(err.contains("not found"), "{err}");
    }

    // AX-17: on 28-nov four issues sat above an issue that blocks them (three
    // above one blocker, one of them also above a second blocker).
    #[test]
    fn test_epic_check_fixture_28nov_four_violations() {
        let (fake, epic, _, _) = fixture_epic();
        let (out, consistent) = check_output(&fake, &epic.parse().unwrap()).unwrap();
        assert!(!consistent);
        assert_eq!(
            out.lines()
                .filter(|l| l.contains("which blocks it"))
                .count(),
            4,
            "{out}"
        );
        // Applying the printed fix makes the epic consistent.
        for cmd in out
            .lines()
            .filter(|l| l.trim_start().starts_with("lql epic move"))
        {
            let args: Vec<&str> = cmd.split_whitespace().skip(4).collect();
            move_output(&fake, &move_opts(&epic, &args)).unwrap();
        }
        let (out, consistent) = check_output(&fake, &epic.parse().unwrap()).unwrap();
        assert!(consistent, "{out}");
    }

    #[test]
    fn test_epic_view_relations_shows_violations_without_extra_requests() {
        let (fake, epic, _, _) = fixture_epic();
        let mut opts = view_opts(&epic);
        opts.relations = true;
        let out = view_output(&fake, &opts).unwrap();
        assert_eq!(
            out.lines()
                .filter(|l| l.contains("which blocks it"))
                .count(),
            4,
            "{out}"
        );
        let requests = fake
            .calls()
            .iter()
            .filter(|c| *c == "projectOrder" || *c == "projectRelations")
            .count();
        assert_eq!(requests, 2);
    }

    #[test]
    fn test_order_warnings_after_placing() {
        let fake = FakeLinear::new();
        let (_, p) = fake.add_epic("E");
        let blocker = fake.add_issue("blocker", Some(&p), 0.0);
        let blocked = fake.add_issue("blocked", Some(&p), -10.0);
        fake.add_relation(&blocker, "blocks", &blocked);
        let project = crate::domain::ids::ProjectRef {
            id: crate::domain::ids::ProjectId::from_linear(p.clone()),
            name: "E".into(),
        };
        let w = order_warnings(&fake, &project, &[blocked.parse().unwrap()], Some("E")).unwrap();
        assert!(w[0].contains("lql epic move E "), "{w:?}");
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(w[0].contains(&format!("--after {blocker}")), "{w:?}");
    }

    // --- Bug 3: `epic create` is atomic; a partial failure leaves no orphan ---

    #[test]
    fn create_epic_happy_path_attaches_backing_project() {
        let client = FakeLinear::new();
        let epic = create_epic(&client, "My epic", None, &["team-xa".to_string()]).unwrap();
        let state = client.state.borrow();
        assert_eq!(epic["slugId"], state.initiatives[0].slug.as_str());
        assert_eq!(
            epic["projects"]["nodes"][0]["id"],
            state.projects[0].id.as_str()
        );
        assert_eq!(
            state.initiatives[0].projects,
            vec![state.projects[0].id.clone()]
        );
        assert_eq!(
            client.calls(),
            [
                "initiativeCreate",
                "projectCreate",
                "initiativeToProjectCreate"
            ]
        );
    }

    #[test]
    fn create_epic_rolls_back_initiative_when_project_create_fails() {
        let client = FakeLinear::new();
        client.fault("projectCreate", Fault::Reject);
        let err = create_epic(&client, "My epic", None, &["team-xa".to_string()]).unwrap_err();
        assert!(
            err.contains("Rolled back"),
            "error should report rollback: {err}"
        );
        assert!(
            client.calls().contains(&"initiativeDelete".to_string()),
            "a failed project create must roll back the orphan initiative: {:?}",
            client.calls()
        );
        assert!(
            client.state.borrow().initiatives.is_empty(),
            "no orphan initiative left"
        );
    }

    #[test]
    fn create_epic_rolls_back_both_when_link_fails() {
        let client = FakeLinear::new();
        client.fault("initiativeToProjectCreate", Fault::Reject);
        let err = create_epic(&client, "My epic", None, &["team-xa".to_string()]).unwrap_err();
        assert!(
            err.contains("Rolled back"),
            "error should report rollback: {err}"
        );
        let calls = client.calls();
        assert!(
            calls.contains(&"projectDelete".to_string()),
            "a failed link must roll back the project: {calls:?}"
        );
        assert!(
            calls.contains(&"initiativeDelete".to_string()),
            "a failed link must roll back the initiative: {calls:?}"
        );
        let state = client.state.borrow();
        assert!(
            state.initiatives.is_empty() && state.projects.is_empty(),
            "nothing left behind"
        );
    }

    // ===================================================================
    // `lql epic update` — acceptance tests from
    // docs/epic-update-contract.md.
    // ===================================================================

    #[test]
    fn test_epic_update_partial_failure_says_what_was_applied() {
        let fake = FakeLinear::new();
        let (epic, _) = fake.add_epic("E");
        fake.fault(
            "projectUpdate",
            Fault::Error("Linear API server error (500)".into()),
        );
        let mut opts = empty_update_opts(&epic);
        opts.status = Some(crate::domain::status::EpicStatus::Completed);
        let err = update_output(&fake, &opts).unwrap_err();
        assert!(
            err.contains("updated (status), but its backing project was not"),
            "{err}"
        );
        assert_eq!(fake.state.borrow().initiatives[0].status, "Completed");
    }

    #[test]
    fn test_epic_move_partial_failure_reports_progress() {
        let (fake, epic, _, k) = seeded(4);
        fake.adverse(|a| a.fail_mutations_after = Some(1));
        let err = move_output(&fake, &move_opts(&epic, &[&k[2], &k[3], "--first"])).unwrap_err();
        assert!(err.contains("1/2 moves already applied"), "{err}");
    }

    #[test]
    fn test_epic_update_status_sets_both_levels() {
        let fake = FakeLinear::new();
        let (epic, p) = fake.add_epic("E");
        let mut opts = empty_update_opts(&epic);
        opts.status = Some(crate::domain::status::EpicStatus::Canceled);
        let out = update_output(&fake, &opts).unwrap();
        let s = fake.state.borrow();
        assert_eq!(s.initiatives[0].status, "Canceled");
        assert_eq!(
            s.projects.iter().find(|x| x.id == p).unwrap().status_type,
            "canceled"
        );
        assert!(
            out.contains("status: epic Canceled | project canceled"),
            "{out}"
        );
    }

    fn empty_update_opts(epic_id: &str) -> EpicUpdateOpts {
        EpicUpdateOpts {
            epic_id: epic_id.parse().unwrap(),
            title: None,
            description: None,
            description_file: None,
            summary: None,
            target_date: None,
            status: None,
            json: false,
        }
    }

    #[test]
    fn epic_update_requires_at_least_one_flag() {
        let opts = empty_update_opts("pre-locale");
        let err = build_epic_update_inputs(&opts).unwrap_err();
        assert!(
            err.contains("No update fields provided"),
            "should require at least one flag, got: {err}"
        );
    }

    #[test]
    fn epic_update_rejects_description_and_description_file_together() {
        let opts = EpicUpdateOpts {
            description: Some("inline".to_string()),
            description_file: Some("/tmp/plan.md".to_string()),
            ..empty_update_opts("pre-locale")
        };
        let err = build_epic_update_inputs(&opts).unwrap_err();
        assert!(
            err.contains("mutually exclusive"),
            "should reject both body sources, got: {err}"
        );
    }

    #[test]
    fn epic_update_routes_long_body_to_content_not_description() {
        // A body well past Linear's ~255-char `description` cap. The same
        // failure mode as `epic create`: writing it to `description` triggers
        // "Argument Validation Error".
        let body = "z".repeat(5000);
        let opts = EpicUpdateOpts {
            description: Some(body.clone()),
            ..empty_update_opts("pre-locale")
        };
        let inputs = build_epic_update_inputs(&opts).unwrap();
        assert_eq!(inputs.initiative["content"], serde_json::json!(body));
        assert!(inputs.initiative.get("description").is_none());
        assert_eq!(inputs.project["content"], serde_json::json!(body));
        assert!(inputs.project.get("description").is_none());
        assert_eq!(inputs.fields, vec!["content"]);
    }

    #[test]
    fn epic_update_title_applies_to_initiative_and_truncated_project_name() {
        // Linear caps `ProjectCreateInput.name` / `ProjectUpdateInput.name`
        // at 80 chars. Epic titles routinely run longer, so the backing
        // project name must be truncated while the initiative keeps the
        // full title.
        let long_title = "X".repeat(200);
        let opts = EpicUpdateOpts {
            title: Some(long_title.clone()),
            ..empty_update_opts("pre-locale")
        };
        let inputs = build_epic_update_inputs(&opts).unwrap();
        assert_eq!(inputs.initiative["name"], serde_json::json!(long_title));
        let project_name = inputs.project["name"].as_str().unwrap();
        assert!(
            project_name.chars().count() <= 80,
            "backing project name must fit Linear's 80-char cap"
        );
        assert!(project_name.ends_with('…'));
    }

    #[test]
    fn epic_update_summary_targets_short_description_field() {
        let opts = EpicUpdateOpts {
            summary: Some("Short summary".to_string()),
            ..empty_update_opts("pre-locale")
        };
        let inputs = build_epic_update_inputs(&opts).unwrap();
        assert_eq!(inputs.initiative["description"], "Short summary");
        assert_eq!(inputs.project["description"], "Short summary");
        // Long-body `content` must NOT be touched by --summary.
        assert!(inputs.initiative.get("content").is_none());
    }

    #[test]
    fn epic_update_target_date_must_be_iso() {
        let opts = EpicUpdateOpts {
            target_date: Some("tomorrow".to_string()),
            ..empty_update_opts("pre-locale")
        };
        let err = build_epic_update_inputs(&opts).unwrap_err();
        assert!(
            err.contains("YYYY-MM-DD"),
            "should reject non-ISO date, got: {err}"
        );
    }

    #[test]
    fn epic_update_target_date_accepts_iso() {
        let opts = EpicUpdateOpts {
            target_date: Some("2026-06-15".to_string()),
            ..empty_update_opts("pre-locale")
        };
        let inputs = build_epic_update_inputs(&opts).unwrap();
        assert_eq!(inputs.initiative["targetDate"], "2026-06-15");
        assert_eq!(inputs.project["targetDate"], "2026-06-15");
    }

    #[test]
    fn require_backing_project_id_zero_projects_returns_hint() {
        let epic = serde_json::json!({"projects": {"nodes": []}});
        let err = require_backing_project_id(&epic, "pre-locale").unwrap_err();
        assert!(
            err.contains("lql epic add"),
            "0-project case must point users to `lql epic add`, got: {err}"
        );
    }

    #[test]
    fn require_backing_project_id_multiple_projects_fails_loud() {
        let epic = serde_json::json!({
            "projects": {"nodes": [
                {"id": "p-1"},
                {"id": "p-2"},
            ]}
        });
        let err = require_backing_project_id(&epic, "pre-locale").unwrap_err();
        assert!(
            err.contains("2 backing projects"),
            ">1 project must fail loud, got: {err}"
        );
    }

    #[test]
    fn require_backing_project_id_single_project_returns_id() {
        let epic = serde_json::json!({
            "projects": {"nodes": [{"id": "project-uuid"}]}
        });
        let id = require_backing_project_id(&epic, "pre-locale").unwrap();
        assert_eq!(id, "project-uuid");
    }

    // ===================================================================
    // `epic link` / `epic unlink` / `epic create --project`
    // (before these, reusing a project needed three `lql raw` mutations).
    // ===================================================================

    use crate::domain::epic_link::LinkMode;

    fn epic_ref(s: &str) -> crate::domain::ids::EpicRef {
        s.parse().unwrap()
    }

    fn projects_of(fake: &FakeLinear, epic_slug: &str) -> Vec<String> {
        let s = fake.state.borrow();
        s.initiatives
            .iter()
            .find(|i| i.slug == epic_slug)
            .unwrap()
            .projects
            .clone()
    }

    fn slug_of_project(fake: &FakeLinear, id: &str) -> String {
        let s = fake.state.borrow();
        s.projects.iter().find(|p| p.id == id).unwrap().slug.clone()
    }

    /// An epic with no project, as `initiativeCreate` leaves it.
    fn bare_epic(fake: &FakeLinear, name: &str) -> String {
        let (slug, project) = fake.add_epic(name);
        let mut s = fake.state.borrow_mut();
        s.initiatives
            .iter_mut()
            .for_each(|i| i.projects.retain(|p| p != &project));
        s.projects.retain(|p| p.id != project);
        slug
    }

    #[test]
    fn test_link_free_project() {
        let fake = FakeLinear::new();
        let epic = bare_epic(&fake, "CRM exit");
        let project = fake.add_project("CRM exit");
        let out = link_output(&fake, &epic_ref(&epic), "crm exit", LinkMode::Exclusive).unwrap();
        assert_eq!(projects_of(&fake, &epic), [project]);
        assert!(out.starts_with("✓ project CRM exit"), "{out}");
        assert!(out.contains(&format!("linked to epic {epic}")), "{out}");
        assert_eq!(
            fake.calls(),
            [
                "initiativeByRef",
                "projectLinks",
                "initiativeToProjectCreate"
            ]
        );
    }

    #[test]
    fn test_link_refuses_a_project_of_another_epic_and_changes_nothing() {
        let fake = FakeLinear::new();
        let (old, project) = fake.add_epic("Old plan");
        let new = bare_epic(&fake, "New plan");
        let slug = slug_of_project(&fake, &project);
        let err = link_output(&fake, &epic_ref(&new), &slug, LinkMode::Exclusive).unwrap_err();
        assert!(err.contains(&format!("{old} (Old plan)")), "{err}");
        assert!(err.contains("--move"), "{err}");
        assert_eq!(fake.mutation_count(), 0);
        assert_eq!(projects_of(&fake, &old), [project]);
    }

    #[test]
    fn test_link_move_links_first_then_unlinks_the_old_epic() {
        let fake = FakeLinear::new();
        let (old, project) = fake.add_epic("Old plan");
        let new = bare_epic(&fake, "New plan");
        let url = format!(
            "https://linear.app/ws/project/old-plan-{}",
            slug_of_project(&fake, &project)
        );
        let out = link_output(&fake, &epic_ref(&new), &url, LinkMode::Move).unwrap();
        assert_eq!(projects_of(&fake, &new), [project]);
        assert!(projects_of(&fake, &old).is_empty());
        assert!(out.contains(&format!("removed from epic {old}")), "{out}");
        let calls = fake.calls();
        let create = calls.iter().position(|c| c == "initiativeToProjectCreate");
        let delete = calls.iter().position(|c| c == "initiativeToProjectDelete");
        assert!(create < delete && delete.is_some(), "{calls:?}");
    }

    #[test]
    fn test_link_shared_keeps_both_marks_the_project_and_lint_accepts_it() {
        let fake = FakeLinear::new();
        let (old, project) = fake.add_epic("Old plan");
        let new = bare_epic(&fake, "New plan");
        fake.add_issue("i", Some(&project), 1.0);
        let slug = slug_of_project(&fake, &project);
        link_output(&fake, &epic_ref(&new), &slug, LinkMode::Shared).unwrap();
        assert_eq!(projects_of(&fake, &old), std::slice::from_ref(&project));
        assert_eq!(projects_of(&fake, &new), std::slice::from_ref(&project));
        let summary = fake.state.borrow().projects[0].description.clone();
        assert_eq!(summary.as_deref(), Some("[shared-epic]"));
        let (out, clean) = lint_output(&fake, &EpicLintOpts { json: false }).unwrap();
        assert!(clean, "{out}");
    }

    #[test]
    fn test_lint_reports_a_project_linked_to_two_epics() {
        let fake = FakeLinear::new();
        let (old, project) = fake.add_epic("Old plan");
        let new = bare_epic(&fake, "New plan");
        fake.add_issue("i", Some(&project), 1.0);
        fake.state
            .borrow_mut()
            .initiatives
            .iter_mut()
            .for_each(|i| {
                if i.slug == new {
                    i.projects.push(project.clone());
                }
            });
        let (out, clean) = lint_output(&fake, &EpicLintOpts { json: false }).unwrap();
        assert!(!clean);
        let slug = slug_of_project(&fake, &project);
        let (a, b) = if old < new {
            (&old, &new)
        } else {
            (&new, &old)
        };
        assert!(
            out.contains(&format!(
                "shared-project    {slug} Old plan: epics {a}, {b}"
            )),
            "{out}"
        );
    }

    #[test]
    fn test_link_already_linked_writes_nothing() {
        let fake = FakeLinear::new();
        let (epic, project) = fake.add_epic("Plan");
        let slug = slug_of_project(&fake, &project);
        let out = link_output(&fake, &epic_ref(&epic), &slug, LinkMode::Exclusive).unwrap();
        assert!(out.contains("already in epic"), "{out}");
        assert_eq!(fake.mutation_count(), 0);
    }

    #[test]
    fn test_link_ambiguous_project_name_lists_the_slugs() {
        let fake = FakeLinear::new();
        let epic = bare_epic(&fake, "Plan");
        let a = fake.add_project("Twin");
        let b = fake.add_project("twin");
        let err = link_output(&fake, &epic_ref(&epic), "Twin", LinkMode::Exclusive).unwrap_err();
        assert!(err.contains(&slug_of_project(&fake, &a)), "{err}");
        assert!(err.contains(&slug_of_project(&fake, &b)), "{err}");
        assert_eq!(fake.mutation_count(), 0);
        let err = link_output(&fake, &epic_ref(&epic), "Nope", LinkMode::Exclusive).unwrap_err();
        assert!(err.contains("not found"), "{err}");
    }

    #[test]
    fn test_unlink_removes_the_link_and_keeps_the_project() {
        let fake = FakeLinear::new();
        let (epic, project) = fake.add_epic("Plan");
        let slug = slug_of_project(&fake, &project);
        let out = unlink_output(&fake, &epic_ref(&epic), &slug).unwrap();
        assert!(projects_of(&fake, &epic).is_empty());
        assert_eq!(fake.state.borrow().projects.len(), 1);
        assert!(out.contains(&format!("removed from epic {epic}")), "{out}");
        assert!(out.contains("no project left"), "{out}");
        // Unlinking again: not in that epic, nothing written.
        let before = fake.mutation_count();
        let err = unlink_output(&fake, &epic_ref(&epic), &slug).unwrap_err();
        assert!(err.contains("in no epic"), "{err}");
        assert_eq!(fake.mutation_count(), before);
    }

    #[test]
    fn test_create_with_existing_project_creates_no_project() {
        let fake = FakeLinear::new();
        let project = fake.add_project("CRM exit");
        let epic =
            create_epic_with_project(&fake, "CRM exit", None, "CRM exit", LinkMode::Exclusive)
                .unwrap();
        let s = fake.state.borrow();
        assert_eq!(s.projects.len(), 1, "no duplicate project");
        assert_eq!(s.initiatives[0].projects, std::slice::from_ref(&project));
        assert_eq!(epic["projects"]["nodes"][0]["id"], project.as_str());
        assert!(!fake.calls().contains(&"projectCreate".to_string()));
    }

    #[test]
    fn test_create_with_project_of_another_epic_fails_before_creating() {
        let fake = FakeLinear::new();
        let (old, project) = fake.add_epic("Old plan");
        let slug = slug_of_project(&fake, &project);
        let err =
            create_epic_with_project(&fake, "New", None, &slug, LinkMode::Exclusive).unwrap_err();
        assert!(err.contains(&old) && err.contains("--move"), "{err}");
        assert_eq!(fake.mutation_count(), 0);
        assert_eq!(fake.state.borrow().initiatives.len(), 1);

        let epic = create_epic_with_project(&fake, "New", None, &slug, LinkMode::Move).unwrap();
        let new = epic["slugId"].as_str().unwrap().to_string();
        assert_eq!(projects_of(&fake, &new), [project]);
        assert!(projects_of(&fake, &old).is_empty());
    }

    #[test]
    fn test_create_with_project_rolls_back_the_epic_when_link_fails() {
        let fake = FakeLinear::new();
        fake.add_project("P");
        fake.fault("initiativeToProjectCreate", Fault::Reject);
        let err =
            create_epic_with_project(&fake, "New", None, "P", LinkMode::Exclusive).unwrap_err();
        assert!(err.contains("Rolled back"), "{err}");
        let s = fake.state.borrow();
        assert!(s.initiatives.is_empty());
        assert_eq!(s.projects.len(), 1, "the existing project is never deleted");
    }
}
