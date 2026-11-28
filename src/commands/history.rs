//! `lql history <ID>`: state, project, title and due-date changes, newest
//! first. Linear's issue history does not record `sortOrder` changes.

use crate::cli::HistoryOpts;
use crate::client::{Client, GraphQLClient};
use crate::config::Config;
use serde_json::Value;

pub fn run(config: &Config, opts: &HistoryOpts) -> Result<(), String> {
    let client = Client::new(&config.auth)?;
    println!("{}", history_output(&client, &opts.issue_id, opts.json)?);
    Ok(())
}

fn change(e: &Value, field: &str, from: &[&str], to: &[&str]) -> Option<String> {
    let pick = |path: &[&str]| -> Option<String> {
        let mut cur = e;
        for p in path {
            cur = &cur[*p];
        }
        match cur {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        }
    };
    let (f, t) = (pick(from), pick(to));
    if f.is_none() && t.is_none() {
        return None;
    }
    Some(format!(
        "{field} {} → {}",
        f.unwrap_or_else(|| "(none)".into()),
        t.unwrap_or_else(|| "(none)".into())
    ))
}

pub(crate) fn history_output(
    client: &dyn GraphQLClient,
    key: &crate::domain::ids::IssueKey,
    json: bool,
) -> Result<String, String> {
    let data = client.query(
        crate::queries::ISSUE_HISTORY_QUERY,
        serde_json::json!({"filter": {
            "team": {"key": {"eq": key.team().as_str()}},
            "number": {"eq": key.number()},
        }}),
    )?;
    let issue = data["issues"]["nodes"]
        .get(0)
        .cloned()
        .ok_or_else(|| format!("{key} not found."))?;
    let entries = issue["history"]["nodes"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if json {
        return Ok(serde_json::to_string_pretty(&entries).unwrap_or_default());
    }
    let mut lines = vec![format!(
        "{key} history (newest first; Linear does not record position changes)"
    )];
    for e in &entries {
        let parts: Vec<String> = [
            change(e, "state", &["fromState", "name"], &["toState", "name"]),
            change(
                e,
                "project",
                &["fromProject", "name"],
                &["toProject", "name"],
            ),
            change(
                e,
                "assignee",
                &["fromAssignee", "name"],
                &["toAssignee", "name"],
            ),
            change(e, "title", &["fromTitle"], &["toTitle"]),
            change(e, "priority", &["fromPriority"], &["toPriority"]),
            change(e, "due", &["fromDueDate"], &["toDueDate"]),
        ]
        .into_iter()
        .flatten()
        .collect();
        if parts.is_empty() {
            continue;
        }
        let when = e["createdAt"].as_str().unwrap_or("?");
        let who = e["actor"]["name"].as_str().unwrap_or("Linear");
        lines.push(format!("  {when} {who}: {}", parts.join("; ")));
    }
    if issue["history"]["pageInfo"]["hasNextPage"].as_bool() == Some(true) {
        lines.push("  … older entries not shown (Linear returned the most recent 100)".into());
    }
    Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_linear::FakeLinear;

    #[test]
    fn test_history_newest_first_and_last_state_matches_view() {
        let fake = FakeLinear::new();
        let k = fake.add_issue("x", None, 0.0);
        let uuid = fake.uuid_of(&k);
        for st in ["state-XA-todo", "state-XA-done"] {
            fake.query(
                crate::queries::UPDATE_MUTATION,
                serde_json::json!({"id": uuid, "input": {"stateId": st}}),
            )
            .unwrap();
        }
        let out = history_output(&fake, &k.parse().unwrap(), false).unwrap();
        let lines: Vec<&str> = out.lines().collect();
        assert!(lines[1].contains("state Todo → Done"), "{out}");
        assert!(lines[2].contains("state Backlog → Todo"), "{out}");
        // Newest first, so the first line's target is the current state.
        let view = crate::commands::view::view_output(
            &fake,
            &crate::cli::ViewOpts {
                issue_id: k.clone(),
                comments: false,
                json: false,
            },
        )
        .unwrap();
        assert!(view.contains("[Done]"), "{view}");
    }

    #[test]
    fn test_history_says_when_truncated() {
        let fake = FakeLinear::new();
        let k = fake.add_issue("x", None, 0.0);
        let uuid = fake.uuid_of(&k);
        for i in 0..101 {
            fake.query(
                crate::queries::UPDATE_MUTATION,
                serde_json::json!({"id": uuid, "input": {"title": format!("t{i}")}}),
            )
            .unwrap();
        }
        let out = history_output(&fake, &k.parse().unwrap(), false).unwrap();
        assert!(
            out.ends_with("older entries not shown (Linear returned the most recent 100)"),
            "{}",
            out.lines().last().unwrap()
        );
    }
}
