//! Listing order (PRD M8): a closed set. The value that used to fall back to
//! priority silently (`--sort manual` on 1.8.0) cannot be represented.

use clap::ValueEnum;
use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "lower")]
pub enum SortKey {
    /// Urgent first, no priority last (client side)
    Priority,
    /// Most recently updated first
    #[value(alias = "updatedat")]
    Updated,
    /// Most recently created first
    #[value(alias = "createdat")]
    Created,
    /// Linear's manual order (sortOrder ascending, client side)
    #[value(alias = "sortorder", alias = "position", alias = "order")]
    Manual,
}

impl SortKey {
    /// The API `orderBy`, when Linear sorts; `None` = sorted by lql.
    pub fn api_order_by(self) -> Option<&'static str> {
        match self {
            SortKey::Updated => Some("updatedAt"),
            SortKey::Created => Some("createdAt"),
            SortKey::Priority | SortKey::Manual => None,
        }
    }
}

/// Config values go through clap's own parser (one parser, case-insensitive
/// aliases included): an invalid `[defaults] sort` fails when loading.
impl<'de> Deserialize<'de> for SortKey {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        SortKey::from_str(&s, true).map_err(|_| {
            serde::de::Error::custom(format!(
                "unknown sort \"{s}\". Available: priority, updated, created, manual"
            ))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sort_key_aliases_parse() {
        for (input, want) in [
            ("priority", SortKey::Priority),
            ("updated", SortKey::Updated),
            ("updatedAt", SortKey::Updated),
            ("UPDATED", SortKey::Updated),
            ("created", SortKey::Created),
            ("createdAt", SortKey::Created),
            ("manual", SortKey::Manual),
            ("sortOrder", SortKey::Manual),
            ("position", SortKey::Manual),
            ("order", SortKey::Manual),
        ] {
            assert_eq!(SortKey::from_str(input, true), Ok(want), "{input}");
        }
    }

    #[test]
    fn test_config_invalid_sort_fails_on_load() {
        #[derive(Deserialize)]
        struct D {
            #[allow(dead_code)]
            sort: SortKey,
        }
        assert!(toml::from_str::<D>("sort = \"foo\"").is_err());
        assert!(toml::from_str::<D>("sort = \"Manual\"").is_ok());
    }
}
