use crate::cli::{RelateOpts, UnlinkOpts};
use crate::client::{Client, GraphQLClient};
use crate::commands::update::find_issue_by_identifier;
use crate::config::Config;
use crate::domain::ids::{IssueKey, IssueRef, IssueUuid, ProjectId, ProjectRef};
use crate::domain::relations::{BlockEdge, RelationArg, RelationKind, new_relation};

pub fn run(config: &Config, opts: &RelateOpts) -> Result<(), String> {
    // Si el tipo es "unlink", delegar a run_unlink
    if opts.relation_type.eq_ignore_ascii_case("unlink") {
        let unlink_opts = UnlinkOpts {
            from: opts.from.clone(),
            to: opts.to.clone(),
        };
        return run_unlink(config, &unlink_opts);
    }
    let client = Client::new(&config.auth)?;
    let (out, warning) = relate_output(&client, opts)?;
    println!("{out}");
    if let Some(w) = warning {
        crate::print_warning(&w, crate::cli::machine_mode());
    }
    Ok(())
}

fn issue_ref(issue: &serde_json::Value) -> Result<IssueRef, String> {
    Ok(IssueRef {
        key: issue["identifier"]
            .as_str()
            .ok_or("issue without identifier")?
            .parse()?,
        uuid: IssueUuid::from_linear(issue["id"].as_str().ok_or("Could not get issue UUID")?),
    })
}

/// Creates the relation; returns the confirmation and, for a block inside one
/// project whose order contradicts it, a warning with the fixing command (M7).
pub(crate) fn relate_output(
    client: &dyn GraphQLClient,
    opts: &RelateOpts,
) -> Result<(String, Option<String>), String> {
    let arg = RelationArg::parse(&opts.relation_type)?;
    let a_issue = find_issue_by_identifier(client, &opts.from)?;
    let b_issue = find_issue_by_identifier(client, &opts.to)?;
    let rel = new_relation(arg, issue_ref(&a_issue)?, issue_ref(&b_issue)?);

    let variables = serde_json::json!({
        "input": {
            "issueId": rel.from.uuid.as_str(),
            "relatedIssueId": rel.to.uuid.as_str(),
            "type": rel.kind.api_name(),
        }
    });
    let data = client.query(crate::queries::RELATION_MUTATION, variables)?;
    let success = data
        .get("issueRelationCreate")
        .and_then(|r| r.get("success"))
        .and_then(|s| s.as_bool())
        .unwrap_or(false);
    if !success {
        return Err(format!(
            "Failed to create relation {} {} {}",
            opts.from,
            arg.display(),
            opts.to
        ));
    }
    let out = format!("✓ {} {} {}", opts.from, arg.display(), opts.to);

    // Order check: only a block, only when both are in the same project.
    let same_project = a_issue["project"]["id"]
        .as_str()
        .filter(|p| Some(*p) == b_issue["project"]["id"].as_str());
    let warning = match (rel.kind, same_project) {
        (RelationKind::Blocks, Some(pid)) => {
            let project = ProjectRef {
                id: ProjectId::from_linear(pid),
                name: a_issue["project"]["name"]
                    .as_str()
                    .unwrap_or("project")
                    .to_string(),
            };
            // Advisory: the relation is already created; a read failure here
            // becomes a warning, never a failed command (a retry would duplicate it).
            match crate::order::read_order(client, &project) {
                Err(e) => Some(format!("could not check the order: {e}")),
                Ok(order) => {
                    let edge = BlockEdge {
                        blocker: rel.from.key.clone(),
                        blocked: rel.to.key.clone(),
                    };
                    match crate::order::check_order(&order, &[edge]) {
                        crate::order::OrderCheck::Consistent { .. } => None,
                        crate::order::OrderCheck::Violated(vs) => {
                            Some(crate::commands::epic::fix_line(vs.first(), None))
                        }
                    }
                }
            }
        }
        _ => None,
    };
    Ok((out, warning))
}

/// Busca el ID de una relación entre dos issues (en cualquier dirección).
fn find_relation_id(
    client: &dyn GraphQLClient,
    from_identifier: &str,
    to_identifier: &str,
) -> Result<String, String> {
    let key: IssueKey = from_identifier.parse()?;
    let variables = serde_json::json!({
        "filter": {
            "team": { "key": { "eq": key.team().as_str() } },
            "number": { "eq": key.number() }
        }
    });

    let data = client.query(crate::queries::ISSUE_RELATIONS_QUERY, variables)?;

    let issue = data
        .get("issues")
        .and_then(|i| i.get("nodes"))
        .and_then(|n| n.as_array())
        .and_then(|a| a.first())
        .ok_or_else(|| format!("Issue {from_identifier} not found"))?;

    // Buscar en relaciones directas (from → to)
    if let Some(relations) = issue
        .get("relations")
        .and_then(|r| r.get("nodes"))
        .and_then(|n| n.as_array())
    {
        for rel in relations {
            let target = rel
                .get("relatedIssue")
                .and_then(|ri| ri.get("identifier"))
                .and_then(|id| id.as_str())
                .unwrap_or("");
            if target.eq_ignore_ascii_case(to_identifier)
                && let Some(id) = rel.get("id").and_then(|id| id.as_str())
            {
                return Ok(id.to_string());
            }
        }
    }

    // Buscar en relaciones inversas (to → from, almacenada al revés)
    if let Some(inverse) = issue
        .get("inverseRelations")
        .and_then(|r| r.get("nodes"))
        .and_then(|n| n.as_array())
    {
        for rel in inverse {
            let source = rel
                .get("issue")
                .and_then(|ri| ri.get("identifier"))
                .and_then(|id| id.as_str())
                .unwrap_or("");
            if source.eq_ignore_ascii_case(to_identifier)
                && let Some(id) = rel.get("id").and_then(|id| id.as_str())
            {
                return Ok(id.to_string());
            }
        }
    }

    Err(format!(
        "No relation found between {from_identifier} and {to_identifier}"
    ))
}

pub fn run_unlink(config: &Config, opts: &UnlinkOpts) -> Result<(), String> {
    let client = Client::new(&config.auth)?;

    // Buscar la relación en ambas direcciones
    let relation_id = match find_relation_id(&client, &opts.from, &opts.to) {
        Ok(id) => id,
        Err(_) => {
            // Intentar en la dirección opuesta
            find_relation_id(&client, &opts.to, &opts.from)?
        }
    };

    let variables = serde_json::json!({ "id": relation_id });
    let data = client.query(crate::queries::RELATION_DELETE_MUTATION, variables)?;

    let success = data
        .get("issueRelationDelete")
        .and_then(|r| r.get("success"))
        .and_then(|s| s.as_bool())
        .unwrap_or(false);

    if success {
        println!("✓ Unlinked {} ↔ {}", opts.from, opts.to);
    } else {
        return Err(format!(
            "Failed to remove relation between {} and {}",
            opts.from, opts.to
        ));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_linear::FakeLinear;

    fn parse(s: &str) -> RelationArg {
        RelationArg::parse(s).unwrap()
    }

    // ERR-68..71 + AX-09 / AX-12: aliases, case and the error listing types.
    #[test]
    fn test_relation_arg_aliases_and_error() {
        assert_eq!(parse("Blocks"), RelationArg::Blocks);
        assert_eq!(parse("Blocked-By"), RelationArg::BlockedBy);
        assert_eq!(parse("blockedby"), RelationArg::BlockedBy);
        assert_eq!(parse("RELATED"), RelationArg::Related);
        assert_eq!(parse("relates"), RelationArg::Related);
        assert_eq!(parse("relates-to"), RelationArg::Related);
        let err = RelationArg::parse("depends-on").unwrap_err();
        assert!(
            err.contains("Unknown relation type")
                && err.contains("blocks, blocked-by, related, duplicate-of"),
            "{err}"
        );
    }

    // --- AX-10: `lql relate PROD-834 PROD-833 blocked-by` ---
    // Reordering happens in middleware::normalize_args (pre-clap).
    #[test]
    fn test_relate_reorder_from_to_type() {
        use crate::cli::Cli;
        use crate::middleware;
        use clap::Parser;

        let raw = vec![
            "lql".to_string(),
            "relate".to_string(),
            "PROD-834".to_string(),
            "PROD-833".to_string(),
            "blocked-by".to_string(),
        ];
        let fixed = middleware::normalize_args(&raw).expect("should reorder");
        let cli = Cli::try_parse_from(&fixed).unwrap();
        if let crate::cli::Command::Relate(opts) = cli.command {
            assert_eq!(parse(&opts.relation_type), RelationArg::BlockedBy);
            assert_eq!(opts.from, "PROD-834");
            assert_eq!(opts.to, "PROD-833");
        } else {
            panic!("Expected Relate command");
        }
    }

    fn opts(a: &str, t: &str, b: &str) -> RelateOpts {
        RelateOpts {
            from: a.into(),
            relation_type: t.into(),
            to: b.into(),
        }
    }

    #[test]
    fn test_relate_blocked_by_and_duplicate_of_directions() {
        let fake = FakeLinear::new();
        let a = fake.add_issue("a", None, 1.0);
        let b = fake.add_issue("b", None, 2.0);
        relate_output(&fake, &opts(&a, "blocked-by", &b)).unwrap();
        relate_output(&fake, &opts(&a, "duplicate-of", &b)).unwrap();
        let s = fake.state.borrow();
        let rels: Vec<(String, String, String)> = s
            .relations
            .iter()
            .map(|r| (r.kind.clone(), r.from.clone(), r.to.clone()))
            .collect();
        drop(s);
        assert_eq!(
            rels,
            vec![
                ("blocks".into(), fake.uuid_of(&b), fake.uuid_of(&a)),
                ("duplicate".into(), fake.uuid_of(&a), fake.uuid_of(&b)),
            ]
        );
    }

    #[test]
    fn test_relate_order_check_failure_is_a_warning() {
        use crate::fake_linear::Fault;
        let fake = FakeLinear::new();
        let p = fake.add_project("P");
        let blocked = fake.add_issue("blocked", Some(&p), 1.0);
        let blocker = fake.add_issue("blocker", Some(&p), 2.0);
        fake.fault(
            "projectOrder",
            Fault::Error("Linear API server error (500)".into()),
        );
        let (out, warning) = relate_output(&fake, &opts(&blocker, "blocks", &blocked)).unwrap();
        assert!(out.starts_with('✓'));
        assert!(warning.unwrap().contains("could not check the order"));
    }

    #[test]
    fn test_relate_warns_when_order_violated() {
        let fake = FakeLinear::new();
        let p = fake.add_project("P");
        let blocked = fake.add_issue("blocked", Some(&p), 1.0);
        let blocker = fake.add_issue("blocker", Some(&p), 2.0);
        let (out, warning) = relate_output(&fake, &opts(&blocker, "blocks", &blocked)).unwrap();
        assert!(out.starts_with('✓'), "{out}");
        let w = warning.expect("a warning");
        assert!(
            w.contains(&format!("lql epic move <EPIC> {blocked} --after {blocker}")),
            "{w}"
        );
        // Consistent order: no warning.
        let (_, none) = relate_output(&fake, &opts(&blocked, "related", &blocker)).unwrap();
        assert!(none.is_none());
        let (_, none) = relate_output(&fake, &opts(&blocked, "blocked-by", &blocker)).unwrap();
        assert!(none.is_some(), "blocked-by is the same block, same warning");
    }
}
