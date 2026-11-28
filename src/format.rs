use chrono::{NaiveDate, Utc};
use serde_json::Value;
use std::collections::HashMap;

/// Formatea una issue en formato compacto: ID [State] labels — Title (age, due)
#[allow(dead_code)]
pub fn format_issue_compact(issue: &Value) -> String {
    let id = issue
        .get("identifier")
        .and_then(|v| v.as_str())
        .unwrap_or("???");
    let title = issue
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("(no title)");
    let state_name = issue
        .get("state")
        .and_then(|s| s.get("name"))
        .and_then(|n| n.as_str())
        .unwrap_or("Unknown");

    let labels = extract_labels(issue);
    let label_str = if labels.is_empty() {
        String::new()
    } else {
        format!(" {}", labels.join(","))
    };

    let age = format_age(issue);
    let due = format_due(issue);
    let meta = build_meta(&age, &due);

    format!("{id} [{state_name}]{label_str} \u{2014} {title}{meta}")
}

/// Formatea una issue como JSONL
pub fn format_issue_json(issue: &Value) -> String {
    let id = issue
        .get("identifier")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let title = issue.get("title").and_then(|v| v.as_str()).unwrap_or("");
    let state_type = issue
        .get("state")
        .and_then(|s| s.get("type"))
        .and_then(|t| t.as_str())
        .unwrap_or("");
    let labels = extract_labels(issue);
    let project = issue
        .get("project")
        .and_then(|p| p.get("name"))
        .and_then(|n| n.as_str());
    let priority = issue.get("priority").and_then(|p| p.as_u64()).unwrap_or(0);
    let due_date = issue.get("dueDate").and_then(|d| d.as_str());
    let age_days = calculate_age_days(issue);
    let overdue = is_overdue(issue);

    let mut obj = serde_json::json!({
        "id": id,
        "state": state_type,
        "labels": labels,
        "title": title,
        "age_days": age_days,
        "priority": priority,
    });

    if let Some(p) = project {
        obj["project"] = serde_json::json!(p);
    }
    if let Some(d) = due_date {
        obj["due"] = serde_json::json!(d);
    }
    obj["overdue"] = serde_json::json!(overdue);

    serde_json::to_string(&obj).unwrap_or_default()
}

/// Footer: ── N issues (X backlog, Y todo, Z in-progress)
pub fn format_footer(issues: &[Value], total: Option<u64>, limit: u32) -> String {
    let count = issues.len();
    let mut state_counts: HashMap<String, usize> = HashMap::new();
    for issue in issues {
        let state = issue
            .get("state")
            .and_then(|s| s.get("name"))
            .and_then(|n| n.as_str())
            .unwrap_or("unknown")
            .to_string();
        *state_counts.entry(state).or_insert(0) += 1;
    }

    let mut parts: Vec<String> = Vec::new();
    // Ordenar por count descendente
    let mut counts: Vec<(String, usize)> = state_counts.into_iter().collect();
    counts.sort_by_key(|b| std::cmp::Reverse(b.1));
    for (state, n) in &counts {
        let state_lower = state.to_lowercase().replace(' ', "-");
        parts.push(format!("{n} {state_lower}"));
    }

    let breakdown = if parts.is_empty() {
        String::new()
    } else {
        format!(" ({})", parts.join(", "))
    };

    if let Some(total) = total
        && total > count as u64
    {
        return format!(
            "\u{2500}\u{2500} showing {count} of {total} issues{breakdown} (use --all or --limit N for more)"
        );
    }

    // Si el count == limit, puede haber más
    if count as u32 == limit && limit > 0 {
        return format!(
            "\u{2500}\u{2500} {count} issues{breakdown} (may have more, use --all or --limit N)"
        );
    }

    format!("\u{2500}\u{2500} {count} issues{breakdown}")
}

/// Formato create: ✓ ID created [State] labels — Title
pub fn format_created(issue: &Value) -> String {
    let id = issue
        .get("identifier")
        .and_then(|v| v.as_str())
        .unwrap_or("???");
    let title = issue
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("(no title)");
    let state_name = issue
        .get("state")
        .and_then(|s| s.get("name"))
        .and_then(|n| n.as_str())
        .unwrap_or("Todo");
    let url = issue.get("url").and_then(|v| v.as_str()).unwrap_or("");

    let labels = extract_labels(issue);
    let label_str = if labels.is_empty() {
        String::new()
    } else {
        format!(" {}", labels.join(","))
    };

    format!("✓ {id} created [{state_name}]{label_str} \u{2014} {title}\n  {url}")
}

/// Formato view: detalle completo
/// `edges` are the issue's relations, already parsed (and validated) by the caller.
pub fn format_view(issue: &Value, edges: &[crate::domain::relations::Edge]) -> String {
    let id = issue
        .get("identifier")
        .and_then(|v| v.as_str())
        .unwrap_or("???");
    let title = issue
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("(no title)");
    let state_name = issue
        .get("state")
        .and_then(|s| s.get("name"))
        .and_then(|n| n.as_str())
        .unwrap_or("Unknown");
    let priority = issue.get("priority").and_then(|p| p.as_u64()).unwrap_or(0);
    let priority_str = match priority {
        1 => "P1",
        2 => "P2",
        3 => "P3",
        4 => "P4",
        _ => "P0",
    };

    let labels = extract_labels(issue);
    let label_str = if labels.is_empty() {
        String::new()
    } else {
        format!(" {}", labels.join(","))
    };

    let team = issue
        .get("team")
        .and_then(|t| t.get("key"))
        .and_then(|k| k.as_str())
        .unwrap_or("?");
    let project = issue
        .get("project")
        .and_then(|p| p.get("name"))
        .and_then(|n| n.as_str())
        .unwrap_or("(none)");

    let due = format_due(issue);

    let mut lines = Vec::new();
    lines.push(format!(
        "{id} [{state_name}] {priority_str}{label_str} \u{2014} {title}"
    ));

    let mut meta_parts = vec![format!("Team: {team}"), format!("Project: {project}")];
    if let Some(created) = extract_date(issue, "createdAt") {
        meta_parts.push(format!("Created: {created}"));
    }
    if let Some(started) = extract_date(issue, "startedAt") {
        meta_parts.push(format!("Started: {started}"));
    }
    if let Some(completed) = extract_date(issue, "completedAt") {
        meta_parts.push(format!("Completed: {completed}"));
    }
    if let Some(updated) = extract_date(issue, "updatedAt") {
        meta_parts.push(format!("Updated: {updated}"));
    }
    if !due.is_empty() {
        meta_parts.push(format!("Due: {due}"));
    }
    lines.push(format!("  {}", meta_parts.join(" | ")));

    // Descripción
    if let Some(desc) = issue.get("description").and_then(|d| d.as_str())
        && !desc.is_empty()
    {
        lines.push("  \u{2500}\u{2500}\u{2500}\u{2500}\u{2500}".to_string());
        for line in desc.lines() {
            lines.push(format!("  {line}"));
        }
        lines.push("  \u{2500}\u{2500}\u{2500}\u{2500}\u{2500}".to_string());
    }

    // Relations, both directions, grouped by meaning (M6).
    {
        let groups = crate::domain::relations::grouped(edges);
        if !groups.is_empty() {
            let parts: Vec<String> = groups
                .iter()
                .map(|(m, keys)| {
                    let ks: Vec<String> = keys.iter().map(ToString::to_string).collect();
                    format!("{}: {}", m.label(), ks.join(", "))
                })
                .collect();
            lines.push(format!("  {}", parts.join(" | ")));
        }
    }

    // Comments count
    let comments_count = issue
        .get("comments")
        .and_then(|c| c.get("nodes"))
        .and_then(|n| n.as_array())
        .map(|a| a.len())
        .unwrap_or(0);
    if comments_count > 0 {
        lines.push(format!("  Comments: {comments_count}"));
    }

    lines.join("\n")
}

/// Formatea los comentarios de una issue
pub fn format_comments(issue: &Value) -> String {
    let comments = issue
        .get("comments")
        .and_then(|c| c.get("nodes"))
        .and_then(|n| n.as_array());

    let Some(comments) = comments else {
        return "No comments.".to_string();
    };

    if comments.is_empty() {
        return "No comments.".to_string();
    }

    let mut lines = Vec::new();
    for (i, comment) in comments.iter().enumerate() {
        let author = comment
            .get("user")
            .and_then(|u| u.get("name"))
            .and_then(|n| n.as_str())
            .unwrap_or("Unknown");
        let created = comment
            .get("createdAt")
            .and_then(|c| c.as_str())
            .unwrap_or("");
        let body = comment.get("body").and_then(|b| b.as_str()).unwrap_or("");
        let id = comment.get("id").and_then(|v| v.as_str()).unwrap_or("");

        if i > 0 {
            lines.push("\u{2500}\u{2500}\u{2500}".to_string());
        }
        // The id is shown so `lql comment delete <id>` is usable without dropping
        // to raw GraphQL / --json.
        if id.is_empty() {
            lines.push(format!("{author} ({created}):"));
        } else {
            lines.push(format!("{author} ({created}) [{id}]:"));
        }
        lines.push(body.to_string());
    }

    lines.join("\n")
}

/// Convierte una issue del API a un objeto plano para TOON (campos uniformes, sin nesting)
pub fn format_issue_toon_obj(issue: &Value) -> Value {
    let id = issue
        .get("identifier")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let state = issue
        .get("state")
        .and_then(|s| s.get("name"))
        .and_then(|n| n.as_str())
        .unwrap_or("");
    let labels = extract_labels(issue).join(",");
    let title = issue.get("title").and_then(|v| v.as_str()).unwrap_or("");
    let priority = issue.get("priority").and_then(|p| p.as_u64()).unwrap_or(0);
    let age = format_age(issue);
    let due = format_due(issue);
    let project = issue
        .get("project")
        .and_then(|p| p.get("name"))
        .and_then(|n| n.as_str())
        .unwrap_or("");

    serde_json::json!({
        "id": id,
        "state": state,
        "labels": labels,
        "title": title,
        "priority": priority,
        "age": age,
        "due": due,
        "project": project,
    })
}

/// Formatea un array de issues como TOON
pub fn format_issues_toon(issues: &[&Value]) -> String {
    let toon_issues: Vec<Value> = issues.iter().map(|i| format_issue_toon_obj(i)).collect();
    match toon_format::encode_default(&toon_issues) {
        Ok(toon) => toon,
        Err(e) => format!("Error encoding TOON: {e}"),
    }
}

/// Formatea un epic como JSON
pub fn format_epic_json(epic: &Value) -> String {
    let id = epic.get("slugId").and_then(|v| v.as_str()).unwrap_or("");
    let title = epic.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let status = epic_status_machine(epic);
    let target = epic.get("targetDate").and_then(|v| v.as_str());
    let teams = extract_epic_teams(epic);
    let projects_count = epic
        .get("projects")
        .and_then(|p| p.get("nodes"))
        .and_then(|n| n.as_array())
        .map(|nodes| nodes.len())
        .unwrap_or(0);
    let issues_count = extract_epic_issue_count(epic);

    let mut obj = serde_json::json!({
        "id": id,
        "status": status,
        "title": title,
        "teams": teams,
        "projects": projects_count,
        "issues": issues_count,
    });

    if let Some(target) = target {
        obj["target"] = serde_json::json!(target);
    }

    serde_json::to_string(&obj).unwrap_or_default()
}

pub fn format_epic_created(epic: &Value) -> String {
    let id = epic.get("slugId").and_then(|v| v.as_str()).unwrap_or("???");
    let title = epic
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("(no title)");
    let status = epic_status_human(epic);
    let url = epic.get("url").and_then(|v| v.as_str()).unwrap_or("");

    format!("✓ {id} created [{status}] — {title}\n  {url}")
}

/// Human-readable confirmation for `lql epic update` / `lql project update`.
pub fn format_epic_updated(slug: &str, fields: &[String]) -> String {
    if fields.is_empty() {
        return format!("✓ {slug} updated");
    }
    format!("✓ {slug} updated\n  {}", fields.join(", "))
}

/// Default (non-JSON) view for `lql project view`. Mirrors the epic view
/// layout: identity line, meta, URL, long body if any, parent initiatives.
pub fn format_project_view(project: &Value) -> String {
    let id = project.get("id").and_then(|v| v.as_str()).unwrap_or("?");
    let slug = project
        .get("slugId")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty());
    let name = project
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("(no name)");
    let teams = project
        .get("teams")
        .and_then(|t| t.get("nodes"))
        .and_then(|n| n.as_array())
        .map(|nodes| {
            nodes
                .iter()
                .filter_map(|team| {
                    team.get("key")
                        .and_then(|v| v.as_str())
                        .map(ToOwned::to_owned)
                })
                .collect::<Vec<String>>()
        })
        .unwrap_or_default();
    let team_str = if teams.is_empty() {
        "?".to_string()
    } else {
        teams.join(",")
    };

    let slug_part = slug.map(|s| format!(" {s}")).unwrap_or_default();
    let mut lines = vec![format!("{id}{slug_part} [{team_str}] — {name}")];

    if let Some(target) = project.get("targetDate").and_then(|v| v.as_str()) {
        lines.push(format!("  Target: {target}"));
    }
    if let Some(url) = project.get("url").and_then(|v| v.as_str()) {
        lines.push(format!("  {url}"));
    }

    let body = project
        .get("content")
        .and_then(|d| d.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            project
                .get("description")
                .and_then(|d| d.as_str())
                .filter(|s| !s.is_empty())
        });
    if let Some(body) = body {
        lines.push("  ─────".to_string());
        for line in body.lines() {
            lines.push(format!("  {line}"));
        }
        lines.push("  ─────".to_string());
    }

    if let Some(initiatives) = project
        .get("initiatives")
        .and_then(|i| i.get("nodes"))
        .and_then(|n| n.as_array())
        .filter(|nodes| !nodes.is_empty())
    {
        let names: Vec<String> = initiatives
            .iter()
            .filter_map(|init| {
                let slug = init.get("slugId").and_then(|v| v.as_str())?;
                let init_name = init.get("name").and_then(|v| v.as_str()).unwrap_or("?");
                Some(format!("{slug} \"{init_name}\""))
            })
            .collect();
        if !names.is_empty() {
            lines.push(format!("  Initiatives: {}", names.join(", ")));
        }
    }

    lines.join("\n")
}

pub fn format_epics_toon(epics: &[&Value]) -> String {
    let toon_epics: Vec<Value> = epics
        .iter()
        .map(|epic| {
            let id = epic.get("slugId").and_then(|v| v.as_str()).unwrap_or("");
            let status = epic_status_machine(epic);
            let title = epic.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let teams = extract_epic_teams(epic).join(",");
            let projects = epic
                .get("projects")
                .and_then(|p| p.get("nodes"))
                .and_then(|n| n.as_array())
                .map(|nodes| nodes.len())
                .unwrap_or(0);
            let target = epic
                .get("targetDate")
                .and_then(|v| v.as_str())
                .unwrap_or("");

            serde_json::json!({
                "id": id,
                "status": status,
                "teams": teams,
                "title": title,
                "projects": projects,
                "target": target,
            })
        })
        .collect();

    match toon_format::encode_default(&toon_epics) {
        Ok(toon) => toon,
        Err(e) => format!("Error encoding TOON: {e}"),
    }
}

pub fn format_epics_footer(epics: &[Value], limit: u32) -> String {
    let count = epics.len();
    let mut status_counts: HashMap<String, usize> = HashMap::new();

    for epic in epics {
        let status = epic_status_machine(epic);
        *status_counts.entry(status).or_insert(0) += 1;
    }

    let mut parts: Vec<String> = status_counts
        .into_iter()
        .map(|(status, count)| format!("{count} {status}"))
        .collect();
    parts.sort();

    let breakdown = if parts.is_empty() {
        String::new()
    } else {
        format!(" ({})", parts.join(", "))
    };

    if count as u32 == limit && limit > 0 {
        return format!("── {count} epics{breakdown} (may have more, use --all or --limit N)");
    }

    format!("── {count} epics{breakdown}")
}

pub fn format_epic_view(epic: &Value, show_body: bool) -> String {
    let id = epic.get("slugId").and_then(|v| v.as_str()).unwrap_or("???");
    let title = epic
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("(no title)");
    let status = epic_status_human(epic);
    let teams = extract_epic_teams(epic);
    let projects = epic
        .get("projects")
        .and_then(|p| p.get("nodes"))
        .and_then(|n| n.as_array())
        .cloned()
        .unwrap_or_default();

    let team_str = if teams.is_empty() {
        "?".to_string()
    } else {
        teams.join(",")
    };
    let mut lines = vec![format!("{id} [{status}] {team_str} — {title}")];

    let mut meta = vec![
        format!("Projects: {}", projects.len()),
        format!("Issues: {}", extract_epic_issue_count(epic)),
    ];
    if !teams.is_empty() {
        meta.push(format!("Teams: {}", teams.join(",")));
    }
    if let Some(target) = epic.get("targetDate").and_then(|v| v.as_str()) {
        meta.push(format!("Target: {target}"));
    }
    lines.push(format!("  {}", meta.join(" | ")));

    if let Some(url) = epic.get("url").and_then(|v| v.as_str()) {
        lines.push(format!("  {url}"));
    }

    // The long body lives in `content`; `description` is only the short
    // summary. Fall back to `description` for epics created before the fix.
    let body = epic
        .get("content")
        .and_then(|d| d.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            epic.get("description")
                .and_then(|d| d.as_str())
                .filter(|s| !s.is_empty())
        });
    if let Some(body) = body {
        if show_body {
            lines.push("  ─────".to_string());
            for line in body.lines() {
                lines.push(format!("  {line}"));
            }
            lines.push("  ─────".to_string());
        } else {
            lines.push(format!(
                "  body: {} lines (use --body)",
                body.lines().count()
            ));
        }
    }

    if !projects.is_empty() {
        // Compact contract per docs/epic-update-contract.md: the default,
        // non-JSON output exposes the backing project id (UUID), slugId and
        // URL so a follow-up command (`lql project update`, `lql project
        // comment`, raw mutations) does not need a second introspection round.
        for project in &projects {
            let name = project
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("(unnamed)");
            let project_id = project.get("id").and_then(|v| v.as_str()).unwrap_or("?");
            let slug = project
                .get("slugId")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty());
            let url = project
                .get("url")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty());
            let teams = project
                .get("teams")
                .and_then(|t| t.get("nodes"))
                .and_then(|n| n.as_array())
                .map(|nodes| {
                    nodes
                        .iter()
                        .filter_map(|team| {
                            team.get("key")
                                .and_then(|v| v.as_str())
                                .map(ToOwned::to_owned)
                        })
                        .collect::<Vec<String>>()
                })
                .unwrap_or_default();
            let team_str = if teams.is_empty() {
                String::new()
            } else {
                format!(" [{}]", teams.join(","))
            };
            let slug_str = slug.map(|s| format!(" {s}")).unwrap_or_default();
            // One line per project (id, slug, name, teams, url) so the issue
            // list starts right after the header.
            let url_str = url.map(|u| format!(" {u}")).unwrap_or_default();
            lines.push(format!(
                "  Project: {project_id}{slug_str} \"{name}\"{team_str}{url_str}"
            ));
        }
    }

    let issues = extract_epic_issues(epic);
    if !issues.is_empty() {
        lines.push(format_ranked_issues_toon(&issues));
        lines.push(format_footer(&issues, None, u32::MAX));
    }

    lines.join("\n")
}

/// TOON rows with a leading `#` column: the position in the manual order.
pub fn format_ranked_issues_toon(issues: &[Value]) -> String {
    let rows: Vec<Value> = issues
        .iter()
        .enumerate()
        .map(|(i, issue)| {
            let mut row = serde_json::Map::new();
            row.insert(
                "#".into(),
                serde_json::json!(
                    issue
                        .get("position")
                        .and_then(Value::as_u64)
                        .unwrap_or(i as u64 + 1)
                ),
            );
            if let Value::Object(rest) = format_issue_toon_obj(issue) {
                row.extend(rest);
            }
            for col in ["blocked_by", "blocks"] {
                if let Some(keys) = issue.get(col).and_then(Value::as_array) {
                    let joined: Vec<&str> = keys.iter().filter_map(Value::as_str).collect();
                    row.insert(col.into(), Value::String(joined.join(";")));
                }
            }
            Value::Object(row)
        })
        .collect();
    match toon_format::encode_default(&rows) {
        Ok(toon) => toon,
        Err(e) => format!("Error encoding TOON: {e}"),
    }
}

// --- Helpers ---

fn extract_labels(issue: &Value) -> Vec<String> {
    issue
        .get("labels")
        .and_then(|l| l.get("nodes"))
        .and_then(|n| n.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|l| {
                    l.get("name")
                        .and_then(|n| n.as_str())
                        .map(|s| s.to_string())
                })
                .collect()
        })
        .unwrap_or_default()
}

fn extract_date(issue: &Value, field: &str) -> Option<String> {
    issue
        .get(field)
        .and_then(|v| v.as_str())
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.format("%Y-%m-%d").to_string())
}

fn calculate_age_days(issue: &Value) -> i64 {
    issue
        .get("createdAt")
        .and_then(|c| c.as_str())
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|created| (Utc::now() - created.to_utc()).num_days())
        .unwrap_or(0)
}

fn format_age(issue: &Value) -> String {
    let days = calculate_age_days(issue);
    if days == 0 {
        "today".to_string()
    } else {
        format!("{days}d")
    }
}

fn is_overdue(issue: &Value) -> bool {
    issue
        .get("dueDate")
        .and_then(|d| d.as_str())
        .and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
        .is_some_and(|due| due < Utc::now().date_naive())
}

fn format_due(issue: &Value) -> String {
    let due_str = match issue.get("dueDate").and_then(|d| d.as_str()) {
        Some(s) => s,
        None => return String::new(),
    };

    match NaiveDate::parse_from_str(due_str, "%Y-%m-%d") {
        Ok(due) => {
            let today = Utc::now().date_naive();
            if due < today {
                "overdue!".to_string()
            } else {
                format!("due:{}", due.format("%b %d"))
            }
        }
        Err(_) => due_str.to_string(),
    }
}

fn extract_epic_teams(epic: &Value) -> Vec<String> {
    let mut teams = Vec::new();
    if let Some(projects) = epic
        .get("projects")
        .and_then(|p| p.get("nodes"))
        .and_then(|n| n.as_array())
    {
        for project in projects {
            if let Some(project_teams) = project
                .get("teams")
                .and_then(|t| t.get("nodes"))
                .and_then(|n| n.as_array())
            {
                for team in project_teams {
                    if let Some(key) = team.get("key").and_then(|v| v.as_str())
                        && !teams.iter().any(|existing| existing == key)
                    {
                        teams.push(key.to_string());
                    }
                }
            }
        }
    }
    teams
}

fn extract_epic_issues(epic: &Value) -> Vec<Value> {
    epic.get("projects")
        .and_then(|p| p.get("nodes"))
        .and_then(|n| n.as_array())
        .map(|projects| {
            let mut issues = Vec::new();
            for project in projects {
                if let Some(nodes) = project
                    .get("issues")
                    .and_then(|i| i.get("nodes"))
                    .and_then(|n| n.as_array())
                {
                    for issue in nodes {
                        issues.push(issue.clone());
                    }
                }
            }
            issues
        })
        .unwrap_or_default()
}

/// The `issueCount` lql attached to each project (`epic list`), or else the
/// issue nodes nested under them (`epic view`).
fn extract_epic_issue_count(epic: &Value) -> usize {
    let projects = epic["projects"]["nodes"].as_array();
    let counted: Option<u64> = projects.and_then(|ps| {
        ps.iter()
            .map(|p| p["issueCount"].as_u64())
            .sum::<Option<u64>>()
    });
    match counted {
        Some(n) if projects.is_some_and(|ps| !ps.is_empty()) => n as usize,
        _ => extract_epic_issues(epic).len(),
    }
}

fn epic_status_machine(epic: &Value) -> String {
    epic.get("status")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown")
        .to_lowercase()
}

fn epic_status_human(epic: &Value) -> String {
    let status = epic_status_machine(epic);
    let mut chars = status.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
        None => "Unknown".to_string(),
    }
}

#[allow(dead_code)]
fn build_meta(age: &str, due: &str) -> String {
    let mut parts = Vec::new();
    if !age.is_empty() {
        parts.push(age.to_string());
    }
    if !due.is_empty() {
        parts.push(due.to_string());
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!(" ({})", parts.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_issue() -> Value {
        serde_json::json!({
            "identifier": "TEST-101",
            "title": "Import sessions from backup",
            "state": {"name": "Backlog", "type": "backlog"},
            "labels": {"nodes": [{"name": "frontend"}]},
            "project": {"name": "Acme"},
            "team": {"key": "TEST"},
            "priority": 2,
            "createdAt": "2026-03-11T10:00:00Z",
            "dueDate": "2026-03-11",
            "url": "https://linear.app/example-org/issue/TEST-101"
        })
    }

    // ERR-55: format compacto
    #[test]
    fn test_format_compact_structure() {
        let issue = sample_issue();
        let output = format_issue_compact(&issue);
        assert!(output.starts_with("TEST-101 [Backlog]"));
        assert!(output.contains("frontend"));
        assert!(output.contains("\u{2014}")); // em-dash
        assert!(output.contains("Import sessions"));
    }

    // ERR-59: JSONL válido
    #[test]
    fn test_format_json_valid() {
        let issue = sample_issue();
        let json_str = format_issue_json(&issue);
        let parsed: Value = serde_json::from_str(&json_str).unwrap();
        assert_eq!(parsed["id"], "TEST-101");
        assert_eq!(parsed["state"], "backlog");
        assert_eq!(parsed["labels"][0], "frontend");
    }

    // ERR-60: sin ANSI
    #[test]
    fn test_format_no_ansi() {
        let issue = sample_issue();
        let output = format_issue_compact(&issue);
        assert!(!output.contains("\x1b["));
        assert!(!output.contains("\x1b("));
    }

    // ERR-56: footer con conteo
    #[test]
    fn test_footer_with_counts() {
        let issues = vec![
            serde_json::json!({"state": {"name": "Backlog"}}),
            serde_json::json!({"state": {"name": "Backlog"}}),
            serde_json::json!({"state": {"name": "Todo"}}),
        ];
        let footer = format_footer(&issues, None, 50);
        assert!(footer.contains("3 issues"));
        assert!(footer.contains("backlog"));
        assert!(footer.contains("todo"));
    }

    // ERR-57: create output
    #[test]
    fn test_format_created() {
        let issue = sample_issue();
        let output = format_created(&issue);
        assert!(output.starts_with("✓ TEST-101 created"));
        assert!(output.contains("[Backlog]"));
        assert!(output.contains("linear.app"));
    }

    // ERR-58: update output

    #[test]
    fn test_format_comments_with_body() {
        let issue = serde_json::json!({
            "comments": {
                "nodes": [
                    {
                        "id": "c1",
                        "body": "First comment text",
                        "createdAt": "2026-05-01T10:00:00Z",
                        "user": {"name": "Alice"}
                    },
                    {
                        "id": "c2",
                        "body": "Second comment text",
                        "createdAt": "2026-05-02T11:00:00Z",
                        "user": {"name": "Bob"}
                    }
                ]
            }
        });
        let output = format_comments(&issue);
        assert!(
            output.contains("Alice"),
            "Should show author name: {output}"
        );
        assert!(
            output.contains("Bob"),
            "Should show second author: {output}"
        );
        assert!(
            output.contains("First comment text"),
            "Should show body: {output}"
        );
        assert!(
            output.contains("Second comment text"),
            "Should show second body: {output}"
        );
        assert!(output.contains("2026-05-01"), "Should show date: {output}");
    }

    // T03: comment ids are shown so `lql comment delete <id>` is usable without
    // dropping to raw GraphQL / --json.
    #[test]
    fn test_format_comments_includes_id() {
        let issue = serde_json::json!({
            "comments": {
                "nodes": [
                    {
                        "id": "cb08317c-480b-4c15-a4e7-66084bfac037",
                        "body": "text",
                        "createdAt": "2026-05-01T10:00:00Z",
                        "user": {"name": "Alice"}
                    }
                ]
            }
        });
        let output = format_comments(&issue);
        assert!(
            output.contains("cb08317c-480b-4c15-a4e7-66084bfac037"),
            "Should show comment id: {output}"
        );
    }

    #[test]
    fn test_format_comments_empty() {
        let issue = serde_json::json!({
            "comments": {"nodes": []}
        });
        let output = format_comments(&issue);
        assert_eq!(output, "No comments.");
    }

    #[test]
    fn test_format_comments_missing_fields_graceful() {
        // When API only returns id (the old bug), should show Unknown/empty gracefully
        let issue = serde_json::json!({
            "comments": {
                "nodes": [{"id": "c1"}]
            }
        });
        let output = format_comments(&issue);
        assert!(
            output.contains("Unknown"),
            "Should fallback to Unknown: {output}"
        );
    }

    #[test]
    fn test_format_epic_created() {
        let epic = serde_json::json!({
            "slugId": "pre-locale",
            "name": "Pre-locale",
            "status": "planned",
            "url": "https://linear.app/example-org/initiative/pre-locale"
        });
        let output = format_epic_created(&epic);
        assert!(output.starts_with("✓ pre-locale created [Planned]"));
        assert!(output.contains("linear.app"));
    }

    #[test]
    fn test_format_epic_json() {
        let epic = serde_json::json!({
            "slugId": "pre-locale",
            "name": "Pre-locale",
            "status": "active",
            "projects": {"nodes": [{"teams": {"nodes": [{"key": "TOOL"}]}}]}
        });
        let output = format_epic_json(&epic);
        let parsed: Value = serde_json::from_str(&output).unwrap();
        assert_eq!(parsed["id"], "pre-locale");
        assert_eq!(parsed["status"], "active");
        assert_eq!(parsed["teams"][0], "TOOL");
    }
}

#[cfg(test)]
mod toon_tests {
    use super::*;

    #[test]
    fn test_toon_uniform_array() {
        // Con campos uniformes (sin arrays anidados), TOON produce formato tabular
        let issues = serde_json::json!([
            {"id": "TEST-101", "state": "backlog", "labels": "frontend", "title": "Import sessions", "age": "14d", "due": "overdue!"},
            {"id": "TEST-102", "state": "started", "labels": "backend", "title": "Fix auth token", "age": "3d", "due": ""},
            {"id": "TEST-103", "state": "backlog", "labels": "infra", "title": "Move assets to CDN", "age": "4d", "due": "due:Mar 21"}
        ]);
        let toon = toon_format::encode_default(&issues).unwrap();
        eprintln!("\n--- TOON UNIFORM ---\n{toon}\n--- END ---");
        assert!(toon.contains("id"));
        assert!(toon.contains("TEST-101"));
    }

    #[test]
    fn test_toon_from_real_fixture() {
        let path = format!(
            "{}/tests/fixtures/list_tool_5.json",
            env!("CARGO_MANIFEST_DIR")
        );
        let content = std::fs::read_to_string(&path).unwrap();
        let fixture: serde_json::Value = serde_json::from_str(&content).unwrap();
        let issues = fixture["data"]["issues"]["nodes"].as_array().unwrap();

        // Convertir a formato TOON-friendly (campos planos uniformes)
        let toon_issues: Vec<serde_json::Value> =
            issues.iter().map(format_issue_toon_obj).collect();

        let toon = toon_format::encode_default(&toon_issues).unwrap();
        eprintln!("\n--- TOON FROM FIXTURE ---\n{toon}\n--- END ---");
        assert!(!toon.is_empty());
        assert!(toon.contains("TOOL-"));
    }

    fn sample_view_issue_done() -> Value {
        serde_json::json!({
            "identifier": "TEST-201",
            "title": "Add search filter to dashboard",
            "state": {"name": "Done", "type": "completed"},
            "labels": {"nodes": [{"name": "frontend"}]},
            "project": null,
            "team": {"key": "TEST"},
            "priority": 2,
            "createdAt": "2026-04-20T10:00:00Z",
            "startedAt": "2026-04-21T08:30:00Z",
            "completedAt": "2026-05-01T14:00:00Z",
            "updatedAt": "2026-05-01T14:00:00Z",
            "dueDate": null,
            "url": "https://linear.app/example-org/issue/TEST-201",
            "relations": {"nodes": []},
            "comments": {"nodes": []}
        })
    }

    fn sample_view_issue_backlog() -> Value {
        serde_json::json!({
            "identifier": "TEST-301",
            "title": "Backlog issue without dates",
            "state": {"name": "Backlog", "type": "backlog"},
            "labels": {"nodes": []},
            "project": null,
            "team": {"key": "TEST"},
            "priority": 3,
            "createdAt": "2026-05-01T09:00:00Z",
            "startedAt": null,
            "completedAt": null,
            "updatedAt": "2026-05-01T09:00:00Z",
            "dueDate": null,
            "url": "https://linear.app/example-org/issue/TEST-301",
            "relations": {"nodes": []},
            "comments": {"nodes": []}
        })
    }

    #[test]
    fn test_view_shows_completed_date() {
        let issue = sample_view_issue_done();
        let output = format_view(
            &issue,
            &crate::domain::relations::edges_from_node(&issue).unwrap(),
        );
        assert!(output.contains("Completed: 2026-05-01"));
        assert!(output.contains("Started: 2026-04-21"));
        assert!(output.contains("Updated: 2026-05-01"));
        assert!(output.contains("Created: 2026-04-20"));
    }

    #[test]
    fn test_view_backlog_omits_completed() {
        let issue = sample_view_issue_backlog();
        let output = format_view(
            &issue,
            &crate::domain::relations::edges_from_node(&issue).unwrap(),
        );
        assert!(!output.contains("Completed:"));
        assert!(!output.contains("Started:"));
        assert!(output.contains("Created: 2026-05-01"));
        assert!(output.contains("Updated: 2026-05-01"));
    }

    #[test]
    fn test_view_created_is_yyyy_mm_dd() {
        let issue = sample_view_issue_done();
        let output = format_view(
            &issue,
            &crate::domain::relations::edges_from_node(&issue).unwrap(),
        );
        assert!(output.contains("Created: 2026-04-20"));
        assert!(!output.contains("Created: today"));
        assert!(!output.contains("Created: 16d"));
    }

    #[test]
    fn test_extract_date_valid() {
        let issue = serde_json::json!({"completedAt": "2026-05-01T14:00:00Z"});
        assert_eq!(
            extract_date(&issue, "completedAt"),
            Some("2026-05-01".to_string())
        );
    }

    #[test]
    fn test_extract_date_null() {
        let issue = serde_json::json!({"completedAt": null});
        assert_eq!(extract_date(&issue, "completedAt"), None);
    }

    #[test]
    fn test_extract_date_missing() {
        let issue = serde_json::json!({});
        assert_eq!(extract_date(&issue, "startedAt"), None);
    }
}
