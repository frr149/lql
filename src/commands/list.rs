use crate::cli::{self, ListOpts};
use crate::client::{Client, GraphQLClient, LinearMeta};
use crate::config::Config;
use crate::domain::sort::SortKey;
use crate::format;

pub fn run(config: &Config, opts: &ListOpts) -> Result<(), String> {
    // Mutual exclusion: --no-label y --label
    if opts.no_label && opts.label.is_some() {
        return Err("--no-label and --label are mutually exclusive".to_string());
    }

    let cwd = std::env::current_dir().map_err(|e| format!("Could not get cwd: {e}"))?;
    let client = Client::new(&config.auth)?;
    let meta = LinearMeta::fetch(&client)?;

    // Resolver team
    let mut filter = serde_json::json!({});

    if !opts.all_teams {
        let (team_key, _ctx_project, ctx_label, team_source) =
            if let Some(team) = opts.team.as_deref() {
                config.resolve_team(Some(team), &cwd)?
            } else {
                config.resolve_team(None, &cwd)?
            };
        if team_source == crate::config::TeamSource::Default {
            crate::print_warning(
                &crate::config::team_fallback_warning(&team_key),
                crate::cli::machine_mode(),
            );
        }

        let team_info = meta.find_team(&team_key)?;
        filter["team"] = serde_json::json!({"key": {"eq": team_key}});

        // Resolver labels: explicit > context-map
        let label_names = opts
            .label
            .as_deref()
            .or_else(|| ctx_label.as_ref().map(std::slice::from_ref));
        if let Some(names) = label_names
            && opts.label.is_some()
        {
            // Solo validar labels explícitos
            let mut label_ids = Vec::new();
            for name in names {
                let label = meta.find_label_for_team(team_info, name)?;
                label_ids.push(serde_json::json!({"id": {"eq": label.id}}));
            }
            if label_ids.len() == 1 {
                filter["labels"] = serde_json::json!({"some": label_ids[0]});
            } else {
                filter["labels"] = serde_json::json!({"some": {"or": label_ids}});
            }
            // No filtrar por label del context-map en list (mostraría solo ese label)
        }

        // No-label filter: solo issues sin labels
        if opts.no_label {
            filter["labels"] = serde_json::json!({"length": {"eq": 0}});
        }

        // Resolver project
        if let Some(project_name) = opts.project.as_deref() {
            let project = meta.find_project(team_info, project_name)?;
            filter["project"] = serde_json::json!({"id": {"eq": project.id}});
        }

        // Resolver states
        let state_types: Vec<String> = if let Some(ref states) = opts.state {
            states
                .iter()
                .map(|s| cli::normalize_state(s, &config.state_aliases))
                .collect()
        } else {
            config.defaults.states.clone()
        };
        if !state_types.is_empty() {
            filter["state"] = serde_json::json!({"type": {"in": state_types}});
        }
    } else {
        // all-teams: filtrar por estados por defecto
        let state_types: Vec<String> = if let Some(ref states) = opts.state {
            states
                .iter()
                .map(|s| cli::normalize_state(s, &config.state_aliases))
                .collect()
        } else {
            config.defaults.states.clone()
        };
        filter["state"] = serde_json::json!({"type": {"in": state_types}});

        if let Some(ref names) = opts.label {
            let mut label_ids = Vec::new();
            for name in names {
                let label = meta.find_label(name)?;
                label_ids.push(serde_json::json!({"id": {"eq": label.id}}));
            }
            if label_ids.len() == 1 {
                filter["labels"] = serde_json::json!({"some": label_ids[0]});
            } else {
                filter["labels"] = serde_json::json!({"some": {"or": label_ids}});
            }
        }

        // No-label filter: solo issues sin labels
        if opts.no_label {
            filter["labels"] = serde_json::json!({"length": {"eq": 0}});
        }
    }

    // Prioridad
    if let Some(ref prio) = opts.priority {
        let p = cli::normalize_priority(prio, &config.priority_aliases)?;
        filter["priority"] = serde_json::json!({"eq": p});
    }

    // Overdue
    if opts.overdue {
        let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
        filter["dueDate"] = serde_json::json!({"lt": today});
    }

    if let Some(ref since) = opts.canceled_since {
        apply_canceled_since(&mut filter, since, opts.state.is_some())?;
    }

    let limit = if opts.all {
        250 // Linear max
    } else {
        opts.limit.unwrap_or(config.defaults.limit)
    };

    // Resolved once at the border: flag > [defaults] sort.
    let sort = opts.sort.unwrap_or(config.defaults.sort);

    let mut variables = serde_json::json!({
        "filter": filter,
        "first": limit,
    });
    if let Some(order_by) = sort.api_order_by() {
        variables["orderBy"] = serde_json::json!(order_by);
    }

    let issues_raw = query_issues(&client, variables, opts.all)?;

    let issues = order_issues(&issues_raw, sort);

    if opts.json {
        for issue in &issues {
            println!("{}", format::format_issue_json(issue));
        }
    } else {
        // TOON format: tabular, autodescriptivo, ~30 tokens/issue
        println!("{}", format::format_issues_toon(&issues));
        let owned: Vec<serde_json::Value> = issues.iter().map(|i| (*i).clone()).collect();
        println!("{}", format::format_footer(&owned, None, limit));
    }

    Ok(())
}

/// The issues of one `ISSUES_QUERY`. BUG (TOOL-313, 26-dec-2026): `--all` asks for a single page of 250
/// (Linear's maximum per page) and never follows `pageInfo`, so `_all` is ignored; see
/// `test_list_all_returns_every_issue`.
fn query_issues(
    client: &dyn GraphQLClient,
    variables: serde_json::Value,
    _all: bool,
) -> Result<Vec<serde_json::Value>, String> {
    let data = client.query(crate::queries::ISSUES_QUERY, variables)?;
    data.get("issues")
        .and_then(|i| i.get("nodes"))
        .and_then(|n| n.as_array())
        .cloned()
        .ok_or_else(|| "Could not parse issues from response".to_string())
}

/// `--canceled-since DATE`: canceled (or duplicate) issues canceled on or
/// after that day. Replaces the state filter, which would hide them.
pub(crate) fn apply_canceled_since(
    filter: &mut serde_json::Value,
    since: &str,
    explicit_state: bool,
) -> Result<(), String> {
    // An explicit --state would be overwritten: refuse instead of dropping it.
    if explicit_state {
        return Err(
            "--canceled-since already filters by state (canceled, duplicate); drop --state".into(),
        );
    }
    let date = chrono::NaiveDate::parse_from_str(since, "%Y-%m-%d")
        .map_err(|_| format!("--canceled-since expects YYYY-MM-DD, got \"{since}\""))?;
    filter["canceledAt"] = serde_json::json!({"gte": format!("{date}T00:00:00.000Z")});
    filter["state"] = serde_json::json!({"type": {"in": ["canceled", "duplicate"]}});
    Ok(())
}

/// Client-side ordering for the keys Linear cannot sort by.
pub(crate) fn order_issues(issues: &[serde_json::Value], sort: SortKey) -> Vec<&serde_json::Value> {
    let mut sorted: Vec<&serde_json::Value> = issues.iter().collect();
    match sort {
        // priority 0 = none goes last; 1 = urgent first
        SortKey::Priority => sorted.sort_by_key(|i| {
            let p = i.get("priority").and_then(|p| p.as_u64()).unwrap_or(0);
            if p == 0 { 5 } else { p }
        }),
        SortKey::Manual => sorted.sort_by(|a, b| {
            let so = |v: &serde_json::Value| v["sortOrder"].as_f64().unwrap_or(f64::INFINITY);
            so(a).total_cmp(&so(b))
        }),
        SortKey::Updated | SortKey::Created => {}
    }
    sorted
}

#[cfg(test)]
mod tests {
    use super::*;

    // Known bug, kept red on purpose (run with `cargo test -- --ignored`). 26-dec-2026: `lql list --all-teams --all`
    // stopped at 250 issues and its footer still said «may have more, use --all». `--all` must follow `pageInfo`.
    #[test]
    #[ignore = "BUG TOOL-313: list --all stops at one page of 250"]
    fn test_list_all_returns_every_issue() {
        let fake = crate::fake_linear::FakeLinear::new();
        for n in 0..260 {
            fake.add_issue(&format!("issue {n}"), None, f64::from(n));
        }
        let vars = serde_json::json!({"filter": {}, "first": 250});
        let issues = query_issues(&fake, vars, true).unwrap();
        assert_eq!(
            issues.len(),
            260,
            "--all must return every issue, not one page"
        );
    }

    #[test]
    fn test_canceled_since_filter_matches_only_recent_cancellations() {
        use crate::client::GraphQLClient;
        let fake = crate::fake_linear::FakeLinear::new();
        let old = fake.add_issue("old", None, 0.0);
        let new = fake.add_issue("new", None, 1.0);
        let open = fake.add_issue("open", None, 2.0);
        {
            let mut s = fake.state.borrow_mut();
            for (i, at) in [
                (0, "2026-09-29T19:27:01.000Z"),
                (1, "2026-11-27T10:00:00.000Z"),
            ] {
                s.issues[i].state = "state-XA-canceled".into();
                s.issues[i].canceled_at = Some(at.into());
            }
        }
        let mut filter = serde_json::json!({"state": {"type": {"in": ["backlog"]}}});
        apply_canceled_since(&mut filter, "2026-11-01", false).unwrap();
        let data = fake
            .query(
                crate::queries::ISSUES_QUERY,
                serde_json::json!({"filter": filter, "first": 50}),
            )
            .unwrap();
        let keys: Vec<&str> = data["issues"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n["identifier"].as_str().unwrap())
            .collect();
        assert_eq!(keys, [new.as_str()]);
        let _ = (old, open);
        assert!(apply_canceled_since(&mut filter, "yesterday", false).is_err());
        assert!(
            apply_canceled_since(&mut filter, "2026-11-01", true)
                .unwrap_err()
                .contains("drop --state")
        );
    }

    #[test]
    fn test_list_manual_sort_client_side() {
        let issues = vec![
            serde_json::json!({"identifier": "XA-1", "sortOrder": 3.0, "priority": 1}),
            serde_json::json!({"identifier": "XA-2", "sortOrder": -1.0, "priority": 0}),
            serde_json::json!({"identifier": "XA-3", "sortOrder": 2.0, "priority": 2}),
        ];
        let keys: Vec<&str> = order_issues(&issues, SortKey::Manual)
            .iter()
            .map(|i| i["identifier"].as_str().unwrap())
            .collect();
        assert_eq!(keys, ["XA-2", "XA-3", "XA-1"]);
        let keys: Vec<&str> = order_issues(&issues, SortKey::Priority)
            .iter()
            .map(|i| i["identifier"].as_str().unwrap())
            .collect();
        assert_eq!(keys, ["XA-1", "XA-3", "XA-2"]);
    }

    // Duplicate has its own type since 28-nov and Linear sets canceledAt on it:
    // --canceled-since still lists it, as it did when Duplicate was `canceled`.
    #[test]
    fn test_canceled_since_includes_duplicates() {
        use crate::client::GraphQLClient;
        let fake = crate::fake_linear::FakeLinear::new();
        let dup = fake.add_issue("dup", None, 0.0);
        {
            let mut s = fake.state.borrow_mut();
            s.issues[0].state = "state-XA-duplicate".into();
            s.issues[0].canceled_at = Some("2026-11-27T10:00:00.000Z".into());
        }
        let mut filter = serde_json::json!({});
        apply_canceled_since(&mut filter, "2026-11-01", false).unwrap();
        let data = fake
            .query(
                crate::queries::ISSUES_QUERY,
                serde_json::json!({"filter": filter, "first": 50}),
            )
            .unwrap();
        let keys: Vec<&str> = data["issues"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n["identifier"].as_str().unwrap())
            .collect();
        assert_eq!(keys, [dup.as_str()]);
    }
}
