use crate::cli::{self, CreateOpts};
use crate::client::{Client, GraphQLClient, LinearMeta};
use crate::config::Config;
use crate::format;
use std::io::{IsTerminal, Read};

pub fn run(config: &Config, opts: &CreateOpts) -> Result<(), String> {
    let cwd = std::env::current_dir().map_err(|e| format!("Could not get cwd: {e}"))?;
    let client = Client::new(&config.auth)?;
    println!("{}", create_output(&client, config, opts, &cwd)?);
    Ok(())
}

/// The whole `create`, without I/O on stdout.
pub(crate) fn create_output(
    client: &dyn GraphQLClient,
    config: &Config,
    opts: &CreateOpts,
    cwd: &std::path::Path,
) -> Result<String, String> {
    let meta = LinearMeta::fetch(client)?;

    // Resolver team/project/label
    let title = opts.resolved_title()?;
    let (team_key, ctx_project, ctx_label, team_source) =
        config.resolve_team(opts.team.as_deref(), cwd)?;
    if team_source == crate::config::TeamSource::Default {
        crate::print_warning(
            &crate::config::team_fallback_warning(&team_key),
            crate::cli::machine_mode(),
        );
    }
    let team = meta.find_team(&team_key)?;

    // Construir input de la mutación
    let mut input = serde_json::json!({
        "title": title,
        "teamId": team.id,
    });

    // Descripción: inline > fichero > stdin
    let description = get_description(opts)?;
    if let Some(desc) = description {
        input["description"] = serde_json::json!(desc);
    }

    // Estado
    if let Some(ref state_str) = opts.state {
        let state = meta.find_state_for_mutation(team, state_str, &config.state_aliases)?;
        input["stateId"] = serde_json::json!(state.id);
    }

    // Prioridad
    if let Some(ref prio) = opts.priority {
        let p = cli::normalize_priority(prio, &config.priority_aliases)?;
        input["priority"] = serde_json::json!(p);
    }

    // Proyecto: explicit > context-map
    let project_name = opts.project.as_deref().or(ctx_project.as_deref());
    let mut project_ref = None;
    if let Some(name) = project_name {
        let project = meta.find_project(team, name)?;
        input["projectId"] = serde_json::json!(project.id);
        project_ref = Some(crate::domain::ids::ProjectRef {
            id: crate::domain::ids::ProjectId::from_linear(project.id.clone()),
            name: project.name.clone(),
        });
    }
    // Position (D2): resolved once here; a position without a project is an
    // error before any request.
    let explicit_target = opts.position.target();
    if project_ref.is_none() && explicit_target.is_some() {
        return Err("--first/--last/--after/--before need a project (--project, a context-map project, or lql epic add)".into());
    }
    let target = explicit_target.unwrap_or(crate::order::Target::Last);

    // Labels: explicit > context-map
    let label_names: Vec<String> = if let Some(ref labels) = opts.label {
        labels.clone()
    } else if let Some(ref ctx_l) = ctx_label {
        vec![ctx_l.clone()]
    } else {
        vec![]
    };

    if !label_names.is_empty() {
        let mut label_ids = Vec::new();
        for name in &label_names {
            let label = meta.find_label_for_team(team, name)?;
            label_ids.push(serde_json::json!(label.id));
        }
        input["labelIds"] = serde_json::json!(label_ids);
    }

    // Due date
    if let Some(ref due) = opts.due {
        let date = parse_due_date(due)?;
        input["dueDate"] = serde_json::json!(date);
    }

    // Detección de duplicados
    if !opts.force {
        check_duplicates(client, title)?;
    }

    // Crear (con posición confirmada si hay proyecto)
    let (issue, placement) = match &project_ref {
        Some(project) => {
            let (node, report) = crate::order::create_at(client, project, input, &target)?;
            (node, crate::order::Placement::Placed(report))
        }
        None => {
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
            (node, crate::order::Placement::NoProject)
        }
    };

    Ok(format_created_with(&issue, &placement, opts.json))
}

/// Success output; with a project, always the confirmed position (M5).
pub(crate) fn format_created_with(
    issue: &serde_json::Value,
    placement: &crate::order::Placement,
    json: bool,
) -> String {
    use crate::order::Placement;
    if json {
        let mut v: serde_json::Value =
            serde_json::from_str(&format::format_issue_json(issue)).unwrap_or_default();
        if let Placement::Placed(report) = placement
            && let (Some(obj), serde_json::Value::Object(pos)) =
                (v.as_object_mut(), report.to_json())
        {
            obj.extend(pos);
        }
        v.to_string()
    } else {
        match placement {
            Placement::NoProject => format::format_created(issue),
            Placement::Placed(report) => {
                format!("{}\n  {}", format::format_created(issue), report.line())
            }
        }
    }
}

fn get_description(opts: &CreateOpts) -> Result<Option<String>, String> {
    get_description_from_args(opts.description.as_ref(), opts.description_file.as_ref())
}

/// Rejects passing both `--description` and `--description-file`. Shared by
/// `create`, `project create` and `project update` so none of them silently
/// drops one source (semantic honesty).
pub fn reject_conflicting_description_sources(
    description: Option<&String>,
    description_file: Option<&String>,
) -> Result<(), String> {
    if description.is_some() && description_file.is_some() {
        return Err("--description and --description-file are mutually exclusive".to_string());
    }
    Ok(())
}

/// Body for an UPDATE: only what was asked for. stdin is read only with an
/// explicit `--description-file -`; never implicitly, because a piped stdin
/// would silently replace the body (and blocks forever on an open pipe).
pub fn explicit_body_from_args(
    description: Option<&String>,
    description_file: Option<&String>,
) -> Result<Option<String>, String> {
    if let Some(desc) = description {
        return Ok(Some(desc.clone()));
    }
    match description_file.map(String::as_str) {
        Some("-") => {
            let mut buf = String::new();
            std::io::stdin()
                .read_to_string(&mut buf)
                .map_err(|e| format!("Could not read from stdin: {e}"))?;
            Ok(Some(buf))
        }
        Some(path) => std::fs::read_to_string(path)
            .map(Some)
            .map_err(|e| format!("Could not read description file {path}: {e}")),
        None => Ok(None),
    }
}

pub fn get_description_from_args(
    description: Option<&String>,
    description_file: Option<&String>,
) -> Result<Option<String>, String> {
    // Inline
    if let Some(desc) = description {
        return Ok(Some(desc.clone()));
    }

    // Fichero
    if let Some(path) = description_file {
        let content = std::fs::read_to_string(path)
            .map_err(|e| format!("Could not read description file {path}: {e}"))?;
        return Ok(Some(content));
    }

    // stdin (solo si no es TTY)
    if !atty_stdin() {
        let mut buf = String::new();
        std::io::stdin()
            .read_to_string(&mut buf)
            .map_err(|e| format!("Could not read from stdin: {e}"))?;
        if !buf.is_empty() {
            return Ok(Some(buf));
        }
    }

    Ok(None)
}

/// Comprueba si stdin es un TTY
fn atty_stdin() -> bool {
    std::io::stdin().is_terminal()
}

fn check_duplicates(client: &dyn GraphQLClient, title: &str) -> Result<(), String> {
    let variables = serde_json::json!({
        "term": title,
        "first": 5,
    });

    if let Ok(data) = client.query(crate::queries::SEARCH_QUERY, variables)
        && let Some(nodes) = data
            .get("searchIssues")
            .and_then(|s| s.get("nodes"))
            .and_then(|n| n.as_array())
    {
        let similar: Vec<String> = nodes
            .iter()
            .filter_map(|n| {
                let id = n.get("identifier")?.as_str()?;
                let t = n.get("title")?.as_str()?;
                let state_type = n
                    .get("state")
                    .and_then(|s| s.get("type"))
                    .and_then(|t| t.as_str())
                    .unwrap_or("");
                // Solo advertir de issues activas
                if crate::domain::status::StateType::from_linear(state_type).is_closed() {
                    return None;
                }
                Some(format!("  {id} \"{t}\""))
            })
            .collect();

        if !similar.is_empty() {
            eprintln!("⚠ Similar issues found:");
            for s in &similar {
                eprintln!("{s}");
            }
            eprintln!("Creating anyway. Use --force to skip this check.");
        }
    }
    // Si la búsqueda falla, no bloquear la creación
    Ok(())
}

/// Wrapper público para que update.rs pueda usarlo
pub fn parse_due_date_pub(input: &str) -> Result<String, String> {
    parse_due_date(input)
}

/// Parsea una fecha de due date (ISO, relativa, +Nd)
fn parse_due_date(input: &str) -> Result<String, String> {
    use chrono::{Datelike, NaiveDate, Utc, Weekday};

    let today = Utc::now().date_naive();

    // ISO date
    if let Ok(date) = NaiveDate::parse_from_str(input, "%Y-%m-%d") {
        return Ok(date.format("%Y-%m-%d").to_string());
    }

    // +Nd (relative days)
    if let Some(rest) = input.strip_prefix('+') {
        if let Some(days_str) = rest.strip_suffix('d')
            && let Ok(days) = days_str.parse::<i64>()
        {
            let date = today + chrono::Duration::days(days);
            return Ok(date.format("%Y-%m-%d").to_string());
        }
        // +Nw (weeks)
        if let Some(weeks_str) = rest.strip_suffix('w')
            && let Ok(weeks) = weeks_str.parse::<i64>()
        {
            let date = today + chrono::Duration::weeks(weeks);
            return Ok(date.format("%Y-%m-%d").to_string());
        }
    }

    // Day names (próximo día de la semana)
    let weekday = match input.to_lowercase().as_str() {
        "monday" | "mon" => Some(Weekday::Mon),
        "tuesday" | "tue" => Some(Weekday::Tue),
        "wednesday" | "wed" => Some(Weekday::Wed),
        "thursday" | "thu" => Some(Weekday::Thu),
        "friday" | "fri" => Some(Weekday::Fri),
        "saturday" | "sat" => Some(Weekday::Sat),
        "sunday" | "sun" => Some(Weekday::Sun),
        _ => None,
    };

    if let Some(target) = weekday {
        let current = today.weekday();
        let days_ahead =
            (target.num_days_from_monday() as i64 - current.num_days_from_monday() as i64 + 7) % 7;
        let days_ahead = if days_ahead == 0 { 7 } else { days_ahead };
        let date = today + chrono::Duration::days(days_ahead);
        return Ok(date.format("%Y-%m-%d").to_string());
    }

    // "tomorrow"
    if input.eq_ignore_ascii_case("tomorrow") {
        let date = today + chrono::Duration::days(1);
        return Ok(date.format("%Y-%m-%d").to_string());
    }

    Err(format!(
        "Could not parse due date \"{input}\". Use: YYYY-MM-DD, +7d, +2w, friday, tomorrow"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_linear::{FakeLinear, Fault};

    #[test]
    fn test_parse_due_date_iso() {
        assert_eq!(parse_due_date("2026-04-01").unwrap(), "2026-04-01");
    }

    #[test]
    fn test_parse_due_date_relative_days() {
        let result = parse_due_date("+7d").unwrap();
        // Debe ser una fecha válida 7 días desde hoy
        let date = chrono::NaiveDate::parse_from_str(&result, "%Y-%m-%d").unwrap();
        let today = chrono::Utc::now().date_naive();
        assert_eq!((date - today).num_days(), 7);
    }

    #[test]
    fn test_parse_due_date_weekday() {
        use chrono::Datelike;
        let result = parse_due_date("friday").unwrap();
        let date = chrono::NaiveDate::parse_from_str(&result, "%Y-%m-%d").unwrap();
        assert_eq!(date.weekday(), chrono::Weekday::Fri);
    }

    #[test]
    fn test_parse_due_date_invalid() {
        assert!(parse_due_date("not-a-date").is_err());
    }

    #[test]
    fn test_parse_due_date_tomorrow() {
        let result = parse_due_date("tomorrow").unwrap();
        let date = chrono::NaiveDate::parse_from_str(&result, "%Y-%m-%d").unwrap();
        let tomorrow = chrono::Utc::now().date_naive() + chrono::Duration::days(1);
        assert_eq!(date, tomorrow);
    }

    #[test]
    fn test_parse_due_date_weeks() {
        let result = parse_due_date("+2w").unwrap();
        let date = chrono::NaiveDate::parse_from_str(&result, "%Y-%m-%d").unwrap();
        let expected = chrono::Utc::now().date_naive() + chrono::Duration::weeks(2);
        assert_eq!(date, expected);
    }

    // --- ERR-39..45: Escapado seguro con serde ---

    // ERR-39: descripción con comillas dobles
    #[test]
    fn test_escape_double_quotes() {
        let desc = r#"El campo "title" no se escapa"#;
        let json = serde_json::json!({"description": desc});
        let serialized = serde_json::to_string(&json).unwrap();
        // serde escapa las comillas correctamente
        assert!(serialized.contains(r#"\"title\""#));
        // Y se deserializa al valor original
        let parsed: serde_json::Value = serde_json::from_str(&serialized).unwrap();
        assert_eq!(parsed["description"].as_str().unwrap(), desc);
    }

    // ERR-40: descripción con backticks
    #[test]
    fn test_escape_backticks() {
        let desc = "Usar `json.dumps()` para escapar";
        let json = serde_json::json!({"description": desc});
        let serialized = serde_json::to_string(&json).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&serialized).unwrap();
        assert_eq!(parsed["description"].as_str().unwrap(), desc);
    }

    // ERR-41: descripción con newlines
    #[test]
    fn test_escape_newlines() {
        let desc = "## Problema\n\nEl token expira.\n\n## Fix\n\nDetectar expiración.";
        let json = serde_json::json!({"description": desc});
        let serialized = serde_json::to_string(&json).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&serialized).unwrap();
        assert_eq!(parsed["description"].as_str().unwrap(), desc);
    }

    // ERR-42: descripción con $variables (no expandidas)
    #[test]
    fn test_escape_dollar_variables() {
        let desc = "Set $PATH to include ~/.local/bin";
        let json = serde_json::json!({"description": desc});
        let serialized = serde_json::to_string(&json).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&serialized).unwrap();
        assert_eq!(parsed["description"].as_str().unwrap(), desc);
    }

    // ERR-43: descripción con backslashes
    #[test]
    fn test_escape_backslashes() {
        let desc = r"Regex: \d+\.\d+";
        let json = serde_json::json!({"description": desc});
        let serialized = serde_json::to_string(&json).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&serialized).unwrap();
        assert_eq!(parsed["description"].as_str().unwrap(), desc);
    }

    // ERR-44: descripción con emojis y unicode
    #[test]
    fn test_escape_unicode_emoji() {
        let desc = "⚠️ Error en producción — 日本語テスト";
        let json = serde_json::json!({"description": desc});
        let serialized = serde_json::to_string(&json).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&serialized).unwrap();
        assert_eq!(parsed["description"].as_str().unwrap(), desc);
    }

    // ERR-45: heredoc con comillas, backticks y $variables mezclados
    #[test]
    fn test_escape_mixed_special_chars() {
        let desc =
            "## Problema\nEl campo \"title\" tiene `backticks` y $variables.\nPath: C:\\Users\\foo";
        let json = serde_json::json!({"description": desc});
        let serialized = serde_json::to_string(&json).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&serialized).unwrap();
        assert_eq!(parsed["description"].as_str().unwrap(), desc);
    }

    // Verificar que la query GraphQL completa con variables es JSON válido
    #[test]
    fn test_full_graphql_body_valid_json() {
        let title = r#"Fix "auth" token's $refresh — ¡urgente!"#;
        let desc = "## Steps\n1. Check `expiresAt`\n2. Set $PATH\n3. Regex: \\d+\n\n> Quote with \"double quotes\"";

        let variables = serde_json::json!({
            "input": {
                "title": title,
                "description": desc,
                "teamId": "some-uuid",
                "priority": 1,
            }
        });

        let body = serde_json::json!({
            "query": "mutation($input: IssueCreateInput!) { issueCreate(input: $input) { success } }",
            "variables": variables,
        });

        // El body completo debe ser JSON válido
        let serialized = serde_json::to_string(&body).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&serialized).unwrap();

        // Los valores deben sobrevivir el round-trip
        assert_eq!(
            parsed["variables"]["input"]["title"].as_str().unwrap(),
            title
        );
        assert_eq!(
            parsed["variables"]["input"]["description"]
                .as_str()
                .unwrap(),
            desc
        );
    }

    // --- ERR-72/73: Duplicate detection con mock ---

    fn fake_with(title: &str, done: bool) -> FakeLinear {
        let fake = FakeLinear::new();
        fake.add_issue(title, None, 0.0);
        if done {
            fake.state.borrow_mut().issues[0].state = "state-XA-done".into();
        }
        fake
    }

    // ERR-72: duplicados encontrados genera warning (no error)
    #[test]
    fn test_check_duplicates_found() {
        let client = fake_with("OAuth token refresh", false);
        // check_duplicates siempre devuelve Ok — solo emite warning a stderr
        let result = check_duplicates(&client, "OAuth token refresh");
        assert!(result.is_ok());
    }

    // ERR-72b: duplicados completados no generan warning
    #[test]
    fn test_check_duplicates_completed_ignored() {
        let client = fake_with("OAuth token refresh", true);
        assert!(check_duplicates(&client, "OAuth token refresh").is_ok());
    }

    // ERR-73: si la búsqueda falla, no bloquea la creación
    #[test]
    fn test_check_duplicates_search_error_does_not_block() {
        let client = FakeLinear::new();
        client.fault("searchIssues", Fault::Error("Connection error".to_string()));
        assert!(check_duplicates(&client, "Some title").is_ok());
    }

    // Sin duplicados
    #[test]
    fn test_check_duplicates_none_found() {
        let client = FakeLinear::new();
        assert!(check_duplicates(&client, "Unique title").is_ok());
    }

    // --- T05: position on create / epic add / update --project -----------

    use crate::cli::{Cli, Command};
    use clap::Parser;

    fn create_opts(args: &[&str]) -> CreateOpts {
        let mut argv = vec!["lql", "create", "-d", "desc", "--force", "--team", "XA"];
        argv.extend_from_slice(args);
        match Cli::try_parse_from(argv).unwrap().command {
            Command::Create(c) => c,
            _ => unreachable!(),
        }
    }

    /// The 28-nov epic (17 issues, real sortOrders, anonymized).
    fn epic_like_28nov() -> (FakeLinear, String, Vec<String>) {
        let f =
            crate::fixtures::Fixture::<crate::fixtures::Anonymized>::load("epic_order_28nov.json");
        let fake = FakeLinear::new();
        let (_, p) = fake.add_epic("P");
        let keys = f.json()["response"]["issues"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| fake.add_issue("x", Some(&p), n["sortOrder"].as_f64().unwrap()))
            .collect();
        (fake, p, keys)
    }

    fn run_create(fake: &FakeLinear, args: &[&str]) -> Result<String, String> {
        create_output(
            fake,
            &Config::default(),
            &create_opts(args),
            std::path::Path::new("/"),
        )
    }

    fn created_key(out: &str) -> String {
        out.split_whitespace().nth(1).unwrap().to_string()
    }

    // Known bug, kept red on purpose (run with `cargo test -- --ignored`). 26-dec-2026: `lql create --project
    // 02e84154f4e1` failed with «Project not found» while `lql epic link` takes a slugId, UUID, name or URL.
    // `create --project` must accept the same references as the rest of lql.
    #[test]
    #[ignore = "BUG TOOL-313: create --project only accepts the project name"]
    fn test_create_project_accepts_the_slug_id() {
        let fake = FakeLinear::new();
        let id = fake.add_project("Some project");
        let slug = fake
            .state
            .borrow()
            .projects
            .iter()
            .find(|p| p.id == id)
            .unwrap()
            .slug
            .clone();
        let out = run_create(&fake, &["X", "--project", &slug]);
        assert!(out.is_ok(), "create --project <slugId> must work: {out:?}");
    }

    // AX-16 (27-nov): eight issues created with --project went to the top
    // while the agent reported "at the end". Without flags, the end; and the
    // output says where, read back.
    #[test]
    fn test_create_with_project_defaults_to_last() {
        let (fake, p, keys) = epic_like_28nov();
        let out = run_create(&fake, &["X", "--project", "P"]).unwrap();
        let key = created_key(&out);
        assert_eq!(fake.order_of(&p).last(), Some(&key));
        let last_before = fake.order_of(&p)[16].clone();
        assert!(
            out.contains(&format!(
                "project \"P\": position 18/18 (last; after {last_before})"
            )),
            "{out}"
        );
        assert_eq!(keys.len(), 17);
    }

    #[test]
    fn test_create_first_flag() {
        let (fake, p, _) = epic_like_28nov();
        let out = run_create(&fake, &["X", "--project", "P", "--first"]).unwrap();
        assert_eq!(fake.order_of(&p)[0], created_key(&out));
        assert!(out.contains("position 1/18 (first;"), "{out}");
    }

    #[test]
    fn test_create_after_anchor() {
        let (fake, p, _) = epic_like_28nov();
        let anchor = fake.order_of(&p)[9].clone();
        let out = run_create(&fake, &["X", "--project", "P", "--after", &anchor]).unwrap();
        assert_eq!(fake.order_of(&p)[10], created_key(&out));
        assert!(
            out.contains(&format!("position 11/18 (after {anchor};")),
            "{out}"
        );
    }

    #[test]
    fn test_create_corrects_ignored_sort_order() {
        let (fake, p, _) = epic_like_28nov();
        fake.adverse(|a| a.ignore_create_sort_order = true);
        let out = run_create(&fake, &["X", "--project", "P"]).unwrap();
        assert_eq!(fake.order_of(&p).last(), Some(&created_key(&out)));
        assert!(out.contains("position 18/18"), "{out}");
        assert!(
            fake.calls().iter().filter(|c| *c == "issueUpdate").count() == 1,
            "one corrective move"
        );
    }

    #[test]
    fn test_create_reports_server_position_not_plan() {
        let (fake, p, _) = epic_like_28nov();
        // Linear ignores the create's sortOrder and shifts the correction far up.
        fake.adverse(|a| {
            a.ignore_create_sort_order = true;
            a.store_sort_order_offset = Some(-1.0e9);
        });
        let out = run_create(&fake, &["X", "--project", "P"]).unwrap();
        assert_eq!(fake.order_of(&p)[0], created_key(&out));
        assert!(
            out.contains("position 1/18"),
            "the output is the re-read, not the plan: {out}"
        );
    }

    #[test]
    fn test_create_reread_failure_says_it_was_created() {
        let (fake, _, _) = epic_like_28nov();
        // The planning read works; the re-read after issueCreate fails.
        fake.adverse(|a| a.fail_root_after = Some(("projectOrder".into(), 1)));
        let err = run_create(&fake, &["X", "--project", "P"]).unwrap_err();
        assert!(
            err.starts_with("created XA-18, but its position could not be confirmed"),
            "{err}"
        );
        assert!(err.contains("Do not create it again"), "{err}");
    }

    #[test]
    fn test_position_flags_without_project_error() {
        let fake = FakeLinear::new();
        let err = run_create(&fake, &["X", "--first"]).unwrap_err();
        assert!(err.contains("need a project"), "{err}");
        assert_eq!(fake.mutation_count(), 0);
    }

    #[test]
    fn test_create_json_has_position() {
        let (fake, _, _) = epic_like_28nov();
        let out = run_create(&fake, &["X", "--project", "P", "--json"]).unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(
            (v["position"].as_u64(), v["position_of"].as_u64()),
            (Some(18), Some(18))
        );
        assert!(
            v["after"].is_string() && v["before"].is_null() && v["sort_order"].is_number(),
            "{v}"
        );
    }

    #[test]
    fn test_update_project_places_last_not_stale_sort_order() {
        // The 27-nov case: an issue with an old sortOrder (-75503) moved in
        // with update --project kept it and landed at the bottom by accident;
        // one with a very negative one would land at the top.
        let (fake, p, _) = epic_like_28nov();
        let stale = fake.add_issue("old", None, -9.9e9);
        let opts = match Cli::try_parse_from(["lql", "update", &stale, "--project", "P"])
            .unwrap()
            .command
        {
            Command::Update(u) => u,
            _ => unreachable!(),
        };
        let out = crate::commands::update::update_output(&fake, &Config::default(), &opts).unwrap();
        assert_eq!(fake.order_of(&p).last(), Some(&stale));
        assert!(out.contains("position 18/18 (last;"), "{out}");
    }

    #[test]
    fn test_epic_add_block_contiguous_in_argument_order() {
        let fake = FakeLinear::new();
        let (epic, p) = fake.add_epic("E");
        let x = fake.add_issue("x", Some(&p), 0.0);
        let a = fake.add_issue("a", None, 5.0e9);
        let b = fake.add_issue("b", None, -5.0e9);
        let opts = match Cli::try_parse_from(["lql", "epic", "add", &epic, &b, &a])
            .unwrap()
            .command
        {
            Command::Epic(e) => match e.action {
                crate::cli::EpicAction::Add(o) => o,
                _ => unreachable!(),
            },
            _ => unreachable!(),
        };
        let out = crate::commands::epic::add_output(&fake, &opts).unwrap();
        assert_eq!(fake.order_of(&p), [x, b.clone(), a.clone()]);
        assert!(
            out.contains(&format!(
                "{a}: project \"E\": position 3/3 (last; after {b})"
            )),
            "{out}"
        );
    }

    // Review finding (improve #1): `epic add` of an issue already in the epic
    // must not move it (the query lacked project.id, so it never matched).
    #[test]
    fn test_epic_add_already_assigned_is_not_moved() {
        let fake = FakeLinear::new();
        let (epic, p) = fake.add_epic("E");
        let a = fake.add_issue("a", Some(&p), 0.0);
        let b = fake.add_issue("b", Some(&p), 1.0);
        let opts = match Cli::try_parse_from(["lql", "epic", "add", &epic, &a])
            .unwrap()
            .command
        {
            Command::Epic(e) => match e.action {
                crate::cli::EpicAction::Add(o) => o,
                _ => unreachable!(),
            },
            _ => unreachable!(),
        };
        let out = crate::commands::epic::add_output(&fake, &opts).unwrap();
        assert_eq!(fake.order_of(&p), [a.clone(), b]);
        assert!(
            out.contains(&format!("Already assigned: {a}")) && out.contains("assigned 0 issues"),
            "{out}"
        );
        assert_eq!(fake.mutation_count(), 0);
    }

    use proptest::prelude::*;
    proptest! {
        #![proptest_config(ProptestConfig::with_cases(16))]
        #[test]
        fn prop_append_monotonic(n in 1usize..6) {
            let fake = FakeLinear::new();
            let (_, p) = fake.add_epic("P");
            fake.add_issue("seed", Some(&p), 0.0);
            let mut created = Vec::new();
            for _ in 0..n {
                created.push(created_key(&run_create(&fake, &["X", "--project", "P"]).unwrap()));
            }
            prop_assert_eq!(&fake.order_of(&p)[1..], &created[..]);
        }
    }

    // An update without --description/--description-file never touches the
    // body, whatever stdin holds (it used to block on an open pipe and would
    // have replaced the body with piped input).
    #[test]
    fn test_update_body_is_never_read_implicitly() {
        assert_eq!(explicit_body_from_args(None, None), Ok(None));
        let d = "x".to_string();
        assert_eq!(
            explicit_body_from_args(Some(&d), None),
            Ok(Some("x".into()))
        );
    }

    // 28-nov: Linear gave its Duplicate state a type of its own, `duplicate`,
    // and every command that loads the teams failed (create among them).
    #[test]
    fn test_create_in_team_with_duplicate_state_type() {
        let fake = FakeLinear::new();
        assert!(
            fake.state.borrow().teams[0]
                .states
                .iter()
                .any(|s| s.kind == "duplicate")
        );
        let out = run_create(&fake, &["X"]).unwrap();
        assert!(out.contains(" created ["), "{out}");
    }

    // A state type Linear adds later must not take down a command that does
    // not use that state.
    #[test]
    fn test_create_survives_unknown_state_type() {
        let fake = FakeLinear::new();
        fake.state.borrow_mut().teams[0]
            .states
            .push(crate::fake_linear::FakeState {
                id: "state-XA-limbo".into(),
                name: "Limbo".into(),
                kind: "limbo".into(),
            });
        let out = run_create(&fake, &["X"]).unwrap();
        assert!(out.contains(" created ["), "{out}");
    }
}
