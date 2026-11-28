use crate::cli::{self, UpdateOpts};
use crate::client::{Client, GraphQLClient, LinearMeta};
use crate::config::Config;

pub fn run(config: &Config, opts: &UpdateOpts) -> Result<(), String> {
    let client = Client::new(&config.auth)?;
    println!("{}", update_output(&client, config, opts)?);
    if let Some(project_name) = &opts.project {
        // Advisory, after a successful write: never fails the command.
        let mode = crate::cli::machine_mode();
        let check = || -> Result<Vec<String>, String> {
            let meta = LinearMeta::fetch(&client)?;
            let key: crate::domain::ids::IssueKey = opts.issue_id.parse()?;
            let team = meta.find_team(key.team().as_str())?;
            let project = meta.find_project(team, project_name)?;
            let project = crate::domain::ids::ProjectRef {
                id: crate::domain::ids::ProjectId::from_linear(project.id.clone()),
                name: project.name.clone(),
            };
            crate::commands::epic::order_warnings(&client, &project, &[key], None)
        };
        match check() {
            Ok(ws) => ws.iter().for_each(|w| crate::print_warning(w, mode)),
            Err(e) => crate::print_warning(&format!("could not check the order: {e}"), mode),
        }
    }
    Ok(())
}

pub(crate) fn update_output(
    client: &dyn GraphQLClient,
    config: &Config,
    opts: &UpdateOpts,
) -> Result<String, String> {
    use crate::domain::ids::{LabelId, ProjectId, ProjectRef, StateId, TeamId};
    use crate::domain::update::{
        DueChange, FieldChange, PlacementRequest, Priority, ProjectChange, UpdateRequest, diff,
    };
    let meta = LinearMeta::fetch(client)?;
    let explicit_target = opts.position.target();
    if opts.project.is_none() && explicit_target.is_some() {
        return Err("--first/--last/--after/--before need --project here; to reorder inside an epic use: lql epic move <EPIC> <ID> --after <ID>".into());
    }

    let issue = find_issue_by_identifier(client, &opts.issue_id)?;
    let issue_uuid = issue
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or("Could not get issue UUID")?;
    let key = issue["identifier"]
        .as_str()
        .unwrap_or(&opts.issue_id)
        .to_string();
    let team_key = issue
        .get("team")
        .and_then(|t| t.get("key"))
        .and_then(|k| k.as_str())
        .ok_or("Issue has no team")?;
    let team = meta.find_team(team_key)?;

    // Every requested change, resolved to Linear ids at the border (M10).
    let mut changes = Vec::new();
    if let Some(ref target_team_key) = opts.team {
        changes.push(FieldChange::Team {
            id: TeamId::from_linear(meta.find_team(target_team_key)?.id.clone()),
        });
    }
    if let Some(ref state_str) = opts.state {
        let effective_team = match opts.team {
            Some(ref target_key) => meta.find_team(target_key)?,
            None => team,
        };
        let state =
            meta.find_state_for_mutation(effective_team, state_str, &config.state_aliases)?;
        changes.push(FieldChange::State {
            id: StateId::from_linear(state.id.clone()),
        });
    }
    if let Some(ref prio) = opts.priority {
        let p = cli::normalize_priority(prio, &config.priority_aliases)?;
        changes.push(FieldChange::Priority(Priority::from_linear(u64::from(p))));
    }
    if let Some(ref project_name) = opts.project {
        let project = meta.find_project(team, project_name)?;
        changes.push(FieldChange::Project(ProjectChange::Into {
            project: ProjectRef {
                id: ProjectId::from_linear(project.id.clone()),
                name: project.name.clone(),
            },
            placement: explicit_target
                .clone()
                .map_or(PlacementRequest::DefaultLast, PlacementRequest::At),
        }));
    }
    // Labels (additive). Current labels are preserved by ID. Re-resolving them by
    // name would be lossy (issueUpdate.labelIds replaces). See /types V8b.
    if let Some(ref label_names) = opts.label {
        let mut ids: Vec<LabelId> = issue["labels"]["nodes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|l| l["id"].as_str().map(LabelId::from_linear))
            .collect();
        for name in label_names {
            let label = LabelId::from_linear(meta.find_label_for_team(team, name)?.id.clone());
            if !ids.contains(&label) {
                ids.push(label);
            }
        }
        changes.push(FieldChange::Labels { ids });
    }
    if let Some(ref title) = opts.title {
        changes.push(FieldChange::Title(title.clone()));
    }
    if let Some(ref desc) = opts.description {
        changes.push(FieldChange::Description(desc.clone()));
    }
    if let Some(ref path) = opts.description_file {
        let content = std::fs::read_to_string(path)
            .map_err(|e| format!("Could not read description file {path}: {e}"))?;
        changes.push(FieldChange::Description(content));
    }
    if let Some(ref due) = opts.due {
        changes.push(FieldChange::Due(DueChange::parse(due)?));
    }
    let request = UpdateRequest::new(changes)?;

    let variables = serde_json::json!({ "id": issue_uuid, "input": request.input() });
    let data = client.query(crate::queries::UPDATE_MUTATION, variables).map_err(|e| {
        if e.contains("missing duplicate relation") {
            format!(
                "Linear requires a duplicate relation first: lql relate {key} duplicate-of <CANONICAL>, then retry ({e})"
            )
        } else {
            e
        }
    })?;
    if data["issueUpdate"]["success"].as_bool() != Some(true) {
        return Err(format!("Failed to update {}", opts.issue_id));
    }
    let after = data["issueUpdate"]["issue"].clone();
    let outcome = diff(&issue, &after);

    // Placement derives from the project change itself (M10). An issue that
    // was already in that project is not moved unless a position was asked.
    let before_project = issue["project"]["id"].as_str().map(str::to_string);
    let placement = match request.project_change() {
        Some(ProjectChange::Into { project, placement }) => {
            let k: crate::domain::ids::IssueKey = key.parse()?;
            let stays = before_project.as_deref() == Some(project.id.as_str())
                && *placement == PlacementRequest::DefaultLast;
            let report = if stays {
                crate::order::confirm(client, project, &k)?
            } else {
                crate::order::place_existing(client, project, &[k], &placement.target())?.remove(0)
            };
            crate::order::Placement::Placed(report)
        }
        None => crate::order::Placement::NoProject,
    };

    Ok(if opts.json {
        let mut v = outcome.to_json(&key);
        if let crate::order::Placement::Placed(report) = &placement
            && let (Some(obj), serde_json::Value::Object(pos)) =
                (v.as_object_mut(), report.to_json())
        {
            obj.extend(pos);
        }
        v.to_string()
    } else {
        match &placement {
            crate::order::Placement::Placed(report) => {
                format!("{}\n  {}", outcome.line(&key), report.line())
            }
            crate::order::Placement::NoProject => outcome.line(&key),
        }
    })
}

/// Busca una issue por identifier (PROD-587) y devuelve los datos
pub fn find_issue_by_identifier(
    client: &dyn GraphQLClient,
    identifier: &str,
) -> Result<serde_json::Value, String> {
    // Parsear team key y number del identifier
    let key: crate::domain::ids::IssueKey = identifier.parse()?;
    let (team_key, number) = (key.team().to_string(), key.number());

    let filter = serde_json::json!({
        "team": {"key": {"eq": team_key}},
        "number": {"eq": number},
    });

    let variables = serde_json::json!({"filter": filter});
    let data = client.query(crate::queries::ISSUE_BY_IDENTIFIER, variables)?;

    let issues = data
        .get("issues")
        .and_then(|i| i.get("nodes"))
        .and_then(|n| n.as_array())
        .ok_or_else(|| format!("{identifier} not found."))?;

    issues
        .first()
        .cloned()
        .ok_or_else(|| format!("{identifier} not found."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_linear::{FakeLinear, Fault};

    // --- ERR-53: issue no encontrada (API devuelve nodes vacío) ---
    #[test]
    fn test_find_issue_not_found_empty_nodes() {
        let client = FakeLinear::new();
        let err = find_issue_by_identifier(&client, "PROD-99999").unwrap_err();
        assert!(err.contains("PROD-99999 not found"), "{err}");
    }

    // ERR-53b: API devuelve error GraphQL
    #[test]
    fn test_find_issue_api_error() {
        let client = FakeLinear::new();
        client.fault(
            "issueByIdentifier",
            Fault::Error("Linear API error: Entity not found".to_string()),
        );
        let err = find_issue_by_identifier(&client, "PROD-99999").unwrap_err();
        assert!(err.contains("Entity not found"), "{err}");
    }

    // ERR-53c: API devuelve estructura inesperada
    #[test]
    fn test_find_issue_malformed_response() {
        let client = FakeLinear::new();
        client.fault(
            "issueByIdentifier",
            Fault::Respond(serde_json::json!({"something": "else"})),
        );
        let err = find_issue_by_identifier(&client, "PROD-587").unwrap_err();
        assert!(err.contains("not found"), "{err}");
    }

    // --- FIXED BUG: `--state` resolution by display name + category collision ---
    //
    // Was docs/bugs/update-state-ignored-no-changes.md (2026-06-18). The fix is
    // `LinearMeta::find_state_for_mutation`: display name wins over category, an
    // ambiguous category is a hard error (never a silent first-of-category pick),
    // and an unresolvable input lists the available states (never silent-dropped).
    // See /types V8 (conflación de conceptos).
    #[test]
    fn test_find_state_for_mutation_name_wins_and_ambiguity_errors() {
        use crate::client::{LinearMeta, StateInfo, TeamInfo};
        use std::collections::HashMap;

        // A team with TWO started states and TWO canceled states — exactly the
        // shape that made the old category-based resolver pick the wrong one.
        let st = |id: &str, name: &str, ty: &str| StateInfo {
            id: id.into(),
            name: name.into(),
            state_type: crate::domain::status::StateType::parse(ty).unwrap(),
        };
        let team = TeamInfo {
            id: "team-uuid".into(),
            key: "PROD".into(),
            name: "Product".into(),
            states: vec![
                st("st-backlog", "Backlog", "backlog"),
                st("st-review", "In Review", "started"),
                st("st-progress", "In Progress", "started"),
                // "Duplicate" is listed BEFORE "Canceled": a `.first()`-by-category
                // resolver would wrongly return it for `--state "Canceled"`.
                st("st-duplicate", "Duplicate", "canceled"),
                st("st-canceled", "Canceled", "canceled"),
            ],
            projects: vec![],
        };
        let meta = LinearMeta {
            teams: vec![team.clone()],
            labels: vec![],
        };
        let aliases: HashMap<String, String> = HashMap::from([
            ("Todo".into(), "unstarted".into()),
            ("In Progress".into(), "started".into()),
            ("Done".into(), "completed".into()),
            ("Canceled".into(), "canceled".into()),
            ("Cancelled".into(), "canceled".into()),
        ]);

        // The original bug: a custom display name now resolves (no silent drop).
        let review = meta
            .find_state_for_mutation(&team, "In Review", &aliases)
            .expect("custom display name must resolve");
        assert_eq!(review.id, "st-review");

        // The collision: "Canceled" the NAME must win over "Duplicate" (same
        // category, listed first) — never write the wrong state.
        let canceled = meta
            .find_state_for_mutation(&team, "Canceled", &aliases)
            .expect("exact name must resolve");
        assert_eq!(canceled.id, "st-canceled");
        assert_eq!(canceled.name, "Canceled");

        // A bare category with >1 member is a hard error, not a silent pick.
        let err = meta
            .find_state_for_mutation(&team, "started", &aliases)
            .unwrap_err();
        assert!(err.contains("ambiguous"), "{err}");

        // An unresolvable input lists the available states.
        let err = meta
            .find_state_for_mutation(&team, "Nonexistent", &aliases)
            .unwrap_err();
        assert!(
            err.contains("not found") && err.contains("Backlog"),
            "{err}"
        );
    }

    // V8a with the real shape (28-nov): Canceled and Duplicate are distinct
    // types. Neither the name nor the category "canceled" may reach Duplicate,
    // and a state of an unknown type resolves by its name only.
    #[test]
    fn test_canceled_never_resolves_to_duplicate() {
        use crate::client::LinearMeta;
        use std::collections::HashMap;
        let fake = FakeLinear::new();
        fake.state.borrow_mut().teams[0]
            .states
            .push(crate::fake_linear::FakeState {
                id: "state-XA-limbo".into(),
                name: "Limbo".into(),
                kind: "limbo".into(),
            });
        let meta = LinearMeta::fetch(&fake).unwrap();
        let team = meta.find_team("XA").unwrap();
        let aliases: HashMap<String, String> = HashMap::from([
            ("Canceled".into(), "canceled".into()),
            ("Cancelled".into(), "canceled".into()),
        ]);
        let resolve = |input: &str| {
            meta.find_state_for_mutation(team, input, &aliases)
                .map(|s| s.id.clone())
        };
        for input in ["Canceled", "canceled", "Cancelled", "CANCELED"] {
            assert_eq!(resolve(input).unwrap(), "state-XA-canceled", "{input}");
        }
        for input in ["Duplicate", "duplicate"] {
            assert_eq!(resolve(input).unwrap(), "state-XA-duplicate", "{input}");
        }
        assert_eq!(resolve("Limbo").unwrap(), "state-XA-limbo");
        assert!(resolve("limbo-category").is_err());
        assert!(resolve("unknown").is_err());
    }

    // ERR-54: issue encontrada exitosamente
    #[test]
    fn test_find_issue_success() {
        let client = FakeLinear::new();
        let key = client.add_issue("Test issue", None, 0.0);
        let issue = find_issue_by_identifier(&client, &key).unwrap();
        assert_eq!(issue["id"], client.uuid_of(&key).as_str());
        assert_eq!(issue["identifier"], key.as_str());
    }

    // --- T07 / T08: truthful update output ---------------------------------

    fn upd(fake: &FakeLinear, args: &[&str]) -> Result<String, String> {
        use clap::Parser;
        let mut argv = vec!["lql", "update"];
        argv.extend_from_slice(args);
        let opts = match crate::cli::Cli::try_parse_from(argv).unwrap().command {
            crate::cli::Command::Update(u) => u,
            _ => unreachable!(),
        };
        update_output(fake, &crate::config::Config::default(), &opts)
    }

    // AX-18 (27-nov): title/description/project changes printed
    // "✓ KC-223 Backlog → Backlog" seven times.
    #[test]
    fn test_update_title_only_reports_title() {
        let fake = FakeLinear::new();
        let k = fake.add_issue("old", None, 0.0);
        let out = upd(&fake, &[&k, "--title", "new"]).unwrap();
        assert_eq!(out, format!("✓ {k} updated: title"));
    }

    #[test]
    fn test_update_reports_server_values() {
        let fake = FakeLinear::new();
        let k = fake.add_issue("old", None, 0.0);
        let uuid = fake.uuid_of(&k);
        fake.fault("issueUpdate", Fault::Respond(serde_json::json!({"issueUpdate": {"success": true, "issue": {
            "id": uuid, "identifier": k, "title": "server title", "state": {"name": "Backlog", "type": "backlog"},
            "labels": {"nodes": []}, "team": {"key": "XA"}, "priority": 0}}})));
        let out = upd(&fake, &[&k, "--title", "asked", "--json"]).unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["changed"][0]["after"], "server title", "{v}");
    }

    #[test]
    fn test_update_same_value_is_noop() {
        let fake = FakeLinear::new();
        let k = fake.add_issue("same", None, 0.0);
        let out = upd(&fake, &[&k, "--title", "same"]).unwrap();
        assert!(out.contains("unchanged"), "{out}");
    }

    #[test]
    fn test_update_state_reports_transition() {
        let fake = FakeLinear::new();
        let k = fake.add_issue("x", None, 0.0);
        let out = upd(&fake, &[&k, "--state", "Done"]).unwrap();
        assert_eq!(out, format!("✓ {k} updated: state Backlog → Done"));
    }

    #[test]
    fn test_update_due_none_sends_null() {
        let fake = FakeLinear::new();
        let k = fake.add_issue("x", None, 0.0);
        fake.state.borrow_mut().issues[0].due = Some("2027-01-15".into());
        let out = upd(&fake, &[&k, "--due", "none"]).unwrap();
        assert!(out.ends_with("due cleared"), "{out}");
        assert_eq!(fake.state.borrow().issues[0].due, None);
    }

    #[test]
    fn test_duplicate_state_error_is_actionable() {
        let fake = FakeLinear::new();
        let k = fake.add_issue("x", None, 0.0);
        let err = upd(&fake, &[&k, "--state", "Duplicate"]).unwrap_err();
        assert!(
            err.contains(&format!("lql relate {k} duplicate-of <CANONICAL>")),
            "{err}"
        );
    }

    #[test]
    fn test_update_without_changes_is_error() {
        let fake = FakeLinear::new();
        let k = fake.add_issue("x", None, 0.0);
        assert!(
            upd(&fake, &[&k])
                .unwrap_err()
                .contains("No changes specified")
        );
        assert_eq!(fake.mutation_count(), 0);
    }

    // Review finding (improve #3): `--project P` for an issue already in P
    // does not move it (unless a position is asked) and says where it is.
    #[test]
    fn test_update_project_already_there_is_not_moved() {
        let fake = FakeLinear::new();
        let p = fake.add_project("P");
        let a = fake.add_issue("a", Some(&p), 0.0);
        let b = fake.add_issue("b", Some(&p), 1.0);
        let out = upd(&fake, &[&a, "--project", "P", "--title", "a2"]).unwrap();
        assert_eq!(fake.order_of(&p), [a.clone(), b.clone()]);
        assert!(
            out.contains("updated: title") && out.contains("position 1/2"),
            "{out}"
        );
        upd(&fake, &[&a, "--project", "P", "--last"]).unwrap();
        assert_eq!(fake.order_of(&p), [b, a]);
    }
}
