use crate::cli::RawOpts;
use crate::client::{Client, GraphQLClient};
use crate::config::Config;

pub fn run(config: &Config, opts: &RawOpts) -> Result<(), String> {
    let client = Client::new(&config.auth)?;
    let (stdout, entry) = raw_output(&client, opts)?;
    println!("{stdout}");
    // Advice goes to stderr only: stdout stays pure JSON.
    if std::env::var_os("LQL_RAW_QUIET").is_none() {
        eprintln!("{}", crate::domain::raw::hint(entry.need));
    }
    if let Some(dir) = dirs::home_dir().map(|h| h.join(".local/share/lql")) {
        // Never fatal: the log is for measuring gaps, not for running raw.
        let _ = append_log(&dir, &entry);
    }
    Ok(())
}

/// Appends one `RawLogEntry` (no values, by type) to `<dir>/raw.jsonl`.
pub(crate) fn append_log(
    dir: &std::path::Path,
    entry: &crate::domain::raw::RawLogEntry,
) -> std::io::Result<()> {
    use std::io::Write;
    std::fs::create_dir_all(dir)?;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("raw.jsonl"))?;
    writeln!(
        f,
        "{}",
        serde_json::to_string(entry).map_err(std::io::Error::other)?
    )
}

/// Runs the query; returns the JSON for stdout and the log entry.
pub(crate) fn raw_output(
    client: &dyn GraphQLClient,
    opts: &RawOpts,
) -> Result<(String, crate::domain::raw::RawLogEntry), String> {
    // Obtener query: inline > fichero
    let query = if let Some(ref q) = opts.query {
        q.clone()
    } else if let Some(ref path) = opts.file {
        std::fs::read_to_string(path)
            .map_err(|e| format!("Could not read query file {path}: {e}"))?
    } else {
        return Err(
            "No query provided. Use: lql raw 'query { ... }' or --file query.graphql".to_string(),
        );
    };

    // Construir variables
    let mut variables = serde_json::json!({});

    // --vars-file
    if let Some(ref path) = opts.vars_file {
        let content = std::fs::read_to_string(path)
            .map_err(|e| format!("Could not read vars file {path}: {e}"))?;
        variables = serde_json::from_str(&content)
            .map_err(|e| format!("Invalid JSON in vars file {path}: {e}"))?;
    }

    // --var key=value (se mergean sobre vars_file)
    if let Some(ref vars) = opts.vars {
        for var in vars {
            let (key, value) = var.split_once('=').ok_or_else(|| {
                format!("Invalid variable format \"{var}\". Use: --var key=value")
            })?;
            variables[key] = serde_json::json!(value);
        }
    }

    let parsed = crate::domain::raw::parse_query(&query);
    let entry = crate::domain::raw::RawLogEntry::new(&parsed, chrono::Utc::now());
    let data = client.query(&query, variables)?;
    Ok((
        serde_json::to_string_pretty(&data).unwrap_or_default(),
        entry,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_linear::FakeLinear;

    #[test]
    fn test_raw_note_goes_to_stderr_only() {
        // stdout is exactly the JSON; the note is a separate value for stderr.
        let fake = FakeLinear::new();
        let opts = RawOpts {
            query: Some(crate::queries::VIEWER_QUERY.to_string()),
            file: None,
            vars: None,
            vars_file: None,
        };
        let (stdout, entry) = raw_output(&fake, &opts).unwrap();
        let v: serde_json::Value = serde_json::from_str(&stdout).expect("stdout is pure JSON");
        assert!(v["viewer"].is_object());
        assert!(!stdout.contains("note:"));
        assert!(crate::domain::raw::hint(entry.need).starts_with("note:"));
    }

    #[test]
    fn test_raw_log_failure_is_non_fatal() {
        let p = crate::domain::raw::parse_query("{ viewer { id } }");
        let entry = crate::domain::raw::RawLogEntry::new(&p, chrono::Utc::now());
        // A file where a directory should be: the write fails, and only returns Err.
        let blocker = std::env::temp_dir().join(format!("lql-raw-log-{}", std::process::id()));
        std::fs::write(&blocker, b"x").unwrap();
        assert!(append_log(&blocker, &entry).is_err());
        std::fs::remove_file(&blocker).ok();
        let dir = std::env::temp_dir().join(format!("lql-raw-log-ok-{}", std::process::id()));
        append_log(&dir, &entry).unwrap();
        let line = std::fs::read_to_string(dir.join("raw.jsonl")).unwrap();
        assert!(line.contains("\"roots\":[\"viewer\"]"), "{line}");
        std::fs::remove_dir_all(dir).ok();
    }
}
