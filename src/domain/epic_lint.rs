//! `lql epic lint`: problems in the names and structure of the epics that can
//! be checked without interpreting anything (no judgement of what a good name
//! is). Pure: the command reads the epics, this module decides.

use crate::domain::status::InitiativeStatus;
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;

/// What lint needs to know about one epic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpicFacts {
    pub slug: String,
    pub name: String,
    pub status: InitiativeStatus,
    pub projects: Vec<ProjectFacts>,
    /// Issues of all its projects together.
    pub issues: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectFacts {
    pub slug: String,
    pub name: String,
    /// Its summary carries the shared marker: several epics on purpose.
    pub shared: bool,
}

/// One problem. Ordered so the report does not depend on the input order.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum EpicProblem {
    /// Two or more epics whose names are equal ignoring case (not accents),
    /// like Linear's `eqIgnoreCase`: a name no longer picks one epic.
    DuplicateName { name: String, slugs: Vec<String> },
    /// Empty, only whitespace, or the slug itself.
    BlankName { slug: String, name: String },
    /// Open and without any project.
    NoProject { slug: String, name: String },
    /// A project of the epic has an empty name.
    UnnamedProject {
        slug: String,
        name: String,
        project: String,
    },
    /// Open, has projects, and none of them has an issue.
    NoIssues { slug: String, name: String },
    /// A project that hangs from two or more epics, without the shared
    /// marker in its summary.
    SharedProject {
        project: String,
        name: String,
        slugs: Vec<String>,
    },
    /// Titled as retired («[CONSOLIDADO…», «[SUSTITUIDO…», «…no usar») but open.
    RetiredButOpen {
        slug: String,
        name: String,
        status: InitiativeStatus,
    },
}

impl EpicProblem {
    /// One compact line for the text report.
    pub fn line(&self) -> String {
        match self {
            EpicProblem::DuplicateName { name, slugs } => {
                format!("duplicate-name    \"{name}\": {}", slugs.join(", "))
            }
            EpicProblem::BlankName { slug, name } => format!("blank-name        {slug} \"{name}\""),
            EpicProblem::NoProject { slug, name } => format!("no-project        {slug} {name}"),
            EpicProblem::UnnamedProject {
                slug,
                name,
                project,
            } => format!("unnamed-project   {slug} {name} (project {project})"),
            EpicProblem::NoIssues { slug, name } => format!("no-issues         {slug} {name}"),
            EpicProblem::SharedProject {
                project,
                name,
                slugs,
            } => format!(
                "shared-project    {project} {name}: epics {} \
                 (fix: lql epic link <EPIC> {project} --move; \
                 if intended: lql epic link <EPIC> {project} --shared)",
                slugs.join(", ")
            ),
            EpicProblem::RetiredButOpen { slug, name, status } => {
                format!("retired-but-open  {slug} {name} [{}]", status.api_name())
            }
        }
    }
}

impl EpicFacts {
    /// Parses an `INITIATIVES_QUERY` node whose projects carry `issueCount`.
    /// Fails loud on a node it cannot read, instead of linting a guess.
    pub fn from_node(node: &Value) -> Result<Self, String> {
        let slug = node["slugId"]
            .as_str()
            .ok_or("epic without slugId in Linear's response")?
            .to_string();
        let name = node["name"].as_str().unwrap_or("").to_string();
        let status: InitiativeStatus = serde_json::from_value(node["status"].clone())
            .map_err(|_| format!("epic {slug}: unknown status {}", node["status"]))?;
        let nodes = node["projects"]["nodes"]
            .as_array()
            .ok_or_else(|| format!("epic {slug}: no projects in Linear's response"))?;
        let mut projects = Vec::new();
        let mut issues = 0;
        for p in nodes {
            projects.push(ProjectFacts {
                slug: p["slugId"].as_str().unwrap_or("").to_string(),
                name: p["name"].as_str().unwrap_or("").to_string(),
                shared: crate::domain::epic_link::has_shared_marker(p["description"].as_str()),
            });
            issues += p["issueCount"]
                .as_u64()
                .ok_or_else(|| format!("epic {slug}: project without issueCount"))?;
        }
        Ok(EpicFacts {
            slug,
            name,
            status,
            projects,
            issues,
        })
    }

    fn is_open(&self) -> bool {
        !matches!(
            self.status,
            InitiativeStatus::Completed | InitiativeStatus::Canceled
        )
    }

    fn has_blank_name(&self) -> bool {
        let n = self.name.trim();
        n.is_empty() || n == self.slug
    }

    fn is_marked_retired(&self) -> bool {
        let n = self.name.trim();
        n.starts_with("[CONSOLIDADO")
            || n.starts_with("[SUSTITUIDO")
            || n.to_lowercase().ends_with("no usar")
    }
}

/// Every problem of `epics`, sorted.
pub fn lint(epics: &[EpicFacts]) -> Vec<EpicProblem> {
    let mut out = Vec::new();

    let mut by_name: BTreeMap<String, Vec<&EpicFacts>> = BTreeMap::new();
    for e in epics.iter().filter(|e| !e.name.trim().is_empty()) {
        by_name.entry(e.name.to_lowercase()).or_default().push(e);
    }
    for group in by_name.values().filter(|g| g.len() > 1) {
        let mut slugs: Vec<String> = group.iter().map(|e| e.slug.clone()).collect();
        slugs.sort();
        // The smallest spelling, so the name shown does not depend on order.
        let name = group
            .iter()
            .map(|e| e.name.clone())
            .min()
            .unwrap_or_default();
        out.push(EpicProblem::DuplicateName { name, slugs });
    }

    // Project slug → (name, epics it hangs from, marked as shared).
    let mut by_project: BTreeMap<&str, (&str, Vec<String>, bool)> = BTreeMap::new();
    for e in epics {
        for p in e.projects.iter().filter(|p| !p.slug.is_empty()) {
            let entry =
                by_project
                    .entry(p.slug.as_str())
                    .or_insert((p.name.as_str(), Vec::new(), false));
            // The smallest spelling, so the report does not depend on order.
            entry.0 = entry.0.min(p.name.as_str());
            if !entry.1.contains(&e.slug) {
                entry.1.push(e.slug.clone());
            }
            entry.2 |= p.shared;
        }
    }
    for (project, (name, mut slugs, shared)) in by_project {
        if slugs.len() > 1 && !shared {
            slugs.sort();
            out.push(EpicProblem::SharedProject {
                project: project.to_string(),
                name: name.to_string(),
                slugs,
            });
        }
    }

    for e in epics {
        let (slug, name) = (e.slug.clone(), e.name.clone());
        if e.has_blank_name() {
            out.push(EpicProblem::BlankName {
                slug: slug.clone(),
                name: name.clone(),
            });
        }
        for p in e.projects.iter().filter(|p| p.name.trim().is_empty()) {
            out.push(EpicProblem::UnnamedProject {
                slug: slug.clone(),
                name: name.clone(),
                project: p.slug.clone(),
            });
        }
        if e.is_open() {
            if e.projects.is_empty() {
                out.push(EpicProblem::NoProject {
                    slug: slug.clone(),
                    name: name.clone(),
                });
            } else if e.issues == 0 {
                out.push(EpicProblem::NoIssues {
                    slug: slug.clone(),
                    name: name.clone(),
                });
            }
            if e.is_marked_retired() {
                out.push(EpicProblem::RetiredButOpen {
                    slug,
                    name,
                    status: e.status,
                });
            }
        }
    }
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn epic(slug: &str, name: &str) -> EpicFacts {
        EpicFacts {
            slug: slug.into(),
            name: name.into(),
            status: InitiativeStatus::Active,
            projects: vec![ProjectFacts {
                slug: format!("p-{slug}"),
                name: "P".into(),
                shared: false,
            }],
            issues: 3,
        }
    }

    #[test]
    fn test_a_healthy_epic_has_no_problems() {
        assert_eq!(lint(&[epic("aaa", "Fine"), epic("bbb", "Other")]), []);
    }

    #[test]
    fn test_duplicate_name_ignores_case_but_not_accents() {
        let epics = [
            epic("bbb", "Única fuente"),
            epic("aaa", "única FUENTE"),
            epic("ccc", "Unica fuente"),
        ];
        assert_eq!(
            lint(&epics),
            [EpicProblem::DuplicateName {
                name: "Única fuente".into(),
                slugs: vec!["aaa".into(), "bbb".into()],
            }]
        );
    }

    #[test]
    fn test_blank_name_empty_whitespace_or_slug() {
        for name in ["", "   ", "abc123"] {
            assert_eq!(
                lint(&[epic("abc123", name)]),
                [EpicProblem::BlankName {
                    slug: "abc123".into(),
                    name: name.into()
                }],
                "{name:?}"
            );
        }
    }

    #[test]
    fn test_open_epic_without_project() {
        let mut e = epic("aaa", "Lonely");
        e.projects.clear();
        e.issues = 0;
        // No project already says there are no issues: one problem, not two.
        assert_eq!(
            lint(&[e.clone()]),
            [EpicProblem::NoProject {
                slug: "aaa".into(),
                name: "Lonely".into()
            }]
        );
        e.status = InitiativeStatus::Completed;
        assert_eq!(lint(&[e]), []);
    }

    #[test]
    fn test_project_without_name() {
        let mut e = epic("aaa", "E");
        e.projects[0].name = " ".into();
        assert_eq!(
            lint(&[e]),
            [EpicProblem::UnnamedProject {
                slug: "aaa".into(),
                name: "E".into(),
                project: "p-aaa".into()
            }]
        );
    }

    #[test]
    fn test_open_epic_without_issues() {
        let mut e = epic("aaa", "Empty");
        e.issues = 0;
        assert_eq!(
            lint(&[e.clone()]),
            [EpicProblem::NoIssues {
                slug: "aaa".into(),
                name: "Empty".into()
            }]
        );
        e.status = InitiativeStatus::Canceled;
        assert_eq!(lint(&[e]), []);
    }

    #[test]
    fn test_retired_title_but_open() {
        for name in [
            "[CONSOLIDADO en X] Old",
            "[SUSTITUIDO] Old",
            "Old plan — no usar",
        ] {
            let mut e = epic("aaa", name);
            assert_eq!(
                lint(&[e.clone()]),
                [EpicProblem::RetiredButOpen {
                    slug: "aaa".into(),
                    name: name.into(),
                    status: InitiativeStatus::Active
                }],
                "{name:?}"
            );
            e.status = InitiativeStatus::Completed;
            assert_eq!(lint(&[e]), [], "{name:?}");
        }
    }

    #[test]
    fn test_from_node_reads_issue_counts_and_fails_on_unknown_status() {
        let node = serde_json::json!({"slugId": "aaa", "name": "E", "status": "Planned",
            "projects": {"nodes": [{"slugId": "p1", "name": "P", "issueCount": 2},
                                   {"slugId": "p2", "name": "Q", "issueCount": 1}]}});
        let e = EpicFacts::from_node(&node).unwrap();
        assert_eq!((e.issues, e.status), (3, InitiativeStatus::Planned));
        let mut bad = node.clone();
        bad["status"] = "Weird".into();
        assert!(EpicFacts::from_node(&bad).is_err());
        let mut uncounted = node;
        uncounted["projects"]["nodes"][0]
            .as_object_mut()
            .unwrap()
            .remove("issueCount");
        assert!(EpicFacts::from_node(&uncounted).is_err());
    }

    #[test]
    fn test_project_in_two_epics_is_reported_unless_marked() {
        let a = epic("aaa", "A");
        let mut b = epic("bbb", "B");
        b.projects.push(a.projects[0].clone());
        assert_eq!(
            lint(&[b.clone(), a.clone()]),
            [EpicProblem::SharedProject {
                project: "p-aaa".into(),
                name: "P".into(),
                slugs: vec!["aaa".into(), "bbb".into()],
            }]
        );
        let line = lint(&[a.clone(), b.clone()])[0].line();
        assert!(
            line.contains("--move") && line.contains("--shared"),
            "{line}"
        );
        // Marked as shared on purpose: not a problem.
        let mut a = a;
        a.projects[0].shared = true;
        b.projects[1].shared = true;
        assert_eq!(lint(&[a, b]), []);
    }

    #[test]
    fn test_from_node_reads_the_shared_marker() {
        let node = serde_json::json!({"slugId": "aaa", "name": "E", "status": "Active",
            "projects": {"nodes": [{"slugId": "p1", "name": "P", "issueCount": 2,
                                    "description": "CRM [shared-epic]"},
                                   {"slugId": "p2", "name": "Q", "issueCount": 1,
                                    "description": null}]}});
        let e = EpicFacts::from_node(&node).unwrap();
        assert!(e.projects[0].shared);
        assert!(!e.projects[1].shared);
    }

    fn arb_epic() -> impl Strategy<Value = EpicFacts> {
        (
            0usize..6,
            prop::sample::select(vec!["A", "a", "Á", "", " ", "[SUSTITUIDO] A", "x no usar"]),
            prop::sample::select(vec![
                InitiativeStatus::Active,
                InitiativeStatus::Planned,
                InitiativeStatus::Completed,
            ]),
            0usize..3,
            0u64..3,
        )
            .prop_map(|(n, name, status, projects, issues)| EpicFacts {
                slug: format!("s{n}"),
                name: name.into(),
                status,
                projects: (0..projects)
                    .map(|i| ProjectFacts {
                        // Few slugs, so some projects hang from several epics.
                        slug: format!("p{}", (n + i) % 3),
                        name: if i == 1 { String::new() } else { "P".into() },
                        shared: false,
                    })
                    .collect(),
                issues,
            })
    }

    proptest! {
        // The report depends on the epics, not on the order Linear sends them.
        #[test]
        fn prop_lint_ignores_input_order(
            epics in prop::collection::vec(arb_epic(), 0..8),
            seed in any::<u64>(),
        ) {
            let mut shuffled = epics.clone();
            // Deterministic Fisher–Yates from the seed.
            let mut x = seed | 1;
            for i in (1..shuffled.len()).rev() {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                shuffled.swap(i, (x % (i as u64 + 1)) as usize);
            }
            prop_assert_eq!(lint(&epics), lint(&shuffled));
        }
    }
}
