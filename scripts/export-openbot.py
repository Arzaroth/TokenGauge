"""Export ephemeral Codex usage from a default-account-only OpenBot installation."""

import argparse
import hashlib
import json
import re
import sqlite3
import tempfile
from contextlib import closing
from datetime import datetime, timezone
from pathlib import Path

SIDE_SESSION = re.compile(
    r"(?:workflow|finish-check|thread-title|memory-review|follow-up|web-search|voice-summary):"
    r"[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}"
)
COUNTERS = ("uncachedInput", "output", "cachedInput", "cacheCreation")


def check_accounts(root):
    try:
        registry = json.loads((root / "openbot-provider-accounts-v1.json").read_bytes())
    except FileNotFoundError:
        return
    if registry["version"] != 1 or not isinstance(registry["accounts"], list):
        raise ValueError("unsupported account registry")
    if any(account["provider"] == "codex" for account in registry["accounts"]):
        raise SystemExit("OpenBot export refused. A named Codex account makes usage ambiguous.")


def digest(*parts):
    return hashlib.sha256(json.dumps(parts).encode()).hexdigest()


def records(db):
    rows = db.execute("""
        SELECT session_id, agent_id, record_id, occurred_at, model, tokens_json
        FROM agent_usage_records
        WHERE provider = 'codex' AND instr(session_id, ':') > 0
    """)
    for session, agent, record, at, model, raw in rows:
        if not SIDE_SESSION.fullmatch(session):
            continue
        tokens = json.loads(raw)
        counts = [tokens[key] for key in COUNTERS]
        if re.fullmatch(r"[0-9]{8}T[0-9]{6}Z", at):
            timestamp = datetime.strptime(at, "%Y%m%dT%H%M%S%z")
        else:
            timestamp = datetime.fromisoformat(at.replace("Z", "+00:00"))
        if (not all(type(n) is int and 0 <= n < 2**32 for n in counts)
                or not re.fullmatch(r"[a-zA-Z0-9._-]{1,128}", model)
                or timestamp.tzinfo is None):
            raise ValueError("invalid background usage")
        at = timestamp.astimezone(timezone.utc).isoformat().replace("+00:00", "Z")
        fresh, output, cached, written = counts
        yield dict(session=digest(session), id=digest(agent, record), at=at, model=model,
                   input=fresh, output=output, read=cached, write=written)


def export(root, directory):
    check_accounts(root)
    uri = (root / "openbot.db").absolute().as_uri() + "?mode=ro"
    with closing(sqlite3.connect(uri, uri=True)) as db:
        db.execute("PRAGMA query_only=ON")
        db.execute("PRAGMA trusted_schema=OFF")
        out = tempfile.NamedTemporaryFile("w", dir=directory, delete=False)
        temp = Path(out.name)
        try:
            with out:
                for record in records(db):
                    print(json.dumps(record, separators=(",", ":")), file=out)
            check_accounts(root)
            temp.replace(directory / "openbot.jsonl")
        finally:
            temp.unlink(missing_ok=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--default-codex-only", action="store_true", required=True,
                        help="confirm that the usage history belongs to one default Codex account")
    parser.add_argument("openbot_data", type=Path, help="directory containing openbot.db")
    parser.add_argument("output", type=Path, help="private export directory outside the transcript trees")
    args = parser.parse_args()
    try:
        export(args.openbot_data, args.output)
    except (OSError, sqlite3.Error, ValueError, TypeError, KeyError, OverflowError, AttributeError) as error:
        parser.exit(1, f"OpenBot export failed ({type(error).__name__}). Check the database, accounts and output directory.\n")
