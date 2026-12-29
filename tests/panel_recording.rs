//! Shared input and expectations for the in-process and command line renderers.
//! JSON consumers replay the same panel.json directly.
use chrono::{Duration, Utc};
use serde_json::Value;

pub fn seed() -> String {
    let now = Utc::now();
    include_str!("../crates/tokengauge-waybar/tests/fixtures/snapshot.json")
        .replace(
            "{{SESSION_RESET}}",
            &(now + Duration::hours(2)).to_rfc3339(),
        )
        .replace("{{WEEKLY_RESET}}", &(now + Duration::days(3)).to_rfc3339())
        .replace("{{UPDATED_AT}}", &now.to_rfc3339())
        .replace("{{UPDATED_AT_MS}}", &now.timestamp_millis().to_string())
}

pub fn expected() -> Value {
    serde_json::from_str(include_str!("qml/fixtures/panel.json")).unwrap()
}

/// Check the actual rendered text, allowing for toolkit-specific spacing and
/// markup. Countdown strings and projections change with the clock.
pub fn assert_details(text: &str, row: &Value) {
    for section in row["panel"].as_array().unwrap() {
        for reading in section["rows"].as_array().unwrap() {
            for field in ["label", "value", "suffix"] {
                let value = reading[field].as_str().unwrap();
                assert!(text.contains(value), "missing {value} in {}", row["label"]);
            }
        }
    }
}
