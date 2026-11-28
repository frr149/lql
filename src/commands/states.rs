//! `lql states --team <T>`: the team's workflow states and their type.

use crate::cli::StatesOpts;
use crate::client::{Client, GraphQLClient, LinearMeta};
use crate::config::Config;

pub fn run(config: &Config, opts: &StatesOpts) -> Result<(), String> {
    let client = Client::new(&config.auth)?;
    let cwd = std::env::current_dir().map_err(|e| format!("Could not get cwd: {e}"))?;
    let (team, _, _, _) = config.resolve_team(opts.team.as_deref(), &cwd)?;
    println!("{}", states_output(&client, &team, opts.json)?);
    Ok(())
}

pub(crate) fn states_output(
    client: &dyn GraphQLClient,
    team: &str,
    json: bool,
) -> Result<String, String> {
    let meta = LinearMeta::fetch(client)?;
    let team = meta.find_team(team)?;
    let rows: Vec<serde_json::Value> = team
        .states
        .iter()
        .map(|s| serde_json::json!({"name": s.name, "type": s.state_type.as_str()}))
        .collect();
    if json {
        return Ok(serde_json::to_string(&rows).unwrap_or_default());
    }
    toon_format::encode_default(&rows).map_err(|e| format!("Error encoding TOON: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_linear::FakeLinear;

    #[test]
    fn test_states_lists_names_and_types() {
        let fake = FakeLinear::new();
        let out = states_output(&fake, "XA", false).unwrap();
        assert!(out.starts_with("[6]{name,type}:"), "{out}");
        assert!(out.contains("Duplicate,duplicate"), "{out}");
        assert!(states_output(&fake, "NOPE", false).is_err());
    }
}
