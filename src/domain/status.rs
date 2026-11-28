//! States of an epic and of the workflow (PRD M9).
//!
//! Values fixed by introspection of the Linear schema on 2026-11-28 (see
//! `docs/linear-schema.md`): `InitiativeStatus` = Proposed | Planned | Active |
//! Completed | Canceled; `ProjectStatusType` = backlog | planned | started |
//! paused | completed | canceled; issue state types = triage | backlog |
//! unstarted | started | completed | canceled.

use clap::ValueEnum;
use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum InitiativeStatus {
    Proposed,
    Planned,
    Active,
    Completed,
    Canceled,
}

impl InitiativeStatus {
    pub fn api_name(self) -> &'static str {
        match self {
            InitiativeStatus::Proposed => "Proposed",
            InitiativeStatus::Planned => "Planned",
            InitiativeStatus::Active => "Active",
            InitiativeStatus::Completed => "Completed",
            InitiativeStatus::Canceled => "Canceled",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProjectStatusType {
    Backlog,
    Planned,
    Started,
    Paused,
    Completed,
    Canceled,
}

/// What `lql epic update --status` accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum EpicStatus {
    Planned,
    Active,
    #[value(alias = "done")]
    Completed,
    #[value(alias = "cancelled")]
    Canceled,
}

/// Total mapping to both levels: an epic status change never touches only
/// the initiative or only its project (25-nov: two raw mutations by hand).
pub fn epic_status_targets(s: EpicStatus) -> (InitiativeStatus, ProjectStatusType) {
    match s {
        EpicStatus::Planned => (InitiativeStatus::Planned, ProjectStatusType::Planned),
        EpicStatus::Active => (InitiativeStatus::Active, ProjectStatusType::Started),
        EpicStatus::Completed => (InitiativeStatus::Completed, ProjectStatusType::Completed),
        EpicStatus::Canceled => (InitiativeStatus::Canceled, ProjectStatusType::Canceled),
    }
}

/// Category of a workflow state. Replaces `StateInfo.state_type: String`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StateType {
    Triage,
    Backlog,
    Unstarted,
    Started,
    Completed,
    Canceled,
}

impl StateType {
    pub fn parse(s: &str) -> Option<Self> {
        serde_json::from_value(serde_json::Value::String(s.to_ascii_lowercase())).ok()
    }
    pub fn as_str(self) -> &'static str {
        match self {
            StateType::Triage => "triage",
            StateType::Backlog => "backlog",
            StateType::Unstarted => "unstarted",
            StateType::Started => "started",
            StateType::Completed => "completed",
            StateType::Canceled => "canceled",
        }
    }
    pub fn is_closed(self) -> bool {
        matches!(self, StateType::Completed | StateType::Canceled)
    }
}

impl fmt::Display for StateType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_epic_status_targets_both_levels() {
        assert_eq!(
            epic_status_targets(EpicStatus::Canceled),
            (InitiativeStatus::Canceled, ProjectStatusType::Canceled)
        );
        assert_eq!(
            epic_status_targets(EpicStatus::Active),
            (InitiativeStatus::Active, ProjectStatusType::Started)
        );
        assert_eq!(
            EpicStatus::from_str("done", true),
            Ok(EpicStatus::Completed)
        );
    }

    #[test]
    fn test_state_type_parse() {
        assert_eq!(StateType::parse("Canceled"), Some(StateType::Canceled));
        assert_eq!(StateType::parse("nonsense"), None);
    }
}
