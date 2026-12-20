//! Linking existing projects to epics (`epic link`, `epic unlink`,
//! `epic create --project`). Pure: the command reads the project's current
//! epics, this module decides which links to create and delete.

/// One link between a project and an epic (Linear's `InitiativeToProject`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpicLink {
    /// Id of the link itself (what `initiativeToProjectDelete` takes).
    pub link_id: String,
    pub epic_id: String,
    pub epic_slug: String,
    pub epic_name: String,
}

/// What to do when the project already belongs to another epic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkMode {
    /// Refuse: a project hangs from one epic.
    Exclusive,
    /// Take it out of its other epics.
    Move,
    /// Keep it in its other epics too, and mark it as shared on purpose.
    Shared,
}

/// The writes a link needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkPlan {
    /// Create the link to the target epic (false: it already exists).
    pub create: bool,
    /// Links to the other epics to delete (`Move`).
    pub remove: Vec<EpicLink>,
    /// Add the shared marker to the project summary (`Shared`).
    pub mark_shared: bool,
}

impl LinkPlan {
    pub fn is_noop(&self) -> bool {
        !self.create && self.remove.is_empty() && !self.mark_shared
    }
}

/// Text in a project's summary (Linear `description`) that says it belongs to
/// several epics on purpose. `epic lint` does not report such a project.
pub const SHARED_MARKER: &str = "[shared-epic]";

/// Linear caps a project's summary (`description`) at 255 characters.
pub const SUMMARY_MAX: usize = 255;

/// Plans linking a project, whose current links are `links`, to the epic
/// `target` (`None`: an epic not created yet, so not linked to anything).
/// `marked`: the project summary already carries [`SHARED_MARKER`].
pub fn plan_link(
    links: &[EpicLink],
    target: Option<&str>,
    mode: LinkMode,
    marked: bool,
    project: &str,
) -> Result<LinkPlan, String> {
    let linked = target.is_some_and(|t| links.iter().any(|l| l.epic_id == t));
    let others: Vec<&EpicLink> = links
        .iter()
        .filter(|l| Some(l.epic_id.as_str()) != target)
        .collect();
    let plan = |remove: Vec<EpicLink>, mark_shared: bool| LinkPlan {
        create: !linked,
        remove,
        mark_shared,
    };
    match mode {
        _ if others.is_empty() => Ok(plan(vec![], false)),
        LinkMode::Move => Ok(plan(others.into_iter().cloned().collect(), false)),
        LinkMode::Shared => Ok(plan(vec![], !marked)),
        LinkMode::Exclusive if linked => Ok(plan(vec![], false)),
        LinkMode::Exclusive => Err(format!(
            "Project \"{project}\" already belongs to epic {}. \
             Add --move to take it out of that epic, or --shared to keep it in both on purpose.",
            epic_list(&others)
        )),
    }
}

/// The link to delete to take a project out of the epic `target`.
pub fn plan_unlink(
    links: &[EpicLink],
    target: &str,
    project: &str,
    epic: &str,
) -> Result<EpicLink, String> {
    if let Some(l) = links.iter().find(|l| l.epic_id == target) {
        return Ok(l.clone());
    }
    if links.is_empty() {
        return Err(format!(
            "Project \"{project}\" is not in epic {epic}: it is in no epic."
        ));
    }
    let all: Vec<&EpicLink> = links.iter().collect();
    Err(format!(
        "Project \"{project}\" is not in epic {epic}; its epics: {}.",
        epic_list(&all)
    ))
}

/// The project summary with [`SHARED_MARKER`] appended (`None`: already there).
pub fn summary_with_marker(summary: Option<&str>) -> Result<Option<String>, String> {
    if has_shared_marker(summary) {
        return Ok(None);
    }
    let base = summary.map(str::trim).unwrap_or("");
    let new = if base.is_empty() {
        SHARED_MARKER.to_string()
    } else {
        format!("{base} {SHARED_MARKER}")
    };
    if new.chars().count() > SUMMARY_MAX {
        return Err(format!(
            "Cannot add {SHARED_MARKER} to the project summary: it would exceed Linear's \
             {SUMMARY_MAX} characters. Shorten it with `lql project update <PROJECT> --summary`."
        ));
    }
    Ok(Some(new))
}

pub fn has_shared_marker(summary: Option<&str>) -> bool {
    summary.is_some_and(|s| s.contains(SHARED_MARKER))
}

fn epic_list(links: &[&EpicLink]) -> String {
    links
        .iter()
        .map(|l| format!("{} ({})", l.epic_slug, l.epic_name))
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use std::collections::BTreeSet;

    fn link(n: u32) -> EpicLink {
        EpicLink {
            link_id: format!("l{n}"),
            epic_id: format!("e{n}"),
            epic_slug: format!("s{n}"),
            epic_name: format!("Epic {n}"),
        }
    }

    #[test]
    fn test_free_project_is_linked_in_every_mode() {
        for mode in [LinkMode::Exclusive, LinkMode::Move, LinkMode::Shared] {
            let plan = plan_link(&[], Some("e1"), mode, false, "P").unwrap();
            assert_eq!(
                plan,
                LinkPlan {
                    create: true,
                    remove: vec![],
                    mark_shared: false
                },
                "{mode:?}"
            );
        }
    }

    #[test]
    fn test_project_in_another_epic_is_refused_naming_it_and_how_to_move() {
        let err =
            plan_link(&[link(1)], Some("e2"), LinkMode::Exclusive, false, "Baja").unwrap_err();
        assert!(err.contains("s1 (Epic 1)"), "{err}");
        assert!(err.contains("--move"), "{err}");
        assert!(err.contains("--shared"), "{err}");
        // The epic does not exist yet (`epic create --project`): same refusal.
        let err = plan_link(&[link(1)], None, LinkMode::Exclusive, false, "Baja").unwrap_err();
        assert!(
            err.contains("s1 (Epic 1)") && err.contains("--move"),
            "{err}"
        );
    }

    #[test]
    fn test_move_links_first_then_removes_the_other_epics() {
        let plan = plan_link(&[link(1), link(3)], Some("e2"), LinkMode::Move, false, "P").unwrap();
        assert_eq!(
            plan,
            LinkPlan {
                create: true,
                remove: vec![link(1), link(3)],
                mark_shared: false
            }
        );
    }

    #[test]
    fn test_shared_keeps_the_other_epics_and_marks_the_project() {
        let plan = plan_link(&[link(1)], Some("e2"), LinkMode::Shared, false, "P").unwrap();
        assert_eq!(
            plan,
            LinkPlan {
                create: true,
                remove: vec![],
                mark_shared: true
            }
        );
        // Already marked: nothing more to write than the link.
        let plan = plan_link(&[link(1)], Some("e2"), LinkMode::Shared, true, "P").unwrap();
        assert!(!plan.mark_shared);
    }

    #[test]
    fn test_already_linked_is_a_noop_even_if_shared_unmarked() {
        // Exclusive on an existing link never fails: nothing would change.
        let plan = plan_link(
            &[link(1), link(2)],
            Some("e2"),
            LinkMode::Exclusive,
            false,
            "P",
        );
        assert!(plan.unwrap().is_noop());
        // --move on an existing link still removes the others.
        let plan = plan_link(&[link(1), link(2)], Some("e2"), LinkMode::Move, false, "P").unwrap();
        assert_eq!((plan.create, plan.remove), (false, vec![link(1)]));
        // --shared on an existing shared link adds the missing marker.
        let plan = plan_link(
            &[link(1), link(2)],
            Some("e2"),
            LinkMode::Shared,
            false,
            "P",
        )
        .unwrap();
        assert_eq!((plan.create, plan.mark_shared), (false, true));
        // …but not when the project has a single epic.
        let plan = plan_link(&[link(2)], Some("e2"), LinkMode::Shared, false, "P").unwrap();
        assert!(plan.is_noop());
    }

    #[test]
    fn test_unlink_picks_the_link_of_that_epic() {
        assert_eq!(
            plan_unlink(&[link(1), link(2)], "e2", "P", "s2").unwrap(),
            link(2)
        );
        let err = plan_unlink(&[link(1)], "e2", "P", "s2").unwrap_err();
        assert!(err.contains("not in epic s2"), "{err}");
        assert!(err.contains("s1 (Epic 1)"), "{err}");
        let err = plan_unlink(&[], "e2", "P", "s2").unwrap_err();
        assert!(err.contains("in no epic"), "{err}");
    }

    #[test]
    fn test_summary_with_marker() {
        assert_eq!(
            summary_with_marker(None).unwrap().as_deref(),
            Some(SHARED_MARKER)
        );
        assert_eq!(
            summary_with_marker(Some("  ")).unwrap().as_deref(),
            Some(SHARED_MARKER)
        );
        assert_eq!(
            summary_with_marker(Some("CRM exit")).unwrap().as_deref(),
            Some("CRM exit [shared-epic]")
        );
        assert_eq!(
            summary_with_marker(Some("x [shared-epic] y")).unwrap(),
            None
        );
        let long = "a".repeat(SUMMARY_MAX - 5);
        let err = summary_with_marker(Some(&long)).unwrap_err();
        assert!(err.contains("255"), "{err}");
    }

    fn arb_links() -> impl Strategy<Value = Vec<EpicLink>> {
        prop::collection::btree_set(0u32..6, 0..5).prop_map(|ns| ns.into_iter().map(link).collect())
    }

    fn arb_mode() -> impl Strategy<Value = LinkMode> {
        prop::sample::select(vec![LinkMode::Exclusive, LinkMode::Move, LinkMode::Shared])
    }

    proptest! {
        // Applying the plan leaves the project where the mode says, and only
        // ever deletes links it was given (never the target's).
        #[test]
        fn prop_plan_link_end_state(
            links in arb_links(),
            target in 0u32..6,
            mode in arb_mode(),
            marked in any::<bool>(),
        ) {
            let t = format!("e{target}");
            let before: BTreeSet<String> = links.iter().map(|l| l.epic_id.clone()).collect();
            match plan_link(&links, Some(&t), mode, marked, "P") {
                Err(_) => {
                    prop_assert_eq!(mode, LinkMode::Exclusive);
                    prop_assert!(!before.contains(&t) && !before.is_empty());
                }
                Ok(plan) => {
                    prop_assert_eq!(plan.create, !before.contains(&t));
                    for r in &plan.remove {
                        prop_assert!(links.contains(r));
                        prop_assert_ne!(&r.epic_id, &t);
                    }
                    let mut after = before.clone();
                    after.insert(t.clone());
                    for r in &plan.remove {
                        after.remove(&r.epic_id);
                    }
                    match mode {
                        LinkMode::Move => prop_assert_eq!(after, BTreeSet::from([t])),
                        LinkMode::Exclusive => prop_assert!(after.len() == 1 || before.contains(&t)),
                        LinkMode::Shared => {
                            prop_assert!(plan.remove.is_empty());
                            prop_assert_eq!(plan.mark_shared, after.len() > 1 && !marked);
                        }
                    }
                    if mode != LinkMode::Shared {
                        prop_assert!(!plan.mark_shared);
                    }
                }
            }
        }

        // The marker is added once: a marked summary is left alone, and the
        // new summary keeps the old text.
        #[test]
        fn prop_marker_is_idempotent(s in "[a-zA-Z \\[\\]-]{0,60}") {
            match summary_with_marker(Some(&s)).unwrap() {
                None => prop_assert!(s.contains(SHARED_MARKER)),
                Some(new) => {
                    prop_assert!(new.contains(s.trim()));
                    prop_assert!(has_shared_marker(Some(&new)));
                    prop_assert_eq!(summary_with_marker(Some(&new)).unwrap(), None);
                }
            }
        }
    }
}
