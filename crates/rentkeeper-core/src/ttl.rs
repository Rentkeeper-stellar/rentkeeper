//! TTL arithmetic: how long an entry has left and whether it needs attention.
//!
//! An entry is live while `live_until_ledger >= current_ledger`. Once the
//! network passes `live_until_ledger`, a persistent or instance entry is
//! archived and a temporary entry is gone for good.

use serde::Serialize;

use crate::network::SECONDS_PER_LEDGER;

/// Where an entry stands relative to the current ledger and a policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TtlState {
    /// Live, with more ledgers left than the threshold. Shown as `ok`.
    #[serde(rename = "ok")]
    Healthy,
    /// Live, but at or below the threshold: extend it.
    Due,
    /// Past its TTL. Persistent and instance entries need a restore.
    Archived,
    /// The RPC returned nothing for this key.
    Missing,
}

impl TtlState {
    /// Whether this state needs someone (or Rentkeeper) to act.
    pub fn needs_action(self) -> bool {
        !matches!(self, TtlState::Healthy)
    }

    pub fn label(self) -> &'static str {
        match self {
            TtlState::Healthy => "ok",
            TtlState::Due => "due",
            TtlState::Archived => "archived",
            TtlState::Missing => "missing",
        }
    }
}

/// Ledgers left before an entry expires. Zero once it has expired.
pub fn ledgers_left(live_until_ledger: u32, current_ledger: u32) -> u32 {
    live_until_ledger.saturating_sub(current_ledger)
}

/// Whether an entry has passed its TTL.
pub fn is_expired(live_until_ledger: u32, current_ledger: u32) -> bool {
    live_until_ledger < current_ledger
}

/// Classify an entry. `live_until` is `None` when the RPC returned no entry.
pub fn classify(live_until: Option<u32>, current_ledger: u32, threshold_ledgers: u32) -> TtlState {
    match live_until {
        None => TtlState::Missing,
        Some(lu) if is_expired(lu, current_ledger) => TtlState::Archived,
        Some(lu) if ledgers_left(lu, current_ledger) <= threshold_ledgers => TtlState::Due,
        Some(_) => TtlState::Healthy,
    }
}

/// Rough wall-clock time for a number of ledgers, such as `3d 4h` or `12m`.
pub fn humanize_ledgers(ledgers: u32) -> String {
    let secs = u64::from(ledgers) * SECONDS_PER_LEDGER;
    let days = secs / 86_400;
    let hours = (secs % 86_400) / 3_600;
    let minutes = (secs % 3_600) / 60;
    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {minutes}m")
    } else {
        format!("{minutes}m")
    }
}

/// Ledgers in a number of days, at the average close time.
pub fn days_to_ledgers(days: u32) -> u32 {
    let ledgers = u64::from(days) * 86_400 / SECONDS_PER_LEDGER;
    u32::try_from(ledgers).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ledgers_left_counts_down_and_stops_at_zero() {
        assert_eq!(ledgers_left(1_100, 1_000), 100);
        assert_eq!(ledgers_left(1_000, 1_000), 0);
        assert_eq!(ledgers_left(900, 1_000), 0);
    }

    #[test]
    fn entry_is_still_live_on_its_last_ledger() {
        assert!(!is_expired(1_000, 1_000));
        assert!(is_expired(999, 1_000));
    }

    #[test]
    fn classify_covers_every_state() {
        assert_eq!(classify(None, 1_000, 50), TtlState::Missing);
        assert_eq!(classify(Some(999), 1_000, 50), TtlState::Archived);
        assert_eq!(classify(Some(1_050), 1_000, 50), TtlState::Due);
        assert_eq!(classify(Some(1_051), 1_000, 50), TtlState::Healthy);
    }

    #[test]
    fn threshold_boundary_is_inclusive() {
        assert_eq!(classify(Some(1_000), 1_000, 0), TtlState::Due);
    }

    #[test]
    fn json_state_names_match_the_table() {
        for s in [
            TtlState::Healthy,
            TtlState::Due,
            TtlState::Archived,
            TtlState::Missing,
        ] {
            assert_eq!(serde_json::to_value(s).unwrap(), s.label());
        }
    }

    #[test]
    fn humanize_picks_a_sensible_unit() {
        assert_eq!(humanize_ledgers(0), "0m");
        assert_eq!(humanize_ledgers(12), "1m");
        assert_eq!(humanize_ledgers(720), "1h 0m");
        assert_eq!(humanize_ledgers(17_280), "1d 0h");
        assert_eq!(humanize_ledgers(518_400), "30d 0h");
    }

    #[test]
    fn days_to_ledgers_matches_five_second_ledgers() {
        assert_eq!(days_to_ledgers(1), 17_280);
        assert_eq!(days_to_ledgers(30), 518_400);
    }
}
