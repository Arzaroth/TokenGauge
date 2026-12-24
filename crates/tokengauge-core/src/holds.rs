//! The accounts a provider's 429 said to leave alone, and until when.
//!
//! Kept beside the snapshot and not in it: a wait outlives the figures it came
//! with, and an account can be refused before it ever had any.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::provider::LONGEST_HOLD;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Hold {
    provider: String,
    account_digest: String,
    until: DateTime<Utc>,
}

#[derive(Debug, Default)]
pub(crate) struct Holds(Vec<Hold>);

fn holds_path(cache_file: &Path) -> PathBuf {
    cache_file.with_file_name("tokengauge-holds.json")
}

impl Holds {
    /// The waits still running. One further off than any answer can ask for
    /// was written under another clock and is dropped.
    pub(crate) fn read(cache_file: &Path, now: DateTime<Utc>) -> Self {
        let mut holds: Vec<Hold> = std::fs::read(holds_path(cache_file))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        holds.retain(|h| h.until > now && h.until <= now + LONGEST_HOLD);
        Self(holds)
    }

    pub(crate) fn until(
        &self,
        provider: &str,
        account_digest: Option<&str>,
    ) -> Option<DateTime<Utc>> {
        let digest = account_digest?;
        self.0
            .iter()
            .filter(|h| h.provider == provider && h.account_digest == digest)
            .map(|h| h.until)
            .max()
    }

    /// Add what this refresh was told, to whatever another one wrote since.
    pub(crate) fn record(cache_file: &Path, provider: &str, told: &[(String, DateTime<Utc>)]) {
        if told.is_empty() {
            return;
        }
        let mut holds = Self::read(cache_file, Utc::now());
        let mut changed = false;
        for (digest, until) in told {
            if holds.until(provider, Some(digest)) >= Some(*until) {
                continue;
            }
            holds
                .0
                .retain(|h| h.provider != provider || h.account_digest != *digest);
            holds.0.push(Hold {
                provider: provider.to_owned(),
                account_digest: digest.clone(),
                until: *until,
            });
            changed = true;
        }
        if changed && let Ok(json) = serde_json::to_vec(&holds.0) {
            let _ = crate::write_atomic(&holds_path(cache_file), &json);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    #[test]
    fn a_wait_ends_on_time_and_never_outlasts_the_cap() {
        let dir = crate::credentials::tests::temp_store("holds");
        let cache = dir.join("tokengauge-usage.json");
        let now = Utc::now();
        let soon = now + Duration::minutes(5);
        let later = now + Duration::minutes(20);
        let tell = |provider: &str, account: &str, until| {
            Holds::record(&cache, provider, &[(account.to_string(), until)]);
        };

        tell("claude", "a", later);
        tell("claude", "a", soon);
        tell("claude", "b", soon);
        let holds = Holds::read(&cache, now);
        assert_eq!(holds.until("claude", Some("a")), Some(later));
        assert_eq!(holds.until("claude", Some("b")), Some(soon));
        assert_eq!(holds.until("codex", Some("a")), None);
        assert_eq!(holds.until("claude", None), None);

        let holds = Holds::read(&cache, soon);
        assert_eq!(holds.until("claude", Some("a")), Some(later));
        assert_eq!(holds.until("claude", Some("b")), None);

        let clock_set_back = Holds::read(&cache, now - Duration::days(1));
        assert_eq!(clock_set_back.until("claude", Some("a")), None);

        std::fs::write(holds_path(&cache), "not json").unwrap();
        assert_eq!(Holds::read(&cache, now).until("claude", Some("a")), None);
        tell("claude", "a", soon);
        assert_eq!(
            Holds::read(&cache, now).until("claude", Some("a")),
            Some(soon)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
