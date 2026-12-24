//! Model prices, from LiteLLM's table.
//!
//! TokenGauge reads the token counts itself but does not maintain a price map:
//! that is the part which goes silently wrong every time a model ships. Prices
//! come from the same community table ccusage rates against
//! (`model_prices_and_context_window.json`), cached beside the snapshot and
//! backed by a vendored copy so a cold, offline machine still shows a figure.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result};
use chrono::{Datelike, NaiveDate};
use serde::{Deserialize, Serialize};

use inferfolio::usage::export::TypeCosts;

use super::TokenCounts;
use crate::model_to_provider;

const LITELLM_URL: &str =
    "https://raw.githubusercontent.com/BerriAI/litellm/main/model_prices_and_context_window.json";

/// Prices for the models TokenGauge can attribute, sliced out of the full
/// LiteLLM table (3176 entries, 1.8MB) at vendor time.
const VENDORED_PRICES: &str = include_str!("prices.json");

/// Per-month overrides for the models whose price a vendor actually moved,
/// sliced the same way. See [`PriceArchive`].
const VENDORED_ARCHIVE: &str = include_str!("price-archive.json");

/// How long a downloaded table is served before a refresh is attempted. Prices
/// change on the order of months; the fetch only exists so a new model gets a
/// number without waiting for a TokenGauge release.
const PRICE_TTL: Duration = Duration::from_secs(24 * 60 * 60);

/// Per-token prices in USD. Field names match LiteLLM's so the same struct
/// parses the upstream table and our slimmed cache.
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize, Serialize)]
#[serde(from = "RawPrice", into = "RawPrice")]
pub struct ModelPrice {
    pub input: f64,
    pub output: f64,
    pub cache_write_5m: f64,
    /// A 1h cache write costs about 60% more than the 5m one, and on this
    /// machine 97.7% of cache-creation tokens are 1h writes: most of the cache
    /// bill rides on telling the two apart.
    pub cache_write_1h: f64,
    pub cache_read: f64,
    /// What a request whose prompt runs past a threshold is billed instead,
    /// for every token of it: Anthropic's past 200k, OpenAI's past 272k.
    pub long_context: Option<LongContext>,
    /// What the same request costs on a faster or slower service tier.
    pub tiers: ServiceTiers,
}

/// The service tier a request ran on. Codex's Fast mode is `Priority`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ServiceTier {
    #[default]
    Standard,
    Priority,
    Flex,
    Ultrafast,
}

impl ServiceTier {
    /// Codex's spellings, ccusage's mapping: `fast` is the priority tier.
    /// An unknown name is no tier at all, never the one before it.
    pub fn from_codex(name: &str) -> Option<Self> {
        match name {
            "default" | "standard" => Some(Self::Standard),
            "fast" | "priority" => Some(Self::Priority),
            "flex" => Some(Self::Flex),
            "ultrafast" => Some(Self::Ultrafast),
            _ => None,
        }
    }
}

/// LiteLLM's suffixes for the three tiers it prices apart.
const TIER_SUFFIXES: [(ServiceTier, &str); 3] = [
    (ServiceTier::Priority, "_priority"),
    (ServiceTier::Flex, "_flex"),
    (ServiceTier::Ultrafast, "_ultrafast"),
];

/// A service tier's prices. A price left at zero is one the table does not
/// list for the tier.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TierRates {
    pub input: f64,
    pub output: f64,
    pub cache_write_5m: f64,
    pub cache_write_1h: f64,
    pub cache_read: f64,
    pub long_context: Option<LongContext>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ServiceTiers {
    pub priority: Option<TierRates>,
    pub flex: Option<TierRates>,
    pub ultrafast: Option<TierRates>,
}

impl ServiceTiers {
    fn get(&self, tier: ServiceTier) -> Option<&TierRates> {
        match tier {
            ServiceTier::Standard => None,
            ServiceTier::Priority => self.priority.as_ref(),
            ServiceTier::Flex => self.flex.as_ref(),
            ServiceTier::Ultrafast => self.ultrafast.as_ref(),
        }
    }

    fn get_mut(&mut self, tier: ServiceTier) -> Option<&mut Option<TierRates>> {
        match tier {
            ServiceTier::Standard => None,
            ServiceTier::Priority => Some(&mut self.priority),
            ServiceTier::Flex => Some(&mut self.flex),
            ServiceTier::Ultrafast => Some(&mut self.ultrafast),
        }
    }
}

/// A long-context tier. A price left at zero is one the tier does not move.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LongContext {
    /// Prompt tokens - input, cache reads and cache writes - past which it
    /// applies.
    pub above: u64,
    pub input: f64,
    pub output: f64,
    pub cache_write_5m: f64,
    pub cache_write_1h: f64,
    pub cache_read: f64,
}

/// LiteLLM's names for the five prices. A tier is the same name with
/// `_above_<N>k_tokens` on the end.
const PRICE_FIELDS: [&str; 5] = [
    "input_cost_per_token",
    "output_cost_per_token",
    "cache_creation_input_token_cost",
    "cache_creation_input_token_cost_above_1hr",
    "cache_read_input_token_cost",
];

#[derive(Deserialize, Serialize)]
struct RawPrice {
    #[serde(default)]
    input_cost_per_token: f64,
    #[serde(default)]
    output_cost_per_token: f64,
    #[serde(default)]
    cache_creation_input_token_cost: f64,
    #[serde(default)]
    cache_creation_input_token_cost_above_1hr: f64,
    #[serde(default)]
    cache_read_input_token_cost: f64,
    /// The rest of a LiteLLM entry, where the tiers are. Only they are written
    /// back.
    #[serde(flatten)]
    rest: BTreeMap<String, serde_json::Value>,
}

impl From<RawPrice> for ModelPrice {
    fn from(raw: RawPrice) -> Self {
        Self {
            input: raw.input_cost_per_token,
            output: raw.output_cost_per_token,
            cache_write_5m: raw.cache_creation_input_token_cost,
            cache_write_1h: raw.cache_creation_input_token_cost_above_1hr,
            cache_read: raw.cache_read_input_token_cost,
            long_context: long_context(&raw.rest, ""),
            tiers: service_tiers(&raw.rest),
        }
    }
}

fn service_tiers(rest: &BTreeMap<String, serde_json::Value>) -> ServiceTiers {
    let mut tiers = ServiceTiers::default();
    for (tier, suffix) in TIER_SUFFIXES {
        let price = |field: &str| {
            rest.get(&format!("{field}{suffix}"))
                .and_then(serde_json::Value::as_f64)
                .filter(|v| v.is_finite() && *v > 0.0)
                .unwrap_or(0.0)
        };
        let rates = TierRates {
            input: price(PRICE_FIELDS[0]),
            output: price(PRICE_FIELDS[1]),
            cache_write_5m: price(PRICE_FIELDS[2]),
            cache_write_1h: price(PRICE_FIELDS[3]),
            cache_read: price(PRICE_FIELDS[4]),
            long_context: long_context(rest, suffix),
        };
        let listed = [
            rates.input,
            rates.output,
            rates.cache_write_5m,
            rates.cache_write_1h,
            rates.cache_read,
        ]
        .iter()
        .any(|rate| *rate > 0.0);
        if listed && let Some(slot) = tiers.get_mut(tier) {
            *slot = Some(rates);
        }
    }
    tiers
}

/// Write a long-context tier back under LiteLLM's names.
fn write_long_context(
    rest: &mut BTreeMap<String, serde_json::Value>,
    tier: &LongContext,
    suffix: &str,
) {
    let prices = [
        tier.input,
        tier.output,
        tier.cache_write_5m,
        tier.cache_write_1h,
        tier.cache_read,
    ];
    for (field, value) in PRICE_FIELDS.iter().zip(prices) {
        if value > 0.0 {
            rest.insert(
                format!("{field}_above_{}k_tokens{suffix}", tier.above / 1000),
                serde_json::Value::from(value),
            );
        }
    }
}

impl From<ModelPrice> for RawPrice {
    fn from(price: ModelPrice) -> Self {
        let mut rest = BTreeMap::new();
        if let Some(tier) = price.long_context {
            write_long_context(&mut rest, &tier, "");
        }
        for (tier, suffix) in TIER_SUFFIXES {
            let Some(rates) = price.tiers.get(tier) else {
                continue;
            };
            let prices = [
                rates.input,
                rates.output,
                rates.cache_write_5m,
                rates.cache_write_1h,
                rates.cache_read,
            ];
            for (field, value) in PRICE_FIELDS.iter().zip(prices) {
                if value > 0.0 {
                    rest.insert(format!("{field}{suffix}"), serde_json::Value::from(value));
                }
            }
            if let Some(long) = rates.long_context {
                write_long_context(&mut rest, &long, suffix);
            }
        }
        Self {
            input_cost_per_token: price.input,
            output_cost_per_token: price.output,
            cache_creation_input_token_cost: price.cache_write_5m,
            cache_creation_input_token_cost_above_1hr: price.cache_write_1h,
            cache_read_input_token_cost: price.cache_read,
            rest,
        }
    }
}

/// The lowest threshold that reprices input, on the service tier `suffix`
/// names (`""` for standard). `_batches` is never asked for: a CLI does not
/// send batches.
fn long_context(rest: &BTreeMap<String, serde_json::Value>, suffix: &str) -> Option<LongContext> {
    let end = format!("k_tokens{suffix}");
    let tier_price = |field: &str, k: u64| {
        rest.get(&format!("{field}_above_{k}k_tokens{suffix}"))
            .and_then(serde_json::Value::as_f64)
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(0.0)
    };
    let above = rest
        .keys()
        .filter_map(|key| {
            key.strip_prefix("input_cost_per_token_above_")?
                .strip_suffix(end.as_str())?
                .parse::<u64>()
                .ok()
        })
        .filter(|k| tier_price(PRICE_FIELDS[0], *k) > 0.0)
        .min()?;
    Some(LongContext {
        above: above * 1000,
        input: tier_price(PRICE_FIELDS[0], above),
        output: tier_price(PRICE_FIELDS[1], above),
        cache_write_5m: tier_price(PRICE_FIELDS[2], above),
        cache_write_1h: tier_price(PRICE_FIELDS[3], above),
        cache_read: tier_price(PRICE_FIELDS[4], above),
    })
}

impl ModelPrice {
    /// Every token at the base price. Right for an aggregate, where whether a
    /// tier applied is a question about each request inside it.
    pub fn cost(&self, t: &TokenCounts) -> f64 {
        // Models with no separate 1h entry bill both writes the same.
        let write_1h = if self.cache_write_1h > 0.0 {
            self.cache_write_1h
        } else {
            self.cache_write_5m
        };
        self.input * t.input as f64
            + self.output * t.output as f64
            + self.cache_write_5m * t.cache_write_5m as f64
            + write_1h * t.cache_write_1h as f64
            + self.cache_read * t.cache_read as f64
    }

    /// [`ModelPrice::cost`], split by the rate each token was billed at.
    pub fn cost_by_type(&self, t: &TokenCounts) -> TypeCosts {
        let write_1h = if self.cache_write_1h > 0.0 {
            self.cache_write_1h
        } else {
            self.cache_write_5m
        };
        TypeCosts {
            input: self.input * t.input as f64,
            output: self.output * t.output as f64,
            cache_write: self.cache_write_5m * t.cache_write_5m as f64
                + write_1h * t.cache_write_1h as f64,
            cache_read: self.cache_read * t.cache_read as f64,
        }
    }

    /// This price on `tier`. A price the table lists for the tier stands; one
    /// it leaves out moves with the tier's input price, and so does a
    /// long-context tier the service tier has none of its own for. A model
    /// with no prices for the tier keeps its standard ones: a premium is never
    /// invented.
    pub fn at_tier(&self, tier: ServiceTier) -> ModelPrice {
        let Some(rates) = self.tiers.get(tier) else {
            return *self;
        };
        let ratio = if rates.input > 0.0 && self.input > 0.0 {
            rates.input / self.input
        } else if rates.output > 0.0 && self.output > 0.0 {
            rates.output / self.output
        } else {
            1.0
        };
        let or = |tiered: f64, base: f64| if tiered > 0.0 { tiered } else { base * ratio };
        let long_context = match (rates.long_context, self.long_context) {
            (Some(own), Some(base)) => Some(LongContext {
                above: own.above,
                input: or(own.input, base.input),
                output: or(own.output, base.output),
                cache_write_5m: or(own.cache_write_5m, base.cache_write_5m),
                cache_write_1h: or(own.cache_write_1h, base.cache_write_1h),
                cache_read: or(own.cache_read, base.cache_read),
            }),
            (own, base) => own.or(base.map(|long| LongContext {
                above: long.above,
                input: long.input * ratio,
                output: long.output * ratio,
                cache_write_5m: long.cache_write_5m * ratio,
                cache_write_1h: long.cache_write_1h * ratio,
                cache_read: long.cache_read * ratio,
            })),
        };
        ModelPrice {
            input: or(rates.input, self.input),
            output: or(rates.output, self.output),
            cache_write_5m: or(rates.cache_write_5m, self.cache_write_5m),
            cache_write_1h: or(rates.cache_write_1h, self.cache_write_1h),
            cache_read: or(rates.cache_read, self.cache_read),
            long_context,
            tiers: ServiceTiers::default(),
        }
    }

    /// One request, at the long-context tier when its prompt ran past it.
    pub fn cost_of_request(&self, t: &TokenCounts) -> f64 {
        let prompt = t.input + t.cache_read + t.cache_write_5m + t.cache_write_1h;
        match self.long_context {
            Some(tier) if prompt > tier.above => {
                let or = |tiered: f64, base: f64| if tiered > 0.0 { tiered } else { base };
                Self {
                    input: or(tier.input, self.input),
                    output: or(tier.output, self.output),
                    cache_write_5m: or(tier.cache_write_5m, self.cache_write_5m),
                    cache_write_1h: or(tier.cache_write_1h, self.cache_write_1h),
                    cache_read: or(tier.cache_read, self.cache_read),
                    long_context: None,
                    tiers: ServiceTiers::default(),
                }
                .cost(t)
            }
            _ => self.cost(t),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct PriceTable {
    models: HashMap<String, ModelPrice>,
}

/// Strip a bracketed context-window suffix: `claude-opus-4-8[1m]` is the same
/// model on a longer context. LiteLLM carries no entry for the variant, so it
/// is rated as the base model, whose long-context tier, where it has one, is
/// what a request past it is billed - never a premium we would have to invent.
fn base_model_name(model: &str) -> &str {
    match model.split_once('[') {
        Some((base, _)) => base.trim_end_matches('-'),
        None => model,
    }
}

/// The vendor paths LiteLLM files a provider's models under.
///
/// Only the makers whose models are sold through someone else's namespace need
/// one. Anthropic and OpenAI models are keyed bare, which is why this went
/// unnoticed for as long as those were the only two providers with a reader.
fn vendor_prefixes(model: &str) -> &'static [&'static str] {
    match model_to_provider(model) {
        Some("glm") => &["zai/", "z-ai/", "openrouter/z-ai/"],
        Some("grok") => &["xai/", "x-ai/", "openrouter/x-ai/"],
        Some("kimi") => &["moonshot/", "moonshotai/", "openrouter/moonshotai/"],
        Some("mistral") => &["mistral/", "openrouter/mistralai/"],
        _ => &[],
    }
}

/// Plan names a CLI reports in place of a model.
///
/// The Kimi Code subscription writes `kimi-for-coding` whatever the plan is
/// routing to that month, and LiteLLM prices models, not plans. Rated at the
/// model the plan currently serves: ccusage splits this on a timestamp because
/// the plan served k2.5 until April 2026, which this does not reproduce - a
/// transcript that old is outside every window the panel draws.
const PLAN_ALIASES: &[(&str, &str)] = &[("kimi-for-coding", "moonshot/kimi-k2.6")];

fn push_unique(out: &mut Vec<String>, candidate: String) {
    if !candidate.is_empty() && !out.contains(&candidate) {
        out.push(candidate);
    }
}

/// The price-table keys to try for one transcript model name, in order.
///
/// A transcript carries the id the CLI was configured with - `glm-4.6`,
/// `kimi-k2-thinking`, `grok-4.5-build` - and LiteLLM keys the same model under
/// the vendor selling it. Without the walk, every GLM and Kimi call read out of
/// a Claude Code transcript was attributed to the right provider, counted into
/// the right day, and then rated at zero.
fn price_candidates(lower: &str) -> Vec<String> {
    let mut out = Vec::new();
    push_unique(&mut out, lower.to_string());

    // Grok names the plan in the model id, and the bracket has to come off
    // before the context-window suffix is read: a leading `[` would otherwise
    // take the whole name with it.
    let unbracketed = lower.strip_prefix("[grok] ").unwrap_or(lower).trim();
    let base = base_model_name(unbracketed);
    push_unique(&mut out, base.to_string());
    let unbuilt = base.strip_suffix("-build").unwrap_or(base);
    push_unique(&mut out, unbuilt.to_string());

    for name in [base, unbuilt] {
        if let Some((_, alias)) = PLAN_ALIASES.iter().find(|(plan, _)| *plan == name) {
            push_unique(&mut out, (*alias).to_string());
        }
        for prefix in vendor_prefixes(name) {
            push_unique(&mut out, format!("{prefix}{name}"));
        }
    }
    out
}

/// Which provider a *price-table key* belongs to, and `None` when no name a
/// transcript can carry would ever resolve to it.
///
/// LiteLLM keys a model by where you buy it rather than by who made it, so
/// asking [`model_to_provider`] about the whole key kept `moonshot/...` - which
/// happens to lead with a maker's name - and dropped all 75 Grok and all 98 GLM
/// entries in the table on the floor.
///
/// The mirror of [`price_candidates`]: a bare name, or one under a vendor path
/// that function builds. LiteLLM also files the same models under bedrock,
/// azure and half a dozen resellers, and nothing here can ask for those - they
/// would be 700 entries of dead weight compiled into every binary.
fn attribute_price_key(key: &str) -> Option<&'static str> {
    if let Some(provider) = model_to_provider(key) {
        return Some(provider);
    }
    let bare = key.rsplit('/').next()?;
    let provider = model_to_provider(bare)?;
    vendor_prefixes(bare)
        .iter()
        .any(|prefix| key.len() == prefix.len() + bare.len() && key.starts_with(prefix))
        .then_some(provider)
}

impl PriceTable {
    fn from_json(raw: &str) -> Result<Self> {
        let parsed: HashMap<String, serde_json::Value> =
            serde_json::from_str(raw).context("price table was not valid JSON")?;
        let mut models = HashMap::new();
        for (name, value) in parsed {
            // The upstream table also holds embeddings, rerankers and a
            // `sample_spec` doc entry; anything we cannot attribute to a
            // provider is not a model we will ever look up.
            if attribute_price_key(&name.to_lowercase()).is_none() {
                continue;
            }
            if let Ok(price) = serde_json::from_value::<ModelPrice>(value)
                && (price.input > 0.0 || price.output > 0.0)
            {
                models.insert(name.to_lowercase(), price);
            }
        }
        Ok(Self { models })
    }

    pub fn vendored() -> Self {
        Self::from_json(VENDORED_PRICES).expect("vendored price table parses")
    }

    /// This table, with the compiled-in price of every model it lacks.
    /// LiteLLM drops entries for models their vendor still sells -
    /// `moonshot/kimi-k2-thinking` went in 2026-10 - and a model the table
    /// has stopped carrying is not a model that costs nothing. One it still
    /// carries under another vendor path keeps that price.
    fn or_vendored(mut self) -> Self {
        let missing: Vec<_> = Self::vendored()
            .models
            .into_iter()
            .filter(|(name, _)| {
                !self.models.contains_key(name)
                    && self.get(name.rsplit('/').next().unwrap_or(name)).is_none()
            })
            .collect();
        self.models.extend(missing);
        self
    }

    #[cfg(test)]
    pub(crate) fn from_models<'a>(models: impl IntoIterator<Item = (&'a str, ModelPrice)>) -> Self {
        Self {
            models: models
                .into_iter()
                .map(|(name, price)| (name.to_string(), price))
                .collect(),
        }
    }

    pub fn len(&self) -> usize {
        self.models.len()
    }

    pub fn is_empty(&self) -> bool {
        self.models.is_empty()
    }

    pub(crate) fn for_provider(&self, provider: &str, model: &str) -> Option<&ModelPrice> {
        static LOCAL: std::sync::LazyLock<ModelPrice> =
            std::sync::LazyLock::new(ModelPrice::default);
        if provider.eq_ignore_ascii_case("local") {
            Some(&LOCAL)
        } else {
            self.get(model)
        }
    }

    pub fn get(&self, model: &str) -> Option<&ModelPrice> {
        let lower = model.to_lowercase();
        price_candidates(&lower)
            .iter()
            .find_map(|candidate| self.models.get(candidate))
    }

    /// This table as it stood in `month` (`YYYY-MM`), for rating history.
    ///
    /// A model the archive says nothing about keeps the price it has here, and
    /// that is the deliberate half. Most of what moves in LiteLLM's table is a
    /// *missing field being filled in* rather than a vendor changing anything:
    /// `claude-sonnet-4-5` carried no 1h cache-write price for its first year,
    /// so every read of it fell back to the 5m price and undercounted by a
    /// quarter under a cache-heavy mix. The 1h price was always what it is now,
    /// only unrecorded, so today's entry is the better answer for a past month
    /// too. Only a price a vendor really moved - `xai/grok-4` losing 6x of its
    /// output cost - belongs in the archive, and that is what
    /// `scripts/make-prices.py` puts there.
    pub fn as_of(&self, archive: &PriceArchive, month: &str) -> PriceTable {
        let Some(overrides) = archive.months.get(month) else {
            return self.clone();
        };
        let mut models = self.models.clone();
        for (name, over) in overrides {
            // A model the archive carries but the current table does not is one
            // LiteLLM has since dropped; there is nothing to merge onto.
            let base = models.get(name).copied().unwrap_or_default();
            models.insert(name.clone(), over.apply(base));
        }
        PriceTable { models }
    }

    fn to_json(&self) -> String {
        serde_json::to_string_pretty(&self.models).unwrap_or_else(|_| "{}".into())
    }
}

/// What models cost in months gone by, as a sparse overlay on [`PriceTable`].
///
/// Vendored rather than fetched. It is generated from LiteLLM's own git history
/// by `scripts/make-prices.py` at release time, because rating a year of
/// history over the network would mean a request per month on a cold machine,
/// and a month that is over does not change its mind.
///
/// Months after the release that vendored it carry no overrides and are rated
/// at today's prices, which is what every figure did before this existed.
#[derive(Debug, Clone, Default)]
pub struct PriceArchive {
    /// `YYYY-MM` to the models carrying a field the vendor has since moved.
    months: BTreeMap<String, HashMap<String, PriceOverride>>,
}

/// A past price, field by field, as a sparse overlay on [`ModelPrice`].
///
/// Sparse rather than whole, and that is the load-bearing part. An entry that
/// replaced the current price outright would *zero* every field the historical
/// table did not carry - and LiteLLM fills gaps in late, so
/// `cache_read_input_token_cost` was absent from 124 model-months in the first
/// archive built this way. Cache reads are most of the token volume in a coding
/// session, so a whole-entry override quietly rated most of a year's bill at a
/// fraction of itself.
///
/// A field absent here therefore means "the vendor never moved this, use
/// today's", which is also the rule the module documents: only a price that
/// really changed belongs in the archive.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize)]
pub struct PriceOverride {
    #[serde(default, rename = "input_cost_per_token")]
    input: Option<f64>,
    #[serde(default, rename = "output_cost_per_token")]
    output: Option<f64>,
    #[serde(default, rename = "cache_creation_input_token_cost")]
    cache_write_5m: Option<f64>,
    #[serde(default, rename = "cache_creation_input_token_cost_above_1hr")]
    cache_write_1h: Option<f64>,
    #[serde(default, rename = "cache_read_input_token_cost")]
    cache_read: Option<f64>,
}

impl PriceOverride {
    /// This override laid over the price in effect today. A tier is dropped
    /// once any base price moves: today's tier beside a past month's base
    /// would mix two price lists, and the archive carries no tiers of its own.
    fn apply(&self, base: ModelPrice) -> ModelPrice {
        let moved = self.input.is_some()
            || self.output.is_some()
            || self.cache_write_5m.is_some()
            || self.cache_write_1h.is_some()
            || self.cache_read.is_some();
        ModelPrice {
            input: self.input.unwrap_or(base.input),
            output: self.output.unwrap_or(base.output),
            cache_write_5m: self.cache_write_5m.unwrap_or(base.cache_write_5m),
            cache_write_1h: self.cache_write_1h.unwrap_or(base.cache_write_1h),
            cache_read: self.cache_read.unwrap_or(base.cache_read),
            long_context: if moved { None } else { base.long_context },
            tiers: if moved {
                ServiceTiers::default()
            } else {
                base.tiers
            },
        }
    }
}

impl PriceArchive {
    fn from_json(raw: &str) -> Result<Self> {
        let months = serde_json::from_str(raw).context("price archive was not valid JSON")?;
        Ok(Self { months })
    }

    pub fn vendored() -> Self {
        Self::from_json(VENDORED_ARCHIVE).expect("vendored price archive parses")
    }

    /// The oldest month it can rate at a historical price. Anything before this
    /// is rated at today's, which `--doctor` says out loud rather than leaving
    /// a silently re-priced year on the chart.
    pub fn earliest(&self) -> Option<&str> {
        self.months.keys().next().map(String::as_str)
    }

    pub fn months(&self) -> usize {
        self.months.len()
    }

    pub fn is_empty(&self) -> bool {
        self.months.is_empty()
    }
}

/// The vendored archive, parsed once.
///
/// Every render of a history pane wants it, and re-parsing 90 KiB of JSON on
/// each one to answer a question whose answer is compiled in would be silly.
pub fn archive() -> &'static PriceArchive {
    static ARCHIVE: std::sync::OnceLock<PriceArchive> = std::sync::OnceLock::new();
    ARCHIVE.get_or_init(PriceArchive::vendored)
}

/// The archive's key for a date: `YYYY-MM`.
pub fn month_key(date: NaiveDate) -> String {
    format!("{:04}-{:02}", date.year(), date.month())
}

/// Where the downloaded table is cached: beside the snapshot, like every other
/// derived state file.
pub fn price_cache_path(cache_file: &Path) -> PathBuf {
    cache_file
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("tokengauge-prices.json")
}

fn is_fresh(path: &Path) -> bool {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .map(|t| SystemTime::now().duration_since(t).unwrap_or_default() < PRICE_TTL)
        .unwrap_or(false)
}

fn download(timeout: Duration) -> Result<PriceTable> {
    let body = reqwest::blocking::Client::builder()
        .timeout(timeout)
        .build()?
        .get(LITELLM_URL)
        .send()?
        .error_for_status()?
        .text()?;
    let table = PriceTable::from_json(&body)?;
    if table.is_empty() {
        anyhow::bail!("price table download held no usable models");
    }
    Ok(table.or_vendored())
}

/// Where a loaded table came from. An offline machine quietly rating everything
/// against the copy compiled in on release day is not a failure - it is the
/// deliberate fallback - but it is invisible from the cost row, which is why
/// `--doctor` names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PriceSource {
    /// Cached beside the snapshot, inside its freshness window.
    Fresh,
    /// Downloaded on this call.
    Downloaded,
    /// Cached but past its window; the network did not answer.
    Stale,
    /// The copy compiled into the binary. The floor every other case falls to,
    /// so it is also the sane default for a diagnosis that never ran.
    #[default]
    Vendored,
}

impl PriceSource {
    pub fn label(self) -> &'static str {
        match self {
            PriceSource::Fresh => "cached",
            PriceSource::Downloaded => "downloaded",
            PriceSource::Stale => "cached, past its refresh window",
            PriceSource::Vendored => "compiled in",
        }
    }

    /// A table that is not current. Not an error - it still prices everything
    /// it covers - but a model priced since this copy was made reads as
    /// unpriced, which looks like a reader bug from the cost row.
    pub fn is_current(self) -> bool {
        matches!(self, PriceSource::Fresh | PriceSource::Downloaded)
    }
}

/// Where the models already asked about are remembered, so one is asked once.
fn missed_path(cache_file: &Path) -> PathBuf {
    cache_file
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("tokengauge-prices-missed.json")
}

/// Ask upstream again when a model was counted but not priced.
///
/// A table inside its freshness window is served without asking, so a model
/// released after the last download reads as $0 for up to [`PRICE_TTL`] -
/// counted, rated at nothing, and indistinguishable in the panel from a day
/// that cost nothing. Tokens with no price are proof the table is behind, the
/// way a window that has reset is proof the snapshot is, so they buy one
/// download outside the window.
///
/// One, and once per set: a model upstream will never carry - a local model, or
/// a provider sold under a namespace [`vendor_prefixes`] misses - is unpriced
/// on every fetch, and asking each time would re-download the table every
/// `refresh_secs` forever. The set that came back unpriced is recorded, and an
/// identical one is not asked about twice. A download that failed records
/// nothing, so an offline machine retries rather than burning its one ask.
pub fn refetch_for_unpriced(
    cache_file: &Path,
    unpriced: &[String],
    timeout: Duration,
) -> Option<PriceTable> {
    if unpriced.is_empty() {
        return None;
    }
    let path = missed_path(cache_file);
    let asked: Vec<String> = fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    if asked == unpriced {
        return None;
    }
    let table = download(timeout).ok()?;
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = crate::write_atomic(&price_cache_path(cache_file), table.to_json().as_bytes());
    let _ = crate::write_atomic(
        &path,
        serde_json::to_string(unpriced)
            .unwrap_or_default()
            .as_bytes(),
    );
    Some(table)
}

/// Load the price table: fresh cache, else a download, else a stale cache, else
/// the vendored copy. Never fails - an outdated price is a better answer than
/// no cost at all, and an unpriced model is reported rather than shown as $0.
pub fn load(cache_file: &Path, timeout: Duration, allow_network: bool) -> PriceTable {
    load_with_source(cache_file, timeout, allow_network).0
}

/// [`load`], saying which of the four it fell through to.
pub fn load_with_source(
    cache_file: &Path,
    timeout: Duration,
    allow_network: bool,
) -> (PriceTable, PriceSource) {
    let path = price_cache_path(cache_file);
    if is_fresh(&path)
        && let Ok(raw) = fs::read_to_string(&path)
        && let Ok(table) = PriceTable::from_json(&raw)
        && !table.is_empty()
    {
        return (table.or_vendored(), PriceSource::Fresh);
    }
    if allow_network && let Ok(table) = download(timeout) {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = crate::write_atomic(&path, table.to_json().as_bytes());
        return (table, PriceSource::Downloaded);
    }
    if let Ok(raw) = fs::read_to_string(&path)
        && let Ok(table) = PriceTable::from_json(&raw)
        && !table.is_empty()
    {
        return (table.or_vendored(), PriceSource::Stale);
    }
    (PriceTable::vendored(), PriceSource::Vendored)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cost_by_rate_adds_up_to_the_cost() {
        let price = ModelPrice {
            input: 1e-6,
            output: 2e-6,
            cache_write_5m: 3e-6,
            cache_write_1h: 0.0,
            cache_read: 4e-7,
            long_context: None,
            tiers: ServiceTiers::default(),
        };
        let tokens = TokenCounts {
            input: 10,
            output: 20,
            cache_write_5m: 30,
            cache_write_1h: 40,
            cache_read: 50,
        };
        let split = price.cost_by_type(&tokens);
        assert!((split.total() - price.cost(&tokens)).abs() < 1e-12);
        assert!(
            (split.cache_write - 70.0 * 3e-6).abs() < 1e-12,
            "a missing 1h price bills as the 5m one"
        );
        assert!((split.cache_read - 50.0 * 4e-7).abs() < 1e-12);
    }

    #[test]
    fn an_override_moves_only_the_fields_it_names() {
        // The archive used to carry whole entries, which zeroed every field the
        // historical table happened not to list - and LiteLLM fills gaps in
        // late, so `cache_read_input_token_cost` was absent from 124
        // model-months. Cache reads are most of a coding session's tokens, so
        // that quietly rated most of a year at a fraction of itself.
        let base = PriceTable::from_json(
            r#"{"claude-x": {"input_cost_per_token": 1e-6,
                             "output_cost_per_token": 2e-6,
                             "cache_read_input_token_cost": 3e-7}}"#,
        )
        .expect("base table");
        let archive =
            PriceArchive::from_json(r#"{"2026-01": {"claude-x": {"input_cost_per_token": 5e-6}}}"#)
                .expect("archive");

        let price = *base
            .as_of(&archive, "2026-01")
            .get("claude-x")
            .expect("model");
        assert_eq!(price.input, 5e-6, "the field the archive names moves");
        assert_eq!(price.output, 2e-6, "a field it does not name keeps today's");
        assert_eq!(price.cache_read, 3e-7, "cache reads are not zeroed");

        let untouched = *base
            .as_of(&archive, "2026-05")
            .get("claude-x")
            .expect("model");
        assert_eq!(
            untouched.input, 1e-6,
            "a month the archive says nothing about is today's table"
        );
    }

    #[test]
    fn the_vendored_archive_never_restates_a_current_price() {
        // An override equal to today's value is dead weight, and a sign the
        // generator has gone back to comparing whole entries.
        let table = PriceTable::vendored();
        let archive = PriceArchive::vendored();
        for (month, models) in &archive.months {
            for (name, over) in models {
                let Some(current) = table.models.get(name) else {
                    continue;
                };
                assert_ne!(
                    over.apply(*current),
                    *current,
                    "{month}/{name}: override restates the current price"
                );
            }
        }
    }

    #[test]
    fn vendored_table_covers_the_models_in_use() {
        let t = PriceTable::vendored();
        assert!(t.len() > 100, "vendored table looks truncated: {}", t.len());
        for model in [
            "claude-opus-5",
            "claude-fable-5",
            "claude-haiku-4-5-20251001",
            "gpt-5.5",
        ] {
            assert!(
                t.get(model).is_some(),
                "{model} missing from vendored table"
            );
        }
    }

    #[test]
    fn long_context_variant_falls_back_to_the_base_model() {
        let t = PriceTable::vendored();
        assert_eq!(t.get("claude-opus-4-8[1m]"), t.get("claude-opus-4-8"));
        assert!(t.get("claude-opus-4-8[1m]").is_some());
    }

    #[test]
    fn unknown_model_has_no_price_rather_than_a_zero_one() {
        assert!(PriceTable::vendored().get("claude-not-a-model-9").is_none());
    }

    /// The bug this walk exists for: a GLM or Kimi plan driven through Claude
    /// Code lands in `~/.claude/projects` under its own model name, is
    /// attributed to the right provider by `model_to_provider`, and was then
    /// rated at zero because LiteLLM files those models under `zai/` and
    /// `moonshot/`. Tokens counted, money silently missing.
    #[test]
    fn a_model_sold_under_a_vendor_path_is_priced_by_its_bare_name() {
        let t = PriceTable::vendored();
        for model in [
            "glm-4.6",
            "glm-4.7",
            "glm-5",
            "kimi-k2-thinking",
            "kimi-k2.5",
            "kimi-k2.6",
            "grok-4",
            "grok-code-fast-1",
        ] {
            assert!(t.get(model).is_some(), "{model} priced at nothing");
        }
        assert_eq!(t.get("glm-4.6"), t.get("zai/glm-4.6"));
        assert_eq!(t.get("kimi-k2.6"), t.get("moonshot/kimi-k2.6"));
    }

    /// Grok reports the plan in the model id. Both spellings have to reach the
    /// same price, and the bracket has to come off before the context-window
    /// suffix is read - `base_model_name` would otherwise take the whole name.
    #[test]
    fn grok_plan_decoration_does_not_hide_the_model() {
        let t = PriceTable::vendored();
        let plain = t.get("grok-4.5");
        assert!(plain.is_some(), "grok-4.5 priced at nothing");
        assert_eq!(t.get("grok-4.5-build"), plain);
        assert_eq!(t.get("[grok] grok-4.5-build"), plain);
    }

    /// The counts and the cost are one turn's, as Grok's own transcript
    /// recorded them.
    #[test]
    fn groks_fast_model_costs_what_grok_records() {
        let price = PriceTable::vendored()
            .get("grok-4.7-build-fast")
            .cloned()
            .expect("priced at nothing");
        let usd = price.cost(&TokenCounts {
            input: 26_389,
            cache_read: 1_152,
            output: 3_534,
            ..Default::default()
        });
        assert!((usd - 0.149116).abs() < 1e-9, "{usd}");
    }

    /// `kimi-for-coding` is the subscription, not a model, and LiteLLM prices
    /// models.
    #[test]
    fn a_plan_alias_is_rated_at_the_model_the_plan_serves() {
        let t = PriceTable::vendored();
        assert_eq!(t.get("kimi-for-coding"), t.get("moonshot/kimi-k2.6"));
        assert!(t.get("kimi-for-coding").is_some());
    }

    /// The table carries only what `price_candidates` can ask for. LiteLLM
    /// lists these same models under bedrock, azure and several resellers;
    /// carrying those would be several hundred entries in every binary that
    /// no lookup can reach.
    #[test]
    fn the_table_holds_only_keys_a_lookup_can_reach() {
        assert_eq!(attribute_price_key("zai/glm-4.6"), Some("glm"));
        assert_eq!(attribute_price_key("xai/grok-4"), Some("grok"));
        assert_eq!(attribute_price_key("openrouter/z-ai/glm-4.6"), Some("glm"));
        assert_eq!(attribute_price_key("claude-opus-5"), Some("claude"));
        assert_eq!(attribute_price_key("bedrock/us-east-1/zai.glm-5"), None);
        assert_eq!(attribute_price_key("azure_ai/grok-4"), None);
        assert_eq!(attribute_price_key("baseten/zai-org/glm-4.6"), None);
    }

    #[test]
    fn an_hour_cache_write_costs_more_than_a_five_minute_one() {
        let t = PriceTable::vendored();
        let p = t.get("claude-opus-5").expect("opus priced");
        assert!(
            p.cache_write_1h > p.cache_write_5m,
            "1h write {} should exceed 5m write {}",
            p.cache_write_1h,
            p.cache_write_5m
        );

        let write_5m = ModelPrice::cost(
            p,
            &TokenCounts {
                cache_write_5m: 1_000_000,
                ..Default::default()
            },
        );
        let write_1h = ModelPrice::cost(
            p,
            &TokenCounts {
                cache_write_1h: 1_000_000,
                ..Default::default()
            },
        );
        assert!(write_1h > write_5m);
    }

    #[test]
    fn a_model_without_an_hour_price_bills_both_writes_alike() {
        let p = ModelPrice {
            cache_write_5m: 2.0,
            ..Default::default()
        };
        let counts = TokenCounts {
            cache_write_1h: 10,
            ..Default::default()
        };
        assert_eq!(p.cost(&counts), 20.0);
    }

    fn scratch(name: &str) -> PathBuf {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let nonce = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "tokengauge-prices-{name}-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("scratch dir");
        dir.join("tokengauge-usage.json")
    }

    #[test]
    fn the_price_cache_sits_beside_the_snapshot() {
        let cache_file = Path::new("/var/lib/tokengauge/tokengauge-usage.json");
        assert_eq!(
            price_cache_path(cache_file),
            Path::new("/var/lib/tokengauge/tokengauge-prices.json")
        );
    }

    #[test]
    fn a_cached_table_is_served_without_the_network() {
        let cache_file = scratch("cached");
        fs::write(
            price_cache_path(&cache_file),
            r#"{"claude-opus-5":{"input_cost_per_token":1.0,"output_cost_per_token":2.0}}"#,
        )
        .expect("write cache");

        let table = load(&cache_file, Duration::from_secs(1), false);
        let price = table.get("claude-opus-5").expect("cached price");
        assert_eq!(price.input, 1.0);
        assert_eq!(price.output, 2.0);
        let _ = fs::remove_dir_all(cache_file.parent().expect("parent"));
    }

    /// A machine that has never reached LiteLLM rates everything against the
    /// table compiled in on release day. That is the deliberate fallback, and
    /// from the cost row it is indistinguishable from a current table - so the
    /// loader has to say which one it handed back.
    #[test]
    fn a_model_the_download_dropped_keeps_its_compiled_in_price() {
        let live = PriceTable::from_json(
            r#"{"moonshot/kimi-k2.6": {"input_cost_per_token": 9e-07,
                                       "output_cost_per_token": 4e-06}}"#,
        )
        .unwrap();
        assert!(live.get("kimi-k2-thinking").is_none());
        let live = live.or_vendored();
        assert_eq!(
            live.get("kimi-k2-thinking"),
            PriceTable::vendored().get("kimi-k2-thinking")
        );
        assert_eq!(
            live.get("kimi-k2.6").unwrap().input,
            9e-07,
            "the download wins"
        );

        let moved = PriceTable::from_json(
            r#"{"moonshotai/kimi-k2-thinking": {"input_cost_per_token": 1e-06,
                                                "output_cost_per_token": 5e-06}}"#,
        )
        .unwrap()
        .or_vendored();
        assert_eq!(
            moved.get("kimi-k2-thinking").unwrap().input,
            1e-06,
            "a model moved to another vendor path keeps the downloaded price"
        );
    }

    /// A table cached before an upgrade lacks the prices the upgrade added, and
    /// an unpriced set already asked about buys no download.
    #[test]
    fn a_cached_table_gains_the_prices_an_upgrade_vendors() {
        let dir = tempfile::tempdir().expect("temp dir");
        let cache_file = dir.path().join("tokengauge-usage.json");
        let path = price_cache_path(&cache_file);
        fs::write(
            &path,
            r#"{"xai/grok-4.7": {"input_cost_per_token": 9e-06,
                                 "output_cost_per_token": 9e-06}}"#,
        )
        .expect("write cache");
        let load = || load_with_source(&cache_file, Duration::from_secs(1), false);

        let check = |(table, source): (PriceTable, PriceSource), expected| {
            assert_eq!(source, expected);
            assert!(table.get("grok-4.7-build-fast").is_some(), "{source:?}");
            assert_eq!(
                table.get("grok-4.7").unwrap().input,
                9e-06,
                "the cache wins"
            );
        };
        check(load(), PriceSource::Fresh);

        let old = SystemTime::now() - PRICE_TTL - Duration::from_secs(60);
        fs::File::options()
            .write(true)
            .open(&path)
            .and_then(|f| f.set_modified(old))
            .expect("backdate");
        check(load(), PriceSource::Stale);
    }

    /// `glm-5-2` is looked up under GLM's vendors, never under `mistral/`, so
    /// the bare name alone cannot tell that this key is already priced.
    #[test]
    fn a_top_up_never_replaces_a_key_the_table_has() {
        assert!(
            PriceTable::vendored()
                .models
                .contains_key("mistral/glm-5-2")
        );
        let table = PriceTable::from_json(
            r#"{"mistral/glm-5-2": {"input_cost_per_token": 9e-06,
                                    "output_cost_per_token": 9e-06}}"#,
        )
        .unwrap()
        .or_vendored();
        assert_eq!(table.models["mistral/glm-5-2"].input, 9e-06);
    }

    #[test]
    fn the_loader_says_which_of_the_four_it_fell_through_to() {
        let dir = std::env::temp_dir().join(format!(
            "tokengauge-price-source-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let cache_file = dir.join("tokengauge-usage.json");

        // Nothing cached, no network allowed: the compiled-in copy.
        let (table, source) = load_with_source(&cache_file, Duration::from_secs(1), false);
        assert_eq!(source, PriceSource::Vendored);
        assert!(!source.is_current());
        assert_eq!(table.len(), PriceTable::vendored().len());

        // A cache written now is fresh, and reads as its own source.
        let path = price_cache_path(&cache_file);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("cache dir");
        std::fs::write(&path, PriceTable::vendored().to_json()).expect("write cache");
        let (_, source) = load_with_source(&cache_file, Duration::from_secs(1), false);
        assert_eq!(source, PriceSource::Fresh);
        assert!(source.is_current());

        // Backdated past the TTL, with the network refused: still served, but
        // named as stale rather than passed off as current.
        let old = SystemTime::now() - PRICE_TTL - Duration::from_secs(60);
        fs::File::options()
            .write(true)
            .open(&path)
            .expect("reopen the cache")
            .set_modified(old)
            .expect("backdate the cache");
        let (table, source) = load_with_source(&cache_file, Duration::from_secs(1), false);
        assert_eq!(source, PriceSource::Stale);
        assert!(!source.is_current());
        assert!(!table.is_empty(), "a stale table is still served");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The bound that keeps the retry from becoming a download loop: a model
    /// upstream will never carry comes back unpriced on every fetch, and only
    /// the first one asks.
    #[test]
    fn an_unpriced_set_is_only_asked_about_once() {
        let cache = scratch("asked-once");
        let missed = missed_path(&cache);
        fs::write(&missed, r#"["claude-not-a-model-9"]"#).expect("marker");
        let unpriced = vec!["claude-not-a-model-9".to_string()];
        assert!(refetch_for_unpriced(&cache, &unpriced, Duration::from_millis(1)).is_none());
    }

    #[test]
    fn a_priced_read_asks_nothing() {
        let cache = scratch("asks-nothing");
        assert!(refetch_for_unpriced(&cache, &[], Duration::from_millis(1)).is_none());
        assert!(!missed_path(&cache).exists());
    }

    /// A download that did not answer must not burn the one ask, or an offline
    /// machine never picks the price up at all.
    #[test]
    fn a_failed_ask_is_not_recorded() {
        let cache = scratch("failed-ask");
        let missed = missed_path(&cache);
        fs::write(&missed, r#"["claude-old-gap"]"#).expect("marker");
        let unpriced = vec!["claude-new-gap".to_string()];
        // A 1ms timeout cannot complete, online or off.
        assert!(refetch_for_unpriced(&cache, &unpriced, Duration::from_millis(1)).is_none());
        assert_eq!(
            fs::read_to_string(&missed).expect("marker survives"),
            r#"["claude-old-gap"]"#
        );
    }

    #[test]
    fn a_corrupt_cache_falls_back_to_the_vendored_table() {
        let cache_file = scratch("corrupt");
        fs::write(price_cache_path(&cache_file), "{ not json").expect("write cache");

        // Offline, so the only way back is the compiled-in copy.
        let table = load(&cache_file, Duration::from_secs(1), false);
        assert_eq!(table.len(), PriceTable::vendored().len());
        assert!(table.get("claude-opus-5").is_some());
        let _ = fs::remove_dir_all(cache_file.parent().expect("parent"));
    }

    #[test]
    fn a_table_with_no_usable_models_is_not_served() {
        let cache_file = scratch("empty");
        // Valid JSON, but every entry is something we cannot attribute.
        fs::write(
            price_cache_path(&cache_file),
            r#"{"text-embedding-3-small":{"input_cost_per_token":1.0}}"#,
        )
        .expect("write cache");

        let table = load(&cache_file, Duration::from_secs(1), false);
        assert_eq!(table.len(), PriceTable::vendored().len());
        let _ = fs::remove_dir_all(cache_file.parent().expect("parent"));
    }

    /// The shape LiteLLM gives Sonnet 4.5: every price doubles past 200k of
    /// prompt, the 1h write included, and a priority variant sits beside it.
    const SONNET_TIERED: &str = r#"{
        "input_cost_per_token": 3e-06,
        "output_cost_per_token": 1.5e-05,
        "cache_creation_input_token_cost": 3.75e-06,
        "cache_creation_input_token_cost_above_1hr": 6e-06,
        "cache_read_input_token_cost": 3e-07,
        "input_cost_per_token_above_200k_tokens": 6e-06,
        "output_cost_per_token_above_200k_tokens": 2.25e-05,
        "cache_creation_input_token_cost_above_200k_tokens": 7.5e-06,
        "cache_creation_input_token_cost_above_1hr_above_200k_tokens": 1.2e-05,
        "cache_read_input_token_cost_above_200k_tokens": 6e-07,
        "input_cost_per_token_above_200k_tokens_priority": 1e-05,
        "litellm_provider": "anthropic",
        "max_input_tokens": 1000000
    }"#;

    #[test]
    fn a_long_context_tier_is_read_off_the_entry() {
        let price: ModelPrice = serde_json::from_str(SONNET_TIERED).unwrap();
        let tier = price.long_context.unwrap();
        assert_eq!(tier.above, 200_000);
        assert_eq!(tier.input, 6e-06);
        assert_eq!(tier.output, 2.25e-05);
        assert_eq!(tier.cache_write_1h, 1.2e-05);
        assert_eq!(tier.cache_read, 6e-07);
        // The slim cache writes the tier back under LiteLLM's names, and
        // nothing else of the entry.
        let written = serde_json::to_value(price).unwrap();
        assert!(
            written
                .get("input_cost_per_token_above_200k_tokens")
                .is_some()
        );
        assert!(written.get("litellm_provider").is_none());
        assert!(
            written
                .get("input_cost_per_token_above_200k_tokens_priority")
                .is_none()
        );
        assert_eq!(
            serde_json::from_value::<ModelPrice>(written).unwrap(),
            price
        );
    }

    /// LiteLLM's `gpt-5.5`, trimmed: a priority tier with no cache-write
    /// price and no long-context tier of its own.
    const GPT_TIERED: &str = r#"{
        "input_cost_per_token": 5e-06,
        "output_cost_per_token": 3e-05,
        "cache_read_input_token_cost": 5e-07,
        "input_cost_per_token_above_272k_tokens": 1e-05,
        "output_cost_per_token_above_272k_tokens": 4.5e-05,
        "input_cost_per_token_priority": 1.25e-05,
        "output_cost_per_token_priority": 7.5e-05,
        "cache_read_input_token_cost_priority": 1.25e-06,
        "input_cost_per_token_flex": 2.5e-06,
        "output_cost_per_token_flex": 1.5e-05,
        "input_cost_per_token_batches": 2.5e-06
    }"#;

    #[test]
    fn a_service_tier_is_read_off_the_entry_and_kept_in_the_cache() {
        let price: ModelPrice = serde_json::from_str(GPT_TIERED).unwrap();
        let priority = price.tiers.priority.unwrap();
        assert_eq!(priority.input, 1.25e-05);
        assert_eq!(priority.cache_read, 1.25e-06);
        assert!(priority.long_context.is_none());
        assert_eq!(price.tiers.flex.unwrap().output, 1.5e-05);
        assert!(price.tiers.ultrafast.is_none());

        let written = serde_json::to_value(price).unwrap();
        assert!(written.get("output_cost_per_token_priority").is_some());
        assert!(written.get("input_cost_per_token_batches").is_none());
        assert_eq!(
            serde_json::from_value::<ModelPrice>(written).unwrap(),
            price
        );
    }

    #[test]
    fn a_priority_request_is_billed_at_the_priority_prices() {
        let price: ModelPrice = serde_json::from_str(GPT_TIERED).unwrap();
        let tokens = TokenCounts {
            input: 1_000,
            output: 100,
            cache_read: 10_000,
            ..TokenCounts::default()
        };
        let fast = price.at_tier(ServiceTier::Priority);
        let expected = 1_000.0 * 1.25e-05 + 100.0 * 7.5e-05 + 10_000.0 * 1.25e-06;
        assert!((fast.cost(&tokens) - expected).abs() < 1e-12);
        assert_eq!(price.at_tier(ServiceTier::Standard), price);
        assert_eq!(price.at_tier(ServiceTier::Ultrafast), price);
    }

    /// The table lists no long-context price on the priority tier, so the
    /// standard one moves with the tier's input price rather than dropping a
    /// long Fast request to the standard tier's long-context price.
    #[test]
    fn a_long_priority_request_keeps_its_long_context_premium() {
        let price: ModelPrice = serde_json::from_str(GPT_TIERED).unwrap();
        let long = TokenCounts {
            input: 300_000,
            output: 1_000,
            ..TokenCounts::default()
        };
        let fast = price.at_tier(ServiceTier::Priority);
        let tier = fast.long_context.unwrap();
        assert_eq!(tier.above, 272_000);
        assert!((tier.input - 2.5e-05).abs() < 1e-15);
        let expected = 300_000.0 * 2.5e-05 + 1_000.0 * 1.125e-04;
        assert!((fast.cost_of_request(&long) - expected).abs() < 1e-9);
        assert!(fast.cost_of_request(&long) > price.cost_of_request(&long));
    }

    #[test]
    fn a_long_context_price_a_tier_omits_moves_with_the_tier() {
        let mut raw: serde_json::Value = serde_json::from_str(GPT_TIERED).unwrap();
        raw["input_cost_per_token_above_272k_tokens_priority"] = 3e-05.into();
        let price: ModelPrice = serde_json::from_value(raw).unwrap();
        let tier = price.at_tier(ServiceTier::Priority).long_context.unwrap();
        assert_eq!(tier.input, 3e-05);
        assert!((tier.output - 4.5e-05 * 2.5).abs() < 1e-15);
    }

    #[test]
    fn a_tier_listing_only_a_cache_price_is_kept() {
        let price: ModelPrice = serde_json::from_str(
            r#"{"input_cost_per_token": 5e-06, "output_cost_per_token": 3e-05,
                "cache_read_input_token_cost": 5e-07,
                "cache_read_input_token_cost_priority": 1e-06}"#,
        )
        .unwrap();
        let fast = price.at_tier(ServiceTier::Priority);
        assert_eq!(fast.cache_read, 1e-06);
        assert_eq!(fast.input, 5e-06);
    }

    #[test]
    fn codex_spells_the_tiers_two_ways() {
        assert_eq!(ServiceTier::from_codex("fast"), Some(ServiceTier::Priority));
        assert_eq!(
            ServiceTier::from_codex("priority"),
            Some(ServiceTier::Priority)
        );
        assert_eq!(
            ServiceTier::from_codex("default"),
            Some(ServiceTier::Standard)
        );
        assert_eq!(ServiceTier::from_codex("flex"), Some(ServiceTier::Flex));
        assert_eq!(ServiceTier::from_codex("breakfast"), None);
    }

    /// CodexBar #4302: a request whose prompt ran past the threshold is billed
    /// at the tier for every token of it, and one at the threshold is not.
    #[test]
    fn a_request_past_the_threshold_is_billed_at_the_tier() {
        let price: ModelPrice = serde_json::from_str(SONNET_TIERED).unwrap();
        let at = TokenCounts {
            input: 1_000,
            cache_read: 199_000,
            output: 1_000,
            ..Default::default()
        };
        assert_eq!(price.cost_of_request(&at), price.cost(&at));
        let past = TokenCounts {
            cache_read: 199_001,
            ..at
        };
        let expected = 6e-06 * 1_000.0 + 6e-07 * 199_001.0 + 2.25e-05 * 1_000.0;
        assert!((price.cost_of_request(&past) - expected).abs() < 1e-9);
        // An aggregate is never tiered, however large.
        assert!(price.cost(&past) < price.cost_of_request(&past));
    }

    #[test]
    fn an_override_that_moves_a_price_drops_todays_tier() {
        let today: ModelPrice = serde_json::from_str(SONNET_TIERED).unwrap();
        let moved = PriceOverride {
            input: Some(1e-06),
            ..PriceOverride::default()
        };
        assert!(moved.apply(today).long_context.is_none());
        assert_eq!(
            PriceOverride::default().apply(today).long_context,
            today.long_context
        );
    }

    #[test]
    fn a_model_with_no_tier_bills_a_long_request_at_its_price() {
        let price: ModelPrice = serde_json::from_str(
            r#"{"input_cost_per_token": 1e-06, "output_cost_per_token": 2e-06}"#,
        )
        .unwrap();
        assert!(price.long_context.is_none());
        let long = TokenCounts {
            input: 900_000,
            ..Default::default()
        };
        assert_eq!(price.cost_of_request(&long), price.cost(&long));
    }

    #[test]
    fn cost_sums_every_token_class() {
        let p = ModelPrice {
            input: 1.0,
            output: 10.0,
            cache_write_5m: 2.0,
            cache_write_1h: 4.0,
            cache_read: 0.5,
            long_context: None,
            tiers: ServiceTiers::default(),
        };
        let counts = TokenCounts {
            input: 1,
            output: 1,
            cache_write_5m: 1,
            cache_write_1h: 1,
            cache_read: 2,
        };
        assert_eq!(p.cost(&counts), 1.0 + 10.0 + 2.0 + 4.0 + 1.0);
    }
}
