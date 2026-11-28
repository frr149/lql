//! Dev tool: turns real Linear captures into publishable fixtures.
//!
//!     cargo run --example anonymize_fixture -- <OUT_DIR> <CAPTURE.json>...
//!
//! Captures are read from outside the repository and never copied into it;
//! only the anonymized, sealed output is written (`Fixture<Anonymized>::write`).
//! One `Renamer` is shared by all inputs, so the same real issue gets the same
//! fake key in every fixture. Inputs with a numeric `case` go to
//! `<OUT_DIR>/raw_cases/<NN>-<need>.json`; the rest to `<OUT_DIR>/<stem>.json`.

#[path = "../src/fixtures.rs"]
#[allow(dead_code)]
mod fixtures;

mod domain {
    pub use lql::domain::*;
}

use fixtures::{Fixture, Renamer, anonymity_findings, anonymize};
use std::path::{Path, PathBuf};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((out, inputs)) = args.split_first() else {
        eprintln!("usage: anonymize_fixture <OUT_DIR> <CAPTURE.json>...");
        std::process::exit(2);
    };
    let out = PathBuf::from(out);
    let mut renamer = Renamer::default();
    for input in inputs {
        let text = std::fs::read_to_string(input).expect("readable capture");
        let json: serde_json::Value = serde_json::from_str(&text).expect("JSON capture");
        let target = target_path(&out, Path::new(input), &json);
        let anon = anonymize(Fixture::capture(json), &mut renamer);
        let findings = anonymity_findings(anon.json());
        if !findings.is_empty() {
            eprintln!("{input}: refusing to write, still not anonymous: {findings:?}");
            std::process::exit(1);
        }
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        anon.write(&target).expect("writable fixture");
        println!("{} -> {}", input, target.display());
    }
}

fn target_path(out: &Path, input: &Path, json: &serde_json::Value) -> PathBuf {
    match json.get("case").and_then(serde_json::Value::as_u64) {
        Some(n) => {
            let need = json["needs"][0]
                .as_str()
                .unwrap_or("unknown")
                .replace('_', "-");
            out.join("raw_cases").join(format!("{n:02}-{need}.json"))
        }
        None => out.join(format!(
            "{}.json",
            input.file_stem().unwrap().to_string_lossy()
        )),
    }
}
