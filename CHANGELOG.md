# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [1.12.0](https://github.com/frr149/lql/releases/tag/v1.12.0) - 2026-12-21

### Added

- `lql epic link <EPIC> <PROJECT>` and `lql epic unlink <EPIC> <PROJECT>` attach
  an existing project to an epic or detach it. A project already in another epic
  is refused, naming that epic; `--move` takes it out of the other epics,
  `--shared` keeps it in both and marks its summary with `[shared-epic]`.
- `lql epic create <TITLE> --project <PROJECT>` creates the epic around an
  existing project instead of creating a new one (same `--move`/`--shared`).
- `lql epic lint` reports `shared-project`: a project in more than one epic
  without the `[shared-epic]` marker.

## [1.11.1](https://github.com/frr149/lql/releases/tag/v1.11.1) - 2026-12-12

### Security

- Releases are published with short-lived GitHub App tokens instead of a
  personal access token; every CI action is pinned to a full commit SHA.

## [1.11.0](https://github.com/frr149/lql/releases/tag/v1.11.0) - 2026-12-06

### Added

- generate a CycloneDX SBOM (`lql.cdx.xml`) and attach it to each GitHub release

## [1.10.1](https://github.com/frr149/lql/releases/tag/v1.10.1) - 2026-11-28

### Fixed

- Every command that loads the teams (`create`, `update`, `states`…) failed with
  "Unknown workflow state type from Linear: duplicate": Linear now gives the
  Duplicate state its own type. `duplicate` is a closed state like `canceled`;
  `list --canceled-since` includes it, and `--state Canceled` never resolves to it.
- A workflow state type unknown to lql is no longer fatal: the state is kept,
  reachable only by its exact name, and lql prints a warning.

## [1.10.0](https://github.com/frr149/lql/releases/tag/v1.10.0) - 2026-11-28

### Added

- `lql epic lint`: problems in the names and structure of every epic, checked
  without interpretation; exit 1 if there is any, `--json` for one problem per line.
  Kinds: `duplicate-name` (equal ignoring case, not accents, as Linear's name lookup),
  `blank-name` (empty, whitespace or the slug), `no-project` (open, without project),
  `unnamed-project`, `no-issues` (open, has projects, no issues) and `retired-but-open`
  (title starts with `[CONSOLIDADO` / `[SUSTITUIDO` or ends with `no usar`, and the
  epic is neither completed nor canceled).

### Fixed

- `lql epic list --json` reported `issues: 0` for every epic. The counts now come from
  a few root-level pages of issues for the whole workspace, not one request per epic.
- An epic name with a `/` (`lql epic view "A/B testing"`) was rejected as an invalid
  reference. Only `://` or `/initiative/` make a URL; any other `/` is part of the name.

## [1.9.2](https://github.com/frr149/lql/releases/tag/v1.9.2) - 2026-11-28

### Added

- `lql epic check|view|move|add|update|comment` accept the epic's name as well as its
  slug, UUID or Linear URL (`lql epic check "Pre-locale ETL rework"`). The name matches
  ignoring case but not accents, as Linear does. An exact slug or UUID wins; when two
  epics share the name, lql lists their slugs instead of picking one.

## [1.9.1](https://github.com/frr149/lql/releases/tag/v1.9.1) - 2026-11-28

First published build of the 1.9 changes below. The v1.9.0 tag has no release: its
aarch64-apple-darwin job failed because GitHub retired the macos-14 arm64 runner.

### Fixed

- Release CI builds aarch64-apple-darwin on `macos-15`.

## [1.9.0](https://github.com/frr149/lql/releases/tag/v1.9.0) - 2026-11-28

Epic order (Linear's manual `sortOrder`) and the gaps that made agents fall back to `lql raw`.
Design: `docs/plans/epic-order-and-raw-gaps-prd.md`.

### Added

- `lql epic view` lists issues in Linear's manual order with a `#` position column; the long body only with `--body`; `--relations` adds `blocked_by`/`blocks` columns and lists order violations.
- `lql epic move <EPIC> <ID>... --first|--last|--after <ID>|--before <ID>`: idempotent, prints the order read back.
- `lql epic check <EPIC>`: exit 1 when a blocked issue sits above its blocker, with the `epic move` commands that fix it.
- `create`, `epic add` and `update --project` place the issue (default: at the end) and confirm the real position (text and `--json`).
- `lql list --sort manual`; `--canceled-since <DATE>`.
- `lql view` shows both directions of every relation (`Blocks`, `Blocked by`, `Duplicate of`, …).
- `lql relate A duplicate-of B`; `lql update --due none`; `lql epic update --status`; `lql states`; `lql attach`; `lql history`.
- `lql raw` prints (stderr) the command that covers the query, and logs only its shape to `~/.local/share/lql/raw.jsonl`.

### Changed

- `lql update` reports the fields that changed, read from Linear's response (no more `Backlog → Backlog` for a title change).
- An unknown `--sort` value, relation type or workflow state type now fails loudly instead of being ignored.
- Relation, order and placement warnings after a successful write go to stderr and never fail the command.

### Fixed

- `epic update` / `project update` no longer read stdin implicitly (it blocked on an open pipe and could replace the body); use `--description-file -`.
- Issue lookups now select `project.id`; `epic add` no longer re-assigns and moves an issue that is already in the epic.

## [1.8.0](https://github.com/frr149/lql/releases/tag/v1.8.0) - 2026-07-23

### Added

- `lql project create <name>` — create a Linear project (previously only via raw GraphQL).
- `lql comment delete <id>`; `lql comments` now prints comment IDs.
- `[defaults] team` config fallback: used when no `--team` and no context-map match, with a **stderr warning** announcing the substitution (never stdout).

### Fixed

- Retired-team check is now case-insensitive on all resolution paths (override, default, context-map) — a retired team can no longer resolve as live via a case variant (Postel's robustness principle).

## [1.7.2](https://github.com/frr149/lql/releases/tag/v1.7.2) - 2026-06-19

### Fixed

- `lql update`/`create --state` now resolves a workflow state by its **display name** (case-insensitive). Custom states like "In Review" work instead of failing with the misleading "No changes specified", and `--state "Canceled"` can no longer write a *different* state of the same category (e.g. "Duplicate") — the workflow category (`state_type`) was being treated as a unique identifier. An ambiguous category is now a hard error listing the candidates, and an unresolvable state lists the available states.
- `lql update --label` preserves existing labels **by ID**, so adding a label can no longer silently drop another whose name failed to re-resolve (`issueUpdate.labelIds` replaces, it does not append).

## [1.7.1](https://github.com/frr149/lql/releases/tag/v1.7.1) - 2026-06-03

### Fixed

- Normalization notes (e.g. `--state Todo` → `unstarted`, `--priority urgent` → `1`) are now emitted in machine mode (`--json` or non-TTY stderr), not only in human mode. The agent consuming `lql` — the consumer that most needs to learn the canonical value — was the one being kept in the dark. Notes go to stderr, so `--json`/JSONL on stdout stays uncorrupted. (TOOL-127)

### Changed

- Faster iteration builds: the binary is now a thin shell over the library crate, so the unit tests compile and run once instead of being duplicated into a second test binary; `dev`/`test` profiles use `debug = "line-tables-only"`. See `docs/adr/0001-fast-iteration-builds.md`.

### Internal

- Added a CI workflow that runs `cargo fmt --check`, `cargo clippy --all-targets -D warnings` and `cargo test` on every PR (pinned to the 1.93 MSRV). The `epic` GraphQL complexity / UUID-filter regression (PR #12) is now guarded by network-free tests, and a `#[ignore]` meta-test fails if a critical guard is silently switched off without a justified allowlist. (TOOL-128)

## [1.7.0](https://github.com/frr149/lql/releases/tag/v1.7.0) - 2026-05-28

### Added

- `[auth].command` — generic credential helper. Any command that prints the API key to stdout works (`pass show`, `bw get password`, `security find-generic-password`, `op read`, …). Removes the implicit dependency on 1Password.
- Zero-config mode: with `LINEAR_API_KEY` exported, `lql` runs with no `~/.config/lql/config.toml` file at all. `[auth]` and the config file are now both optional.
- `lql doctor` now reports which credential source resolved the key (`LINEAR_API_KEY env var`, `[auth].command`, or `[auth].api_key_ref (1Password)`), and announces when there is no config file instead of pretending one was loaded.

### Changed

- `[auth].api_key_ref` is now a thin sugar for `[auth].command = ["op", "read", "<ref>"]`. Existing configs keep working unchanged.
- README authentication section restructured: env var documented as the primary path, credential helper as a generic mechanism, 1Password as one option among several.

### Removed

- Hardcoded list of personal team keys leaked through the `Could not detect team` error message.
- Author-specific 1Password vault path in user-facing examples (README, `config.example.toml`, `docs/PRD.md`, integration test docstrings) replaced with the `op://<your-vault>/...` placeholder.
- Ferris ASCII jokes in `lql doctor` output.
- `serial_test` dev-dependency, now unused after the auth tests moved to injected env-var lookups.

## [1.6.0](https://github.com/frr149/lql/releases/tag/v1.6.0) - 2026-05-26

### Added

- `lql epic update` — update title, body (`--description` / `--description-file`), summary, and target date on an existing epic. Applies the change to both the Linear initiative and its single backing project atomically. Fails loud with a hint when the epic has zero or more than one backing projects.
- `lql epic comment` — add a comment to an existing epic. Writes to the initiative directly and mirrors the comment onto the backing project when one exists, so it shows up in both surfaces.
- `lql project view / update / comment` — generic project commands accepting UUID, slugId, or case-insensitive name as the project reference. Closes the agent escape hatch that required `lql raw 'mutation { projectUpdate(...) }'` for normal planning workflows.
- `lql epic view` default (non-JSON) output now exposes the backing project's UUID, slugId, and URL, so a follow-up command does not need a second introspection round.

## [1.5.1](https://github.com/frr149/lql/releases/tag/v1.5.1) - 2026-05-20

### Fixed

- repair fully-broken `epic` subcommand — complexity-limit queries, long-body overflow into the capped `description` field, non-atomic `create` leaving orphans, UUID-filter validation, and the 80-char backing-project name limit
- fetch comment body/user in GraphQL query, add `comments` subcommand
- sanitize personal identifiers across all tests and fixtures

## [1.5.0](https://github.com/frr149/lql/releases/tag/v1.5.0) - 2026-05-06

### Added

- show key dates (startedAt, completedAt, updatedAt) in view output

## [1.4.1](https://github.com/frr149/lql/releases/tag/v1.4.1) - 2026-04-29

### Added

- relate defaults to "related", normalize "relates-to"

## [1.4.0](https://github.com/frr149/lql/releases/tag/v1.4.0) - 2026-04-29

### Added

- agentic experience — tolerate common LLM mistakes
- support LINEAR_API_KEY env var to avoid repeated 1Password prompts
- add unlink command and remove joke banner
- add label create and delete subcommands
- add --no-label filter to list command
- add Telegram notification when release PR is created
- add release-plz for automated versioning and changelog
- add cargo-dist for cross-platform binary releases
- add arg middleware, truncate label errors, complete 64/75 ERR tests
- adopt TOON as default output format, replacing custom compact
- implement lql MVP — all commands, 31 tests passing

### Fixed

- correct stale integration test assertions
- correct author email
- update labels help text to reflect subcommands
- configure HOMEBREW_TAP_TOKEN for formula publishing
- drop aarch64-pc-windows-msvc target (unsupported in CI)
- switch to rustls-tls for cross-platform builds
- correct Linear API filter syntax for states and sort

### Other

- bump version to 1.4.0
- bump version to 1.3.0
- Merge remote-tracking branch 'origin/codex/epic-support'
- publish Homebrew formula to shared tap
- bump version to 1.2.1
- bump version to 1.2.0
- release v1.1.0 ([#1](https://github.com/frr149/lql/pull/1))
- tweak CLI banner to mention Rust
- Harden lql machine-mode output
- extract curator scope from lql PRD
- add install instructions for all platforms
- bump version to 1.0.0
- add badges to README
- add comprehensive README with adversarial programming methodology
- translate all user-facing text to English
- add MIT license, repository metadata, install recipe
- clean up dead code, zero warnings
- add justfile for common tasks
- extract GraphQLClient trait + CommandRunner for testability
- add Layer 1 hit rate KPI to MDD findings
- add Sancho Panza Contract — core MDD principle
- add MDD Layer 2 findings from first adversarial session
- add 98 tests — validation, escapado, PBT, identifiers
- add fixture-based tests with real Linear API responses
- add 75 test cases derived from real error audit
- add edge cases from error audit, rename to lql
- PRD and CLAUDE.md for lql (Linear Query Language)

## [1.1.0](https://github.com/frr149/lql/releases/tag/v1.1.0) - 2026-03-31

### Added

- add unlink command and remove joke banner
- add label create and delete subcommands
- add --no-label filter to list command
- add Telegram notification when release PR is created
- add release-plz for automated versioning and changelog
- add cargo-dist for cross-platform binary releases
- add arg middleware, truncate label errors, complete 64/75 ERR tests
- adopt TOON as default output format, replacing custom compact
- implement lql MVP — all commands, 31 tests passing

### Fixed

- update labels help text to reflect subcommands
- configure HOMEBREW_TAP_TOKEN for formula publishing
- drop aarch64-pc-windows-msvc target (unsupported in CI)
- switch to rustls-tls for cross-platform builds
- correct Linear API filter syntax for states and sort

### Other

- tweak CLI banner to mention Rust
- Harden lql machine-mode output
- extract curator scope from lql PRD
- add install instructions for all platforms
- bump version to 1.0.0
- add badges to README
- add comprehensive README with adversarial programming methodology
- translate all user-facing text to English
- add MIT license, repository metadata, install recipe
- clean up dead code, zero warnings
- add justfile for common tasks
- extract GraphQLClient trait + CommandRunner for testability
- add Layer 1 hit rate KPI to MDD findings
- add Sancho Panza Contract — core MDD principle
- add MDD Layer 2 findings from first adversarial session
- add 98 tests — validation, escapado, PBT, identifiers
- add fixture-based tests with real Linear API responses
- add 75 test cases derived from real error audit
- add edge cases from error audit, rename to lql
- PRD and CLAUDE.md for lql (Linear Query Language)
