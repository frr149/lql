//! P13 meta-test: the test that watches the tests (TOOL-128).
//!
//! A critical test silenced with `#[ignore]` is invisible — it passes
//! `cargo test` by NOT running. This guard scans the repo's own test sources
//! and fails if any `#[ignore]` appears without a justified allowlist entry.
//! It is the "the lint is the project's memory" pattern applied to the test
//! corpus itself: switching a guard off becomes as loud as breaking the build.

use std::fs;
use std::path::{Path, PathBuf};

/// Every `#[ignore]`d test MUST appear here with a reason. A live smoke test may
/// stay ignored ONLY because a CI-runnable equivalent exists — name it.
const IGNORE_ALLOWLIST: &[(&str, &str)] = &[
    // Known bugs kept red on purpose until TOOL-313 fixes them (26-dec-2026). They are not
    // guards that were switched off: they are failing tests of behaviour that does not exist
    // yet. `cargo test -- --ignored` shows them red; the fix removes the ignore and this entry.
    (
        "test_create_project_accepts_the_slug_id",
        "known bug TOOL-313: create --project only accepts the name; red until fixed",
    ),
    (
        "test_list_all_returns_every_issue",
        "known bug TOOL-313: list --all stops at 250; red until fixed",
    ),
    // Contract test (PRD T00b): writes to a throw-away project; CI-runnable
    // equivalent is FakeLinear's documented behaviour + its own tests.
    (
        "contract_linear_sort_order_on_create",
        "live Linear API, writes to a test project; fake behaviour guarded by fake_linear tests",
    ),
    // The 14 integration tests hit the real Linear API (need LINEAR_API_KEY +
    // network), so they are live smoke tests, not merge-loop guards.
    (
        "integration_view_nonexistent_issue",
        "live Linear API smoke; needs key+network",
    ),
    (
        "integration_search_no_results",
        "live Linear API smoke; needs key+network",
    ),
    (
        "integration_search_finds_issues",
        "live Linear API smoke; needs key+network",
    ),
    (
        "integration_concurrent_list",
        "live Linear API smoke; needs key+network",
    ),
    (
        "integration_filter_flag_rejected",
        "live Linear API smoke; needs key+network",
    ),
    (
        "integration_filter_flag_rejected_in_json_mode_uses_machine_error_prefix",
        "live Linear API smoke; needs key+network",
    ),
    (
        "integration_doctor",
        "live Linear API smoke; needs key+network",
    ),
    (
        "integration_labels",
        "live Linear API smoke; needs key+network",
    ),
    (
        "integration_list_json",
        "live Linear API smoke; needs key+network",
    ),
    (
        "integration_list_no_label",
        "live Linear API smoke; needs key+network",
    ),
    (
        "integration_no_label_with_label_error",
        "live Linear API smoke; needs key+network",
    ),
    (
        "integration_context",
        "live Linear API smoke; needs key+network",
    ),
    // The epic guards stay live, BUT the PR #12 regression (GraphQL complexity +
    // UUID-filter) is ALSO guarded network-free in CI by queries::budget_tests
    // and epic::build_epic_ref_filter tests.
    (
        "integration_epic_list_succeeds",
        "live smoke; regression guarded in CI by queries::budget_tests + epic::build_epic_ref_filter tests",
    ),
    (
        "integration_epic_view_succeeds",
        "live smoke; regression guarded in CI by queries::budget_tests + epic::build_epic_ref_filter tests",
    ),
];

/// Returns the names of `#[ignore]`d tests found in `source` that are not in
/// `allow`. Pass an empty `allow` to get every ignored test.
fn unallowlisted_ignores(source: &str, allow: &[&str]) -> Vec<String> {
    let lines: Vec<&str> = source.lines().collect();
    let mut offenders = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        // Matches both `#[ignore]` and `#[ignore = "reason"]`. A string literal
        // containing the text is never line-leading, so it won't false-match.
        if line.trim_start().starts_with("#[ignore") {
            let upper = (i + 6).min(lines.len());
            if let Some(name) = lines[i + 1..upper].iter().find_map(|l| fn_name(l))
                && !allow.contains(&name.as_str())
            {
                offenders.push(name);
            }
        }
    }
    offenders
}

/// Extracts the identifier from a `fn NAME(...)` / `async fn NAME(...)` line.
fn fn_name(line: &str) -> Option<String> {
    let t = line.trim_start();
    let rest = t
        .strip_prefix("fn ")
        .or_else(|| t.strip_prefix("async fn "))?;
    let name: String = rest
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    (!name.is_empty()).then_some(name)
}

fn rust_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// All `.rs` files under `src/` and `tests/`, excluding this meta-test file
/// (its source legitimately contains the literal `#[ignore` inside strings).
fn scanned_sources() -> Vec<PathBuf> {
    let root = env!("CARGO_MANIFEST_DIR");
    let mut files = Vec::new();
    rust_sources(&Path::new(root).join("src"), &mut files);
    rust_sources(&Path::new(root).join("tests"), &mut files);
    let myself = Path::new(file!()).file_name();
    files.retain(|f| f.file_name() != myself);
    files
}

#[test]
fn no_unallowlisted_ignored_tests() {
    let allow: Vec<&str> = IGNORE_ALLOWLIST.iter().map(|(n, _)| *n).collect();
    let mut offenders = Vec::new();
    for f in scanned_sources() {
        let src = fs::read_to_string(&f).unwrap();
        for name in unallowlisted_ignores(&src, &allow) {
            offenders.push(format!("{}::{name}", f.display()));
        }
    }
    assert!(
        offenders.is_empty(),
        "P13 (TOOL-128): these tests are #[ignore]d but not in IGNORE_ALLOWLIST — a \
         critical guard may have been silently switched off. Either make the test run \
         in CI, or add a justified allowlist entry in tests/meta_tests.rs: {offenders:?}"
    );
}

/// Staleness: every allowlist entry must still match a real `#[ignore]`d test,
/// so the allowlist can't rot into names that no longer exist.
#[test]
fn allowlist_has_no_stale_entries() {
    let mut all_ignored: Vec<String> = Vec::new();
    for f in scanned_sources() {
        let src = fs::read_to_string(&f).unwrap();
        all_ignored.extend(unallowlisted_ignores(&src, &[]));
    }
    let stale: Vec<&str> = IGNORE_ALLOWLIST
        .iter()
        .map(|(n, _)| *n)
        .filter(|n| !all_ignored.iter().any(|x| x == n))
        .collect();
    assert!(
        stale.is_empty(),
        "stale IGNORE_ALLOWLIST entries (no matching #[ignore]d test remains): {stale:?}"
    );
}

/// Anti-guard / positive control (P06): the scanner MUST catch an un-allowlisted
/// ignore. If this ever passes vacuously, the meta-test is dead.
#[test]
fn meta_guard_detects_unallowlisted_ignore() {
    let synthetic = "#[test]\n#[ignore]\nfn sneaky_disabled_guard() { assert!(true); }\n";
    assert_eq!(
        unallowlisted_ignores(synthetic, &[]),
        vec!["sneaky_disabled_guard".to_string()]
    );
    // And it must respect the allowlist.
    assert!(unallowlisted_ignores(synthetic, &["sneaky_disabled_guard"]).is_empty());
}

// ---------------------------------------------------------------------------
// P21 Highlander guards (PRD T00b): one Linear double, one identifier parser.
// ---------------------------------------------------------------------------

/// Rust sources of the crate (src, tests, tools), excluding this file.
fn crate_sources() -> Vec<(String, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut out = Vec::new();
    for dir in ["src", "tests", "tools"] {
        collect_crate_rs(&root.join(dir), &mut out);
    }
    out.into_iter()
        .filter(|(p, _)| !p.ends_with("tests/meta_tests.rs"))
        .collect()
}

fn collect_crate_rs(dir: &Path, out: &mut Vec<(String, String)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries {
        let p = e.unwrap().path();
        if p.is_dir() {
            collect_crate_rs(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            let text = fs::read_to_string(&p).unwrap();
            out.push((p.to_string_lossy().to_string(), text));
        }
    }
}

/// `(file, type)` for every `impl … GraphQLClient for <Type>`.
fn graphql_client_impls(sources: &[(String, String)]) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for (path, text) in sources {
        for line in text.lines() {
            let l = line.trim();
            if l.starts_with("impl") && l.contains("GraphQLClient for ") {
                let ty = l
                    .split("GraphQLClient for ")
                    .nth(1)
                    .unwrap()
                    .split(|c: char| !c.is_alphanumeric() && c != '_')
                    .next()
                    .unwrap()
                    .to_string();
                found.push((path.clone(), ty));
            }
        }
    }
    found
}

#[test]
fn test_single_linear_double() {
    let impls = graphql_client_impls(&crate_sources());
    let extra: Vec<&(String, String)> = impls
        .iter()
        .filter(|(_, ty)| ty != "Client" && ty != "FakeLinear")
        .collect();
    assert!(
        extra.is_empty(),
        "Only `Client` (real) and `FakeLinear` (src/fake_linear.rs) may implement GraphQLClient. \
         Use FakeLinear instead of a new mock (P21 Highlander): {extra:?}"
    );
    assert_eq!(
        impls.iter().filter(|(_, t)| t == "FakeLinear").count(),
        1,
        "exactly one FakeLinear: {impls:?}"
    );
}

/// Identifier parsers that must exist exactly once, in src/domain/ids.rs.
const ID_PARSERS: &[&str] = &[
    "fn looks_like_uuid",
    "fn looks_like_issue_id",
    "fn looks_like_issue_key",
    "fn parse_identifier",
    "fn normalize_epic_ref",
];

#[test]
fn test_single_uuid_parser() {
    let mut offenders = Vec::new();
    for (path, text) in crate_sources() {
        if path.ends_with("src/domain/ids.rs") {
            continue;
        }
        for needle in ID_PARSERS {
            if text.contains(needle) {
                offenders.push(format!("{path}: {needle}"));
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "Identifier parsing lives only in src/domain/ids.rs (IssueKey, looks_like_uuid). \
         Reuse it instead of a copy (P21 Highlander): {offenders:?}"
    );
}

/// Positive control (P06): the scanner must see a mock written in a source.
#[test]
fn test_highlander_scanner_detects_a_mock() {
    let fake = vec![(
        "src/x.rs".to_string(),
        "    impl GraphQLClient for MockClient {".to_string(),
    )];
    assert_eq!(
        graphql_client_impls(&fake),
        vec![("src/x.rs".to_string(), "MockClient".to_string())]
    );
}

/// `cargo test` without `--ignored` opens no network connection: no test code
/// builds the real `Client` (or reqwest directly), and every test in
/// `integration_tests.rs` (the live smoke suite) is `#[ignore]`d.
#[test]
fn test_default_test_run_opens_no_network() {
    let mut offenders = Vec::new();
    for (path, text) in crate_sources() {
        let test_code = if path.contains("/src/") {
            match text.find("#[cfg(test)]") {
                Some(i) => &text[i..],
                None => continue,
            }
        } else if path.ends_with("tests/integration_tests.rs")
            || path.ends_with("tests/contract_tests.rs")
            || path.contains("/tools/")
        {
            continue;
        } else {
            &text[..]
        };
        let code: Vec<&str> = test_code
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect();
        for needle in ["Client::new(", "reqwest::"] {
            if code.iter().any(|l| l.contains(needle)) {
                offenders.push(format!("{path}: {needle}"));
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "test code must use FakeLinear, never the network: {offenders:?}"
    );

    for live_file in ["tests/integration_tests.rs", "tests/contract_tests.rs"] {
        let live =
            fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(live_file)).unwrap();
        let attr = |a: &str| {
            live.lines()
                .filter(|l| l.trim_start().starts_with(a))
                .count()
        };
        let (tests, ignored) = (attr("#[test]"), attr("#[ignore"));
        assert_eq!(
            tests, ignored,
            "every live test in {live_file} must be #[ignore]d"
        );
    }
}
