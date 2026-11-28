//! States of an epic and of the workflow (PRD M9).
//!
//! Values fixed by introspection of the Linear schema on 2026-11-28 (see
//! `docs/linear-schema.md`): `InitiativeStatus` = Proposed | Planned | Active |
//! Completed | Canceled; `ProjectStatusType` = backlog | planned | started |
//! paused | completed | canceled; issue state types = triage | backlog |
//! unstarted | started | completed | canceled | duplicate.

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
///
/// `Duplicate` is its own type since 2026-11-28 (before, Linear's "Duplicate"
/// state was of type `canceled`). It is closed, like `Canceled`, and Linear
/// sets `canceledAt` on it.
///
/// `Unknown` holds a state whose type Linear added after this build. It only
/// comes from [`StateType::from_linear`]; [`StateType::parse`] (user input)
/// never yields it, so no category, alias or flag can resolve to it: such a
/// state is reachable by its exact name or id only, and every other command
/// keeps working.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StateType {
    Triage,
    Backlog,
    Unstarted,
    Started,
    Completed,
    Canceled,
    Duplicate,
    Unknown,
}

impl StateType {
    /// A known category from user input or config; `None` otherwise.
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "triage" => Some(StateType::Triage),
            "backlog" => Some(StateType::Backlog),
            "unstarted" => Some(StateType::Unstarted),
            "started" => Some(StateType::Started),
            "completed" => Some(StateType::Completed),
            "canceled" => Some(StateType::Canceled),
            "duplicate" => Some(StateType::Duplicate),
            _ => None,
        }
    }
    /// The type Linear reports for a state; a value outside the schema is
    /// `Unknown`, never an error and never dropped.
    pub fn from_linear(s: &str) -> Self {
        Self::parse(s).unwrap_or(StateType::Unknown)
    }
    pub fn as_str(self) -> &'static str {
        match self {
            StateType::Triage => "triage",
            StateType::Backlog => "backlog",
            StateType::Unstarted => "unstarted",
            StateType::Started => "started",
            StateType::Completed => "completed",
            StateType::Canceled => "canceled",
            StateType::Duplicate => "duplicate",
            StateType::Unknown => "unknown",
        }
    }
    /// `Unknown` is not closed: lql cannot know, and an open-looking issue is
    /// the visible mistake (a hidden one would be silent).
    pub fn is_closed(self) -> bool {
        match self {
            StateType::Completed | StateType::Canceled | StateType::Duplicate => true,
            StateType::Triage
            | StateType::Backlog
            | StateType::Unstarted
            | StateType::Started
            | StateType::Unknown => false,
        }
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
        assert_eq!(StateType::parse("Duplicate"), Some(StateType::Duplicate));
    }

    #[test]
    fn test_unknown_comes_only_from_linear() {
        assert_eq!(StateType::parse("unknown"), None);
        assert_eq!(StateType::parse("limbo"), None);
        assert_eq!(StateType::from_linear("limbo"), StateType::Unknown);
        assert_eq!(StateType::from_linear("duplicate"), StateType::Duplicate);
    }

    #[test]
    fn test_duplicate_is_closed_like_canceled() {
        assert!(StateType::Duplicate.is_closed());
        assert!(StateType::Canceled.is_closed());
        assert!(!StateType::Unknown.is_closed());
        assert!(!StateType::Triage.is_closed());
    }
}
