//! Usage "pace": are you burning a window's quota faster or slower than a
//! steady even-consumption rate would allow before it resets?
//!
//! Ahead or behind is measured against that even rate, from a single snapshot -
//! used %, window duration, reset time, now. Where the window lands at reset is
//! projected at the window's recent burn when the snapshot carries one
//! ([`crate::window_history`]), and at its average since it opened when not.
//! Ported from CodexBar's `UsagePace`.

use crate::i18n::tf;
use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::payload::Burn;
use crate::promotions::Meter;

/// Hide pace until this fraction of the window has elapsed - early-window
/// numbers are noise.
const MIN_ELAPSED_FRACTION: f64 = 0.03;

/// See [`UsagePace::early`].
const EARLY_FRACTION: f64 = 0.15;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PaceStage {
    OnTrack,
    SlightlyAhead,
    Ahead,
    FarAhead,
    SlightlyBehind,
    Behind,
    FarBehind,
}

impl PaceStage {
    /// Burning faster than the even rate (will run out early).
    pub fn is_ahead(self) -> bool {
        matches!(self, Self::SlightlyAhead | Self::Ahead | Self::FarAhead)
    }

    /// Burning slower than the even rate (headroom to spare).
    pub fn is_behind(self) -> bool {
        matches!(self, Self::SlightlyBehind | Self::Behind | Self::FarBehind)
    }
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct UsagePace {
    pub stage: PaceStage,
    /// actual% - expected%. Positive = ahead/deficit, negative = behind/reserve.
    pub delta_percent: f64,
    /// Where the window lands at reset if the current rate holds.
    pub projected_percent: f64,
    /// Seconds until the window is projected to hit 100%, if that happens before
    /// the reset.
    pub eta_seconds: Option<i64>,
    /// True when the current burn rate lasts to the reset without running out.
    pub will_last_to_reset: bool,
    /// The opening stretch of a window with most of it still unspent, where a
    /// burst of work projects to an early run-out it is far from.
    #[serde(skip)]
    pub early: bool,
}

fn stage_for_delta(delta: f64) -> PaceStage {
    let abs = delta.abs();
    if abs <= 2.0 {
        PaceStage::OnTrack
    } else if abs <= 6.0 {
        if delta >= 0.0 {
            PaceStage::SlightlyAhead
        } else {
            PaceStage::SlightlyBehind
        }
    } else if abs <= 12.0 {
        if delta >= 0.0 {
            PaceStage::Ahead
        } else {
            PaceStage::Behind
        }
    } else if delta >= 0.0 {
        PaceStage::FarAhead
    } else {
        PaceStage::FarBehind
    }
}

impl UsagePace {
    /// Pace for one usage window, or None when it can't be computed: no reset
    /// time, no window duration, past reset, before the window began, or less
    /// than 3% of the window elapsed. A window refilled in place runs from
    /// `opened_at` rather than from a full window before its reset.
    pub fn for_window(
        used_percent: u8,
        window_minutes: Option<u32>,
        resets_at: Option<&str>,
        opened_at: Option<&str>,
        now: DateTime<Utc>,
        burn: Option<&Burn>,
    ) -> Option<Self> {
        Self::metered(
            used_percent,
            window_minutes,
            resets_at,
            opened_at,
            now,
            burn,
            &Meter::default(),
        )
    }

    /// [`UsagePace::for_window`], with steady work moving the percent as
    /// `meter` says it does.
    pub(crate) fn metered(
        used_percent: u8,
        window_minutes: Option<u32>,
        resets_at: Option<&str>,
        opened_at: Option<&str>,
        now: DateTime<Utc>,
        burn: Option<&Burn>,
        meter: &Meter,
    ) -> Option<Self> {
        let minutes = window_minutes.filter(|m| *m > 0)?;
        let reset = DateTime::parse_from_rfc3339(resets_at?)
            .ok()?
            .with_timezone(&Utc);

        let full_secs = f64::from(minutes) * 60.0;
        let duration_secs = opened_at
            .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
            .map(|at| (reset - at.with_timezone(&Utc)).num_seconds() as f64)
            .filter(|secs| *secs > 0.0)
            .map_or(full_secs, |secs| secs.min(full_secs));
        let time_until_reset = (reset - now).num_seconds() as f64;
        if time_until_reset <= 0.0 || time_until_reset > duration_secs {
            return None;
        }

        let elapsed = (duration_secs - time_until_reset).clamp(0.0, duration_secs);
        if elapsed < duration_secs * MIN_ELAPSED_FRACTION {
            return None;
        }

        let now_ms = now.timestamp_millis();
        let opened_ms = now_ms - (elapsed * 1000.0) as i64;
        let reset_ms = now_ms + (time_until_reset * 1000.0) as i64;
        let spent_secs = meter.metered_ms(opened_ms, now_ms) / 1000.0;
        let left_secs = meter.metered_ms(now_ms, reset_ms) / 1000.0;

        let expected = (spent_secs / (spent_secs + left_secs) * 100.0).clamp(0.0, 100.0);
        let actual = f64::from(used_percent).clamp(0.0, 100.0);
        let delta = actual - expected;

        // Percent per second outside any offer.
        let rate = burn.map_or(actual / spent_secs, |b| {
            b.per_hour / 3600.0 / meter.rate_at(now)
        });
        let (eta_seconds, will_last_to_reset) = if actual >= 100.0 {
            (Some(0), false)
        } else if rate > 0.0 {
            let candidate = (100.0 - actual) / rate;
            if candidate >= left_secs {
                (None, true)
            } else {
                let eta = meter.elapsed_ms(now_ms, candidate * 1000.0) / 1000.0;
                (Some(eta.round() as i64), false)
            }
        } else {
            // No usage yet: it lasts to reset by definition.
            (None, true)
        };

        Some(Self {
            stage: stage_for_delta(delta),
            delta_percent: delta,
            projected_percent: (actual + rate * left_secs).clamp(0.0, 100.0),
            eta_seconds,
            will_last_to_reset,
            early: elapsed < duration_secs * EARLY_FRACTION && actual <= 50.0,
        })
    }

    /// Compact projection badge for the bar/menu: where the window lands at
    /// reset (`ends ~16%`), or when it runs out first (`empty in 2h 15m`).
    pub fn badge(&self) -> String {
        match self.eta_seconds {
            Some(seconds) => tf!("empty in {eta}", eta = format_eta(seconds)),
            None => tf!(
                "ends ~{percent}%",
                percent = self.projected_percent.round() as i64
            ),
        }
    }
}

/// A projection is a guess; two components is as much precision as it earns.
/// The reset time beside it shows three, because that one is the provider's
/// own number.
fn format_eta(seconds: i64) -> String {
    crate::fmt::format_duration(seconds.max(0) / 60, 2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::promotions::Offer;
    use chrono::Duration;

    /// Half rate from `from` to `until`, in hours from `now`.
    fn half_rate(now: DateTime<Utc>, from: i64, until: i64) -> Meter {
        Meter::new(vec![Offer {
            from_ms: (now + Duration::hours(from)).timestamp_millis(),
            until_ms: (now + Duration::hours(until)).timestamp_millis(),
            rate: 0.5,
        }])
    }

    fn weekly(
        used: u8,
        hours_left: i64,
        now: DateTime<Utc>,
        burn: f64,
        meter: &Meter,
    ) -> UsagePace {
        let burn = Burn {
            per_hour: burn,
            over_minutes: 1440,
        };
        let reset = at(now, hours_left * 60);
        UsagePace::metered(
            used,
            Some(10080),
            Some(&reset),
            None,
            now,
            Some(&burn),
            meter,
        )
        .unwrap()
    }

    #[test]
    fn work_left_after_an_offer_fills_the_window_at_the_full_rate() {
        let now = Utc::now();
        let pace = weekly(30, 120, now, 0.4, &half_rate(now, -200, 72));
        assert_eq!(pace.badge(), "ends ~97%");
        // The same burn with the reset inside the offer.
        let inside = weekly(30, 120, now, 0.4, &half_rate(now, -200, 200));
        assert_eq!(inside.badge(), "ends ~78%");
    }

    #[test]
    fn a_run_out_past_the_end_of_an_offer_comes_sooner() {
        let now = Utc::now();
        // 30 points by the end of the offer, the other 20 at twice the speed.
        let pace = weekly(50, 120, now, 0.5, &half_rate(now, -200, 60));
        assert_eq!(pace.eta_seconds, Some(80 * 3600));
        assert!(!pace.will_last_to_reset);
    }

    #[test]
    fn steady_work_is_on_track_across_the_end_of_an_offer() {
        let now = Utc::now();
        // Half the week at half rate, then half at full: a third by now.
        let pace = weekly(33, 84, now, 33.0 / 84.0, &half_rate(now, -84, 0));
        assert_eq!(pace.stage, PaceStage::OnTrack);
        let plain = weekly(33, 84, now, 33.0 / 84.0, &Meter::default());
        assert!(plain.stage.is_behind());
    }

    fn at(now: DateTime<Utc>, mins_until_reset: i64) -> String {
        (now + Duration::minutes(mins_until_reset)).to_rfc3339()
    }

    /// ai-usagebar #390: a burst in the first stretch of a week projects to
    /// a run-out that is days away, with most of the week unspent.
    #[test]
    fn the_opening_stretch_with_most_left_is_early() {
        let now = Utc::now();
        let week = 10080;
        // 10% into the week, 30% spent: far ahead, but early.
        let early =
            UsagePace::for_window(30, Some(week), Some(&at(now, 9072)), None, now, None).unwrap();
        assert!(early.stage.is_ahead());
        assert!(early.early);
        assert_eq!(crate::Tone::for_pace(&early), crate::Tone::Warn);
        // The same burst past half the allowance is not early any more.
        let spent =
            UsagePace::for_window(60, Some(week), Some(&at(now, 9072)), None, now, None).unwrap();
        assert!(!spent.early);
        assert_eq!(crate::Tone::for_pace(&spent), crate::Tone::Critical);
        // Nor is it a fifth of the way in.
        let later =
            UsagePace::for_window(40, Some(week), Some(&at(now, 8064)), None, now, None).unwrap();
        assert!(!later.early);
        assert_eq!(crate::Tone::for_pace(&later), crate::Tone::Critical);
    }

    #[test]
    fn ahead_of_pace_flags_deficit() {
        let now = Utc::now();
        // 5h window, half elapsed (expected ~50%), but 80% used -> far ahead.
        let pace =
            UsagePace::for_window(80, Some(300), Some(&at(now, 150)), None, now, None).unwrap();
        assert!(pace.stage.is_ahead());
        assert!(pace.delta_percent > 12.0);
        // Burning at 80%/150min -> runs out before the 150 min remaining.
        assert!(!pace.will_last_to_reset);
        assert!(pace.eta_seconds.is_some());
        assert!(pace.badge().starts_with("empty in "));
    }

    #[test]
    fn behind_pace_flags_reserve_and_lasts() {
        let now = Utc::now();
        // Half elapsed, only 10% used -> far behind, lasts to reset.
        let pace =
            UsagePace::for_window(10, Some(300), Some(&at(now, 150)), None, now, None).unwrap();
        assert!(pace.stage.is_behind());
        assert!(pace.will_last_to_reset);
        // 10% at half the window -> lands near 20% at reset.
        assert_eq!(pace.projected_percent.round() as i64, 20);
        assert_eq!(pace.badge(), "ends ~20%");
    }

    #[test]
    fn none_before_3pct_elapsed() {
        let now = Utc::now();
        // 5h window, only 1 min elapsed (< 3%).
        assert!(
            UsagePace::for_window(1, Some(300), Some(&at(now, 299)), None, now, None).is_none()
        );
    }

    #[test]
    fn none_without_window_or_reset() {
        let now = Utc::now();
        assert!(UsagePace::for_window(50, None, Some(&at(now, 100)), None, now, None).is_none());
        assert!(UsagePace::for_window(50, Some(300), None, None, now, None).is_none());
    }

    #[test]
    fn none_when_past_reset() {
        let now = Utc::now();
        assert!(
            UsagePace::for_window(50, Some(300), Some(&at(now, -5)), None, now, None).is_none()
        );
    }

    fn burning(per_hour: f64) -> Burn {
        Burn {
            per_hour,
            over_minutes: 60,
        }
    }

    #[test]
    fn a_window_that_slowed_down_lands_where_its_recent_burn_takes_it() {
        let now = Utc::now();
        // Half the five hours gone and 80% spent: far ahead of the even rate,
        // and empty within the hour at its average. Lately it moves 4% an hour.
        let reset = at(now, 150);
        let pace =
            UsagePace::for_window(80, Some(300), Some(&reset), None, now, Some(&burning(4.0)))
                .unwrap();
        assert!(pace.stage.is_ahead());
        assert!(pace.will_last_to_reset);
        assert_eq!(pace.badge(), "ends ~90%");
    }

    #[test]
    fn a_window_that_sped_up_runs_out_at_its_recent_burn() {
        let now = Utc::now();
        // 10% at half time would end near 20%; at 40% an hour it is gone in 2h 15m.
        let reset = at(now, 150);
        let pace =
            UsagePace::for_window(10, Some(300), Some(&reset), None, now, Some(&burning(40.0)))
                .unwrap();
        assert!(pace.stage.is_behind());
        assert!(!pace.will_last_to_reset);
        assert_eq!(pace.badge(), "empty in 2h 15m");
    }

    #[test]
    fn a_window_that_stopped_moving_ends_where_it_is() {
        let now = Utc::now();
        let reset = at(now, 150);
        let pace =
            UsagePace::for_window(35, Some(300), Some(&reset), None, now, Some(&burning(0.0)))
                .unwrap();
        assert!(pace.will_last_to_reset);
        assert_eq!(pace.badge(), "ends ~35%");
    }

    #[test]
    fn a_full_window_is_empty_now_however_quiet_it_went() {
        let now = Utc::now();
        let reset = at(now, 150);
        let quiet =
            UsagePace::for_window(100, Some(300), Some(&reset), None, now, Some(&burning(0.0)))
                .unwrap();
        let average = UsagePace::for_window(100, Some(300), Some(&reset), None, now, None).unwrap();
        assert_eq!(quiet.eta_seconds, Some(0));
        assert!(!quiet.will_last_to_reset);
        assert_eq!(quiet.badge(), average.badge());
    }

    #[test]
    fn a_week_refilled_in_place_is_paced_from_its_refill() {
        let now = Utc::now();
        let week = 10080;
        let reset = at(now, 3 * 1440);
        let refilled = at(now, -1440);
        let whole = UsagePace::for_window(30, Some(week), Some(&reset), None, now, None).unwrap();
        assert_eq!(whole.stage, PaceStage::FarBehind);
        let pace = UsagePace::for_window(30, Some(week), Some(&reset), Some(&refilled), now, None)
            .unwrap();
        assert!((pace.delta_percent - 5.0).abs() < 0.01, "{pace:?}");
        assert_eq!(pace.stage, PaceStage::SlightlyAhead);
        assert!(!pace.will_last_to_reset, "30% a day empties a 3-day rest");
    }

    #[test]
    fn an_opening_before_the_window_could_have_is_the_window_itself() {
        let now = Utc::now();
        let reset = at(now, 150);
        let long_ago = at(now, -1440);
        let pace =
            UsagePace::for_window(50, Some(300), Some(&reset), Some(&long_ago), now, None).unwrap();
        assert!(pace.delta_percent.abs() < 0.01, "{pace:?}");
    }
}
