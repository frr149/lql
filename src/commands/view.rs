use crate::cli::{CommentsOpts, ViewOpts};
use crate::client::{Client, GraphQLClient};
use crate::commands::update::find_issue_by_identifier;
use crate::config::Config;
use crate::format;

pub fn run(config: &Config, opts: &ViewOpts) -> Result<(), String> {
    let client = Client::new(&config.auth)?;
    println!("{}", view_output(&client, opts)?);
    Ok(())
}

/// The whole `view` output, without I/O.
pub(crate) fn view_output(client: &dyn GraphQLClient, opts: &ViewOpts) -> Result<String, String> {
    let issue = find_issue_by_identifier(client, &opts.issue_id)?;
    // Parsed once, here: fails loud on a relation type outside the schema.
    let edges = crate::domain::relations::edges_from_node(&issue)?;
    Ok(if opts.json {
        serde_json::to_string_pretty(&issue).unwrap_or_default()
    } else if opts.comments {
        format::format_comments(&issue)
    } else {
        format::format_view(&issue, &edges)
    })
}

pub fn run_comments(config: &Config, opts: &CommentsOpts) -> Result<(), String> {
    let client = Client::new(&config.auth)?;
    let issue = find_issue_by_identifier(&client, &opts.issue_id)?;

    if opts.json {
        let comments = issue
            .get("comments")
            .and_then(|c| c.get("nodes"))
            .cloned()
            .unwrap_or(serde_json::json!([]));
        println!(
            "{}",
            serde_json::to_string_pretty(&comments).unwrap_or_default()
        );
    } else {
        println!("{}", format::format_comments(&issue));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_linear::FakeLinear;

    fn opts(id: &str) -> ViewOpts {
        ViewOpts {
            issue_id: id.into(),
            comments: false,
            json: false,
        }
    }

    // AX-14 (28-nov): `lql view` of an issue blocked by two others showed only
    // `Relations: related …` — the inverse side was never fetched.
    #[test]
    fn test_view_shows_inverse_blocked_by() {
        let fake = FakeLinear::new();
        let a = fake.add_issue("a", None, 1.0);
        let b = fake.add_issue("b", None, 2.0);
        let c = fake.add_issue("c", None, 3.0);
        fake.add_relation(&a, "blocks", &b);
        fake.add_relation(&c, "related", &b);
        let out_b = view_output(&fake, &opts(&b)).unwrap();
        assert!(out_b.contains(&format!("Blocked by: {a}")), "{out_b}");
        assert!(out_b.contains(&format!("Related: {c}")), "{out_b}");
        let out_a = view_output(&fake, &opts(&a)).unwrap();
        assert!(out_a.contains(&format!("Blocks: {b}")), "{out_a}");
    }

    #[test]
    fn test_view_json_has_inverse_relations() {
        let fake = FakeLinear::new();
        let a = fake.add_issue("a", None, 1.0);
        let b = fake.add_issue("b", None, 2.0);
        fake.add_relation(&a, "blocks", &b);
        let mut o = opts(&b);
        o.json = true;
        let v: serde_json::Value = serde_json::from_str(&view_output(&fake, &o).unwrap()).unwrap();
        assert_eq!(
            v["inverseRelations"]["nodes"][0]["issue"]["identifier"],
            a.as_str()
        );
    }
}
