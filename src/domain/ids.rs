//! Identifiers (PRD M1): the human key (`KC-218`) vs Linear's UUID.
//!
//! argv only ever yields an [`IssueKey`]; mutations only ever take an
//! [`IssueUuid`], which is built from a Linear response. Passing `"KC-218"` as
//! a mutation id, or asking the user for a UUID, cannot be written.
//! This module is the single place that parses identifiers (enforced by the
//! `test_single_uuid_parser` meta-test).

use serde::{Deserialize, Serialize};
use std::fmt;
use std::num::NonZeroU32;
use std::str::FromStr;

/// Team key, ASCII upper case (`KC`, `PROD`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
pub struct TeamKey(String);

impl TeamKey {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for TeamKey {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let up = s.trim().to_ascii_uppercase();
        if !up.is_empty()
            && up.chars().all(|c| c.is_ascii_alphanumeric())
            && up.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        {
            Ok(Self(up))
        } else {
            Err(format!("Invalid team key \"{s}\""))
        }
    }
}

impl fmt::Display for TeamKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Human issue key: `TEAM-N`, N ≥ 1. Parsed case-insensitively, stored upper case.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct IssueKey {
    team: TeamKey,
    number: NonZeroU32,
}

impl IssueKey {
    pub fn team(&self) -> &TeamKey {
        &self.team
    }
    pub fn number(&self) -> u32 {
        self.number.get()
    }
}

impl FromStr for IssueKey {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let invalid = || format!("Invalid issue identifier \"{s}\". Expected format: TEAM-123");
        let (team, num) = s.trim().split_once('-').ok_or_else(invalid)?;
        let team: TeamKey = team.parse().map_err(|_| invalid())?;
        if num.is_empty() || !num.chars().all(|c| c.is_ascii_digit()) {
            return Err(format!("Invalid issue number in \"{s}\""));
        }
        let number = num
            .parse::<u32>()
            .ok()
            .and_then(NonZeroU32::new)
            .ok_or_else(|| format!("Invalid issue number in \"{s}\""))?;
        Ok(Self { team, number })
    }
}

impl fmt::Display for IssueKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}-{}", self.team, self.number)
    }
}

impl Serialize for IssueKey {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for IssueKey {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

/// Strict shape check used by argv middleware: already upper case, `TEAM-N`.
pub fn looks_like_issue_key(s: &str) -> bool {
    s == s.to_ascii_uppercase() && s.parse::<IssueKey>().is_ok()
}

/// Whether a string is shaped like a UUID (`8-4-4-4-12` hex with hyphens).
pub fn looks_like_uuid(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(i, &c)| match i {
            8 | 13 | 18 | 23 => c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
}

macro_rules! linear_id {
    ($(#[$m:meta])* $name:ident) => {
        $(#[$m])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            pub fn as_str(&self) -> &str {
                &self.0
            }
            /// Only for values read from a Linear response (or a test double
            /// mimicking one). Never from argv.
            pub fn from_linear(s: impl Into<String>) -> Self {
                Self(s.into())
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

linear_id!(
    /// Linear's internal issue id (UUID). Mutations take this, never an `IssueKey`.
    IssueUuid
);
linear_id!(
    /// Linear project id.
    ProjectId
);
linear_id!(
    /// Linear initiative (epic) id.
    InitiativeId
);
linear_id!(
    /// Linear workflow state id.
    StateId
);
linear_id!(
    /// Linear label id.
    LabelId
);
linear_id!(
    /// Linear team id.
    TeamId
);

/// An initiative slug (`c5ab34b9961b`, `pre-locale`): letters, digits, '-'.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SlugId(String);

impl SlugId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// How the user names an epic: its slug, its UUID or its name. A Linear
/// initiative URL is parsed to its slug at the border. Text that cannot be a
/// slug (spaces, accents, punctuation) is a name; a slug-shaped word may also
/// be a one-word name, so the lookup tries both (slug or id first).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum EpicRef {
    Slug(SlugId),
    Id(InitiativeId),
    Name(String),
}

impl FromStr for EpicRef {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let trimmed = s.trim();
        // Only `/initiative/` or `://` make a URL; any other `/` belongs to a
        // name ("A/B testing").
        let candidate = if let Some((_, rest)) = trimmed.split_once("/initiative/") {
            rest.split('/').next().unwrap_or(rest)
        } else if trimmed.contains("://") {
            return Err(format!(
                "\"{s}\" is not a Linear initiative URL (expected …/initiative/<slug>)"
            ));
        } else {
            trimmed
        };
        if looks_like_uuid(candidate) {
            return Ok(EpicRef::Id(InitiativeId(candidate.to_string())));
        }
        if !candidate.is_empty()
            && candidate
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-')
        {
            return Ok(EpicRef::Slug(SlugId(candidate.to_string())));
        }
        if candidate.is_empty() {
            return Err(format!(
                "Invalid epic reference \"{s}\". Use its slug, UUID, name or Linear URL (see lql epic list)"
            ));
        }
        Ok(EpicRef::Name(candidate.to_string()))
    }
}

impl fmt::Display for EpicRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EpicRef::Slug(s) => f.write_str(s.as_str()),
            EpicRef::Id(i) => f.write_str(i.as_str()),
            EpicRef::Name(n) => f.write_str(n),
        }
    }
}

/// A resolved issue: the key the user typed and the UUID Linear uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueRef {
    pub key: IssueKey,
    pub uuid: IssueUuid,
}

/// A project as lql reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectRef {
    pub id: ProjectId,
    pub name: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn test_issue_key_parses_and_normalizes() {
        let k: IssueKey = "prod-587".parse().unwrap();
        assert_eq!(k.to_string(), "PROD-587");
        assert_eq!(k.team().as_str(), "PROD");
        assert_eq!(k.number(), 587);
    }

    #[test]
    fn test_issue_key_rejects_malformed() {
        for bad in [
            "", "PROD587", "PROD-abc", "PROD-0", "-5", "PROD-", "PR OD-1", "PROD-+1",
        ] {
            assert!(bad.parse::<IssueKey>().is_err(), "{bad} should be rejected");
        }
    }

    #[test]
    fn test_looks_like_issue_key_is_strict_about_case() {
        assert!(looks_like_issue_key("PROD-587"));
        assert!(!looks_like_issue_key("prod-587"));
        assert!(!looks_like_issue_key("PROD-x"));
    }

    #[test]
    fn test_looks_like_uuid_accepts_uuid_rejects_slug() {
        assert!(looks_like_uuid("c61ca0d2-d4f9-45a2-acdf-688e588f45a8"));
        assert!(!looks_like_uuid("c5ab34b9961b"));
        assert!(!looks_like_uuid("KC-218"));
        // A Linear initiative slugId is 12 hex chars, not a UUID: feeding it to
        // an `id` filter triggers "Argument Validation Error".
        assert!(!looks_like_uuid("d9994a56fc60"));
        assert!(!looks_like_uuid("pre-locale"));
        assert!(!looks_like_uuid(""));
        assert!(!looks_like_uuid("bac8bf6d-b199-4a74-91a9-657adeac8abZ"));
    }

    #[test]
    fn test_epic_ref_parses_a_name() {
        assert_eq!(
            "Fuente única y calendarios".parse::<EpicRef>().unwrap(),
            EpicRef::Name("Fuente única y calendarios".into())
        );
        assert_eq!(
            "  two words ".parse::<EpicRef>().unwrap().to_string(),
            "two words"
        );
    }

    // 28-nov: `lql epic view "A/B testing"` failed with "Invalid epic
    // reference". Only `://` or `/initiative/` make a URL; any other `/` is
    // part of a name.
    #[test]
    fn test_epic_ref_name_may_contain_a_slash() {
        for name in ["A/B testing", "a/b", "ES/EN: textos", "trailing/"] {
            assert_eq!(
                name.parse::<EpicRef>(),
                Ok(EpicRef::Name(name.into())),
                "{name:?}"
            );
        }
    }

    #[test]
    fn test_epic_ref_parse() {
        assert_eq!(
            "pre-locale".parse::<EpicRef>().unwrap().to_string(),
            "pre-locale"
        );
        assert_eq!(
            "https://linear.app/example-org/initiative/pre-locale/some-title"
                .parse::<EpicRef>()
                .unwrap(),
            EpicRef::Slug(SlugId("pre-locale".into()))
        );
        assert!(matches!(
            "bac8bf6d-b199-4a74-91a9-657adeac8ab4".parse::<EpicRef>(),
            Ok(EpicRef::Id(_))
        ));
        for bad in ["", "  ", "https://linear.app/example-org/project/x"] {
            assert!(
                bad.parse::<EpicRef>().is_err(),
                "{bad:?} should be rejected"
            );
        }
    }

    proptest! {
        #[test]
        fn prop_issue_key_round_trip(team in "[A-Z][A-Z0-9]{0,5}", n in 1u32..100_000) {
            let s = format!("{team}-{n}");
            let k: IssueKey = s.parse().unwrap();
            prop_assert_eq!(k.to_string(), s);
        }
    }
}
