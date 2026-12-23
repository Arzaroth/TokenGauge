//! Dated offers during which a provider counts usage at another rate.
//!
//! The provider's percent already includes the offer, so a figure is never
//! rescaled here. What an offer breaks is a line drawn across one of its ends:
//! the same work fills a window at another speed on the other side.

use std::sync::atomic::{AtomicBool, Ordering};

use chrono::{DateTime, Utc};

use crate::payload::ProviderPayload;

struct Promotion {
    provider: &'static str,
    /// Plans the offer leaves out, as the payload labels them.
    excluded: &'static [&'static str],
    offer: Offer,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Offer {
    pub from_ms: i64,
    pub until_ms: i64,
    /// What a unit of usage counts for meanwhile, against 1 outside.
    pub rate: f64,
}

/// In order and never overlapping for one provider. The past ones, and why
/// they are not here, are in `brain/features/usage-promotions.md`.
const PROMOTIONS: &[Promotion] = &[Promotion {
    provider: "claude",
    excluded: &["Claude Free"],
    // 2026-12-21 11:00 to 2027-01-03 16:00, Pacific.
    offer: Offer {
        from_ms: 1_797_879_600_000,
        until_ms: 1_799_020_800_000,
        rate: 0.5,
    },
}];

static ENABLED: AtomicBool = AtomicBool::new(true);

/// Called wherever a config is loaded, so a daemon's reload moves it too.
pub fn apply(enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
}

/// How fast a window's percent moves for the same work, over time.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Meter(Vec<Offer>);

impl Meter {
    pub(crate) fn of(payload: &ProviderPayload) -> Meter {
        // A test measured from the wall clock must not change with the season.
        if cfg!(test) || !ENABLED.load(Ordering::Relaxed) {
            return Meter::default();
        }
        let plan = payload
            .usage
            .as_ref()
            .and_then(|u| u.login_method.as_deref());
        Meter::for_plan(&payload.provider, plan)
    }

    fn for_plan(provider: &str, plan: Option<&str>) -> Meter {
        Meter(
            PROMOTIONS
                .iter()
                .filter(|p| p.provider == provider)
                .filter(|p| plan.is_none_or(|plan| !p.excluded.contains(&plan)))
                .map(|p| p.offer)
                .collect(),
        )
    }

    #[cfg(test)]
    pub(crate) fn new(offers: Vec<Offer>) -> Meter {
        Meter(offers)
    }

    pub(crate) fn rate_at(&self, at: DateTime<Utc>) -> f64 {
        let ms = at.timestamp_millis();
        self.0
            .iter()
            .find(|o| o.from_ms <= ms && ms < o.until_ms)
            .map_or(1.0, |o| o.rate)
    }

    /// The time from `from` to `to`, each stretch weighed by its rate: what
    /// steady work moves the percent in proportion to.
    pub(crate) fn metered_ms(&self, from: i64, to: i64) -> f64 {
        let discounted: f64 = self
            .0
            .iter()
            .map(|o| (to.min(o.until_ms) - from.max(o.from_ms)).max(0) as f64 * (1.0 - o.rate))
            .sum();
        (to - from) as f64 - discounted
    }

    /// How long after `from` steady work has moved the percent by `metered`,
    /// the inverse of [`Meter::metered_ms`].
    pub(crate) fn elapsed_ms(&self, from: i64, metered: f64) -> f64 {
        let (mut at, mut left) = (from as f64, metered);
        for offer in self.0.iter().filter(|o| o.until_ms > from) {
            let before = (offer.from_ms as f64 - at).max(0.0);
            if left <= before {
                break;
            }
            at += before;
            left -= before;
            let during = (offer.until_ms as f64 - at) * offer.rate;
            if left <= during {
                return at + left / offer.rate - from as f64;
            }
            at = offer.until_ms as f64;
            left -= during;
        }
        at + left - from as f64
    }

    /// `points`, oldest first, with every rise turned into what it would have
    /// been outside an offer.
    pub(crate) fn undiscounted(&self, points: &[(i64, u8)]) -> Vec<(i64, f64)> {
        let mut total = 0.0;
        let mut before: Option<(i64, u8)> = None;
        points
            .iter()
            .map(|&(at, used)| {
                total += match before {
                    Some((t0, u0)) => {
                        let rise = f64::from(used) - f64::from(u0);
                        let metered = self.metered_ms(t0, at);
                        if metered > 0.0 {
                            rise * (at - t0) as f64 / metered
                        } else {
                            rise
                        }
                    }
                    None => f64::from(used),
                };
                before = Some((at, used));
                (at, total)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 3_600_000;

    fn half(from: i64, until: i64) -> Meter {
        Meter::new(vec![Offer {
            from_ms: from * HOUR,
            until_ms: until * HOUR,
            rate: 0.5,
        }])
    }

    #[test]
    fn the_holiday_offer_runs_between_its_published_instants() {
        let at = |iso: &str| iso.parse::<DateTime<Utc>>().unwrap();
        let meter = Meter::for_plan("claude", Some("Claude Max"));
        for (iso, rate) in [
            ("2026-12-21T10:59:59-08:00", 1.0),
            ("2026-12-21T11:00:00-08:00", 0.5),
            ("2027-01-03T15:59:59-08:00", 0.5),
            ("2027-01-03T16:00:00-08:00", 1.0),
        ] {
            assert_eq!(meter.rate_at(at(iso)), rate, "{iso}");
        }
    }

    #[test]
    fn an_offer_covers_its_provider_and_not_a_free_plan() {
        assert_ne!(Meter::for_plan("claude", None), Meter::default());
        assert_eq!(
            Meter::for_plan("claude", Some("Claude Free")),
            Meter::default()
        );
        assert_eq!(Meter::for_plan("codex", None), Meter::default());
    }

    #[test]
    fn offers_are_in_order_and_do_not_overlap() {
        for p in PROMOTIONS {
            assert!(p.offer.from_ms < p.offer.until_ms && p.offer.rate > 0.0);
            let offers = Meter::for_plan(p.provider, None).0;
            assert!(offers.windows(2).all(|w| w[0].until_ms <= w[1].from_ms));
        }
    }

    #[test]
    fn elapsed_undoes_metered_on_every_side_of_an_offer() {
        let meter = half(10, 20);
        for (from, to) in [(0, 5), (0, 15), (0, 30), (12, 18), (15, 30), (25, 30)] {
            let (from, to) = (from * HOUR, to * HOUR);
            let metered = meter.metered_ms(from, to);
            assert_eq!(meter.elapsed_ms(from, metered), (to - from) as f64);
        }
        assert_eq!(meter.metered_ms(0, 30 * HOUR), 25.0 * HOUR as f64);
    }

    #[test]
    fn a_rise_seen_during_an_offer_counts_for_what_it_would_have_been() {
        let points = [(0, 0), (10 * HOUR, 10), (20 * HOUR, 20), (30 * HOUR, 25)];
        assert_eq!(
            half(10, 20).undiscounted(&points),
            [
                (0, 0.0),
                (10 * HOUR, 10.0),
                (20 * HOUR, 30.0),
                (30 * HOUR, 35.0)
            ]
        );
    }
}
