#!/usr/bin/env python3
"""Regenerate the vendored price tables in crates/tokengauge-core/src/cost/.

Writes two files:

  prices.json         the current table, sliced to the models TokenGauge can
                      attribute. What every rating falls back to.
  price-archive.json  per-month overrides for models whose price differed from
                      the current table, so history is rated at the prices that
                      were in effect rather than at today's.

The vendored copy is what a cold or offline machine rates against, so it has to
be sliced by the same rule `PriceTable::from_json` applies at runtime: keep an
entry when its key walks down to a provider TokenGauge tracks. Mirror any change
to `attribute_price_key` here, or a machine that has never reached LiteLLM will
price a model the connected ones do.

    ./scripts/make-prices.py

Set GITHUB_TOKEN to raise the API rate limit if the archive walk starts failing.
"""

import datetime
import json
import os
import pathlib
import re
import sys
import urllib.request

RAW = "https://raw.githubusercontent.com/BerriAI/litellm/{ref}/model_prices_and_context_window.json"
COMMITS = (
    "https://api.github.com/repos/BerriAI/litellm/commits"
    "?path=model_prices_and_context_window.json&until={until}T00:00:00Z&per_page=1"
)
ROOT = pathlib.Path(__file__).resolve().parent.parent
OUT = ROOT / "crates/tokengauge-core/src/cost/prices.json"
ARCHIVE_OUT = ROOT / "crates/tokengauge-core/src/cost/price-archive.json"

# Months of overrides to carry. `fleet::STORE_RETENTION_DAYS` is 400, so this
# has to reach at least that far back or the oldest history in a store has no
# archive entry and falls back to today's prices.
ARCHIVE_MONTHS = 14

# The five fields `ModelPrice` reads, under LiteLLM's own names.
FIELDS = (
    "input_cost_per_token",
    "output_cost_per_token",
    "cache_creation_input_token_cost",
    "cache_creation_input_token_cost_above_1hr",
    "cache_read_input_token_cost",
)

# Their long-context tiers, `pricing::long_context`, and their service tiers,
# `pricing::service_tiers`: the same names with `_above_<N>k_tokens`, a tier
# suffix, or both on the end. `_batches` is not read and not kept.
TIER = re.compile(
    "^("
    + "|".join(re.escape(f) for f in FIELDS)
    + r")(_above_\d+k_tokens)?(_priority|_flex|_ultrafast)?$"
)

PREFIXES = (
    ("claude", "claude"),
    ("gpt", "codex"),
    ("o1", "codex"),
    ("o3", "codex"),
    ("o4", "codex"),
    ("codex", "codex"),
    ("openai", "codex"),
    ("kimi", "kimi"),
    ("moonshot", "kimi"),
    ("grok", "grok"),
    ("glm", "glm"),
    ("mistral", "mistral"),
    ("ministral", "mistral"),
    ("magistral", "mistral"),
    ("devstral", "mistral"),
    ("codestral", "mistral"),
    ("pixtral", "mistral"),
    ("voxtral", "mistral"),
    ("open-mistral", "mistral"),
)


def model_to_provider(name):
    """`ccusage::model_to_provider`."""
    for prefix, provider in PREFIXES:
        if name.startswith(prefix):
            return provider
    return None


VENDOR_PREFIXES = {
    "glm": ("zai/", "z-ai/", "openrouter/z-ai/"),
    "grok": ("xai/", "x-ai/", "openrouter/x-ai/"),
    "kimi": ("moonshot/", "moonshotai/", "openrouter/moonshotai/"),
    "mistral": ("mistral/", "openrouter/mistralai/"),
}


def attribute(key):
    """`pricing::attribute_price_key`."""
    provider = model_to_provider(key)
    if provider:
        return provider
    bare = key.rsplit("/", 1)[-1]
    provider = model_to_provider(bare)
    if not provider:
        return None
    prefixes = VENDOR_PREFIXES.get(provider, ())
    return provider if any(key == prefix + bare for prefix in prefixes) else None


def resolves(table, key):
    """Whether `table` prices `key`, or its model under another vendor path.

    `mistral/glm-5-2` is not one of GLM's paths, so a GLM price does not stand
    in for it.
    """
    bare = key.rsplit("/", 1)[-1]
    prefixes = VENDOR_PREFIXES.get(model_to_provider(bare), ())
    paths = (bare, *(prefix + bare for prefix in prefixes))
    return key in table or (key in paths and any(path in table for path in paths))


def get_json(url):
    request = urllib.request.Request(url)
    token = os.environ.get("GITHUB_TOKEN")
    if token and url.startswith("https://api.github.com"):
        request.add_header("Authorization", f"Bearer {token}")
    with urllib.request.urlopen(request, timeout=60) as response:
        return json.load(response)


def slice_table(table, tiers=True):
    """The models TokenGauge can attribute, priced, as `from_json` keeps them.

    The archive is sliced without tiers: history is rated per hourly bucket,
    where a long-context tier cannot be told apart, so a moved tier price is
    nothing it could use.
    """
    kept = {}
    for name, entry in table.items():
        lower = name.lower()
        if attribute(lower) is None or not isinstance(entry, dict):
            continue
        fields = list(FIELDS)
        if tiers:
            fields += sorted(f for f in entry if TIER.match(f))
        priced = {f: entry[f] for f in fields if isinstance(entry.get(f), (int, float))}
        # `from_json` drops an entry that prices neither input nor output.
        if priced.get("input_cost_per_token", 0) <= 0 and (
            priced.get("output_cost_per_token", 0) <= 0
        ):
            continue
        kept[lower] = dict(sorted(priced.items()))
    return dict(sorted(kept.items()))


def month_starts(count):
    """The first of each of the `count` months before this one, oldest first.

    UTC, because `COMMITS` selects by a UTC boundary. Taking the local date
    would, for a few hours either side of a month start, ask for a month the
    commit walk then resolves to the wrong side of.
    """
    cursor = datetime.datetime.now(datetime.timezone.utc).date().replace(day=1)
    out = []
    for _ in range(count):
        cursor = (cursor - datetime.timedelta(days=1)).replace(day=1)
        out.append(cursor)
    return list(reversed(out))


def next_month(date):
    return (date.replace(day=28) + datetime.timedelta(days=8)).replace(day=1)


def overrides_for(current, historical):
    """Only the fields the vendor actually moved.

    A field the historical table did not carry is **not** an override. LiteLLM
    fills gaps in late, and the value it eventually recorded was almost always
    true all along - `claude-sonnet-4-5` carried no 1h cache-write price for its
    first year, and every read of it fell back to the 5m price. Recording that
    absence would make `PriceTable::as_of` zero the field instead, and
    `cache_read_input_token_cost` was missing from 124 model-months the first
    time this archive was built entry-at-a-time. Cache reads are most of the
    token volume in a coding session.

    A model missing from `current` entirely is one LiteLLM has since dropped, so
    every field it had is an override.
    """
    return {
        field: was
        for field, was in historical.items()
        if current.get(field) != was
    }


def build_archive(current):
    """Per-month overrides for prices that were not what they are today.

    A month is represented by the table at its **end**, which is the one most
    likely to carry the model at all. A price that moved mid-month is therefore
    attributed to the whole of it: monthly is the granularity, and a bucket
    older than the hourly retention has no finer date to be rated by anyway.
    """
    archive = {}
    for start in month_starts(ARCHIVE_MONTHS):
        label = start.strftime("%Y-%m")
        until = next_month(start).isoformat()
        commits = get_json(COMMITS.format(until=until))
        if not commits:
            print(f"  {label}: no commit found, skipped", file=sys.stderr)
            continue
        table = slice_table(get_json(RAW.format(ref=commits[0]["sha"])), tiers=False)
        overrides = {}
        for name, historical in table.items():
            fields = overrides_for(current.get(name, {}), historical)
            if fields:
                overrides[name] = fields
        if overrides:
            archive[label] = overrides
        print(
            f"  {label}: {len(table):4} models, {len(overrides):3} overrides",
            file=sys.stderr,
        )
    return archive


def write_pair(files):
    """Write every file, or leave every one of them as it was.

    Each is staged beside its target and renamed only once all of them have
    been written, so a failure part-way through cannot leave a half-updated
    pair behind. Two renames are not one atomic step, but the window is a
    syscall rather than a network walk.
    """
    staged = []
    try:
        for path, payload in files:
            tmp = path.with_suffix(path.suffix + ".tmp")
            tmp.write_text(json.dumps(payload, indent=1, sort_keys=True) + "\n")
            staged.append((tmp, path))
        for tmp, path in staged:
            tmp.replace(path)
    finally:
        for tmp, _ in staged:
            tmp.unlink(missing_ok=True)


def main():
    current = slice_table(get_json(RAW.format(ref="main")))
    # LiteLLM drops entries for models their vendor still sells
    # (`moonshot/kimi-k2-thinking`, 2026-10). The last price this table
    # carried stands, as `PriceTable::or_vendored` keeps it at runtime.
    if OUT.exists():
        upstream = dict(current)
        for name, entry in json.loads(OUT.read_text()).items():
            if not resolves(upstream, name):
                current[name] = entry
        current = dict(sorted(current.items()))

    for provider in ("claude", "codex", "kimi", "grok", "glm"):
        count = sum(1 for k in current if attribute(k) == provider)
        print(f"{provider:8} {count:5} entries", file=sys.stderr)
        if count == 0:
            sys.exit(f"no {provider} models survived the filter - check attribute()")

    # Both are built before either is written. The archive walk is a dozen
    # network calls and any of them can fail; writing the current table first
    # would leave a fresh `prices.json` beside an archive built against the
    # previous one, and every override in it aimed at the wrong baseline.
    print(f"building {ARCHIVE_MONTHS} months of price history", file=sys.stderr)
    archive = build_archive(current)

    # Staged and renamed rather than written in place. The two files are one
    # artefact - an override means nothing without the baseline it was measured
    # against - and a write that fails on the second would otherwise leave a
    # fresh table beside a stale archive, which is the state this whole ordering
    # exists to avoid.
    write_pair([(OUT, current), (ARCHIVE_OUT, archive)])

    print(f"wrote {len(current)} entries to {OUT}", file=sys.stderr)
    total = sum(len(v) for v in archive.values())
    size = ARCHIVE_OUT.stat().st_size
    print(
        f"wrote {total} overrides across {len(archive)} months "
        f"to {ARCHIVE_OUT} ({size / 1024:.1f} KiB)",
        file=sys.stderr,
    )


if __name__ == "__main__":
    main()
