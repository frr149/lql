//! Why agents reach for `lql raw`, and what covers each need (PRD M12).
//!
//! `coverage` is an exhaustive match: a new need with neither a command nor a
//! declared non-goal does not compile. The `raw` hint (T09) prints exactly
//! `coverage(need)`, so the hint and the coverage table cannot diverge.

use serde::{Deserialize, Serialize};

/// The needs observed in the 26 `raw` calls analysed by the PRD.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RawNeed {
    EpicOrder,
    Relations,
    Reposition,
    FieldLookup,
    EpicStatus,
    Attach,
    TeamStates,
    History,
    CanceledFilter,
    DuplicateRelation,
    ClearDue,
    DeleteIssue,
}

impl RawNeed {
    pub const ALL: [RawNeed; 12] = [
        RawNeed::EpicOrder,
        RawNeed::Relations,
        RawNeed::Reposition,
        RawNeed::FieldLookup,
        RawNeed::EpicStatus,
        RawNeed::Attach,
        RawNeed::TeamStates,
        RawNeed::History,
        RawNeed::CanceledFilter,
        RawNeed::DuplicateRelation,
        RawNeed::ClearDue,
        RawNeed::DeleteIssue,
    ];
}

/// An lql command that covers a need.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoveringCommand {
    EpicView,
    EpicViewRelations,
    ViewRelations,
    EpicMove,
    ViewJson,
    EpicUpdateStatus,
    Attach,
    States,
    History,
    ListCanceledSince,
    RelateDuplicateOf,
    UpdateDueNone,
}

impl CoveringCommand {
    /// The invocation the `raw` hint suggests.
    pub fn usage(self) -> &'static str {
        match self {
            Self::EpicView => "lql epic view <EPIC>",
            Self::EpicViewRelations => "lql epic view <EPIC> --relations",
            Self::ViewRelations => "lql view <ID>",
            Self::EpicMove => "lql epic move <EPIC> <ID>... --first|--last|--after <ID>|--before <ID>",
            Self::ViewJson => "lql view <ID> --json (id, url, title, description, comments, dueDate)",
            Self::EpicUpdateStatus => "lql epic update <EPIC> --status <planned|active|completed|canceled>",
            Self::Attach => "lql attach <ID> <FILE>",
            Self::States => "lql states --team <TEAM>",
            Self::History => "lql history <ID>",
            Self::ListCanceledSince => "lql list --canceled-since <DATE>",
            Self::RelateDuplicateOf => "lql relate <ID> duplicate-of <CANONICAL>",
            Self::UpdateDueNone => "lql update <ID> --due none",
        }
    }
}

/// A need lql deliberately does not cover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NonGoal {
    /// Destructive; the supported flow is Canceled or Duplicate.
    DeleteIssue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coverage {
    Command(CoveringCommand),
    NonGoal(NonGoal),
}

pub fn coverage(need: RawNeed) -> Coverage {
    use CoveringCommand as C;
    match need {
        RawNeed::EpicOrder => Coverage::Command(C::EpicView),
        RawNeed::Relations => Coverage::Command(C::EpicViewRelations),
        RawNeed::Reposition => Coverage::Command(C::EpicMove),
        RawNeed::FieldLookup => Coverage::Command(C::ViewJson),
        RawNeed::EpicStatus => Coverage::Command(C::EpicUpdateStatus),
        RawNeed::Attach => Coverage::Command(C::Attach),
        RawNeed::TeamStates => Coverage::Command(C::States),
        RawNeed::History => Coverage::Command(C::History),
        RawNeed::CanceledFilter => Coverage::Command(C::ListCanceledSince),
        RawNeed::DuplicateRelation => Coverage::Command(C::RelateDuplicateOf),
        RawNeed::ClearDue => Coverage::Command(C::UpdateDueNone),
        RawNeed::DeleteIssue => Coverage::NonGoal(NonGoal::DeleteIssue),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::{Anonymized, Fixture};

    /// The 26 `raw` calls of the PRD, anonymized (T00).
    pub(crate) fn raw_case_names() -> Vec<String> {
        let dir = crate::fixtures::fixtures_dir().join("raw_cases");
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| format!("raw_cases/{}", e.unwrap().file_name().to_string_lossy()))
            .filter(|n| n.ends_with(".json"))
            .collect();
        names.sort();
        names
    }

    #[test]
    fn test_every_raw_case_deserializes_its_need() {
        let names = raw_case_names();
        assert_eq!(names.len(), 26, "the PRD analysed 26 raw calls: {names:?}");
        for name in names {
            let f = Fixture::<Anonymized>::load(&name);
            let needs: Vec<RawNeed> = serde_json::from_value(f.json()["needs"].clone())
                .unwrap_or_else(|e| panic!("{name}: unknown need: {e}"));
            assert!(!needs.is_empty(), "{name} declares no need");
        }
    }

    #[test]
    fn test_only_delete_is_a_non_goal() {
        let non_goals: Vec<RawNeed> = RawNeed::ALL
            .into_iter()
            .filter(|n| matches!(coverage(*n), Coverage::NonGoal(_)))
            .collect();
        assert_eq!(non_goals, vec![RawNeed::DeleteIssue]);
    }
}
