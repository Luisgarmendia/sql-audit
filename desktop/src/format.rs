//! Formatting helpers for table cells, detail panes and freshness labels.

use std::time::SystemTime;

use chrono::{DateTime, Datelike, Duration as ChronoDuration, Utc};

pub fn parse_time(value: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|time| time.with_timezone(&Utc))
}

pub fn format_relative(value: &str, now: DateTime<Utc>) -> String {
    let Some(time) = parse_time(value) else {
        return value.to_string();
    };
    let seconds = now.signed_duration_since(time).num_seconds().max(0);
    if seconds < 5 {
        "just now".to_string()
    } else if seconds < 60 {
        format!("{seconds}s ago")
    } else if seconds < 3600 {
        format!("{}m ago", seconds / 60)
    } else if seconds < 86_400 {
        format!("{}h ago", seconds / 3600)
    } else if seconds < 30 * 86_400 {
        format!("{}d ago", seconds / 86_400)
    } else {
        format!("{} {}, {}", time.format("%b"), time.day(), time.year())
    }
}

pub fn format_exact(value: &str) -> String {
    match parse_time(value) {
        Some(time) => time.format("%Y-%m-%d %H:%M:%S UTC").to_string(),
        None => value.to_string(),
    }
}

pub fn format_freshness(updated: Option<SystemTime>, now: SystemTime) -> String {
    let Some(updated) = updated else {
        return "Not updated yet".to_string();
    };
    let seconds = now.duration_since(updated).unwrap_or_default().as_secs();
    if seconds == 0 {
        "Updated just now".to_string()
    } else if seconds < 60 {
        format!("Updated {seconds}s ago")
    } else if seconds < 3600 {
        let minutes = seconds / 60;
        let rest = seconds % 60;
        if rest == 0 {
            format!("Updated {minutes}m ago")
        } else {
            format!("Updated {minutes}m {rest}s ago")
        }
    } else if seconds < 86_400 {
        format!("Updated {}h ago", seconds / 3600)
    } else {
        format!("Updated {}d ago", seconds / 86_400)
    }
}

pub fn pretty_raw_json(raw: &str) -> String {
    if raw.trim().is_empty() {
        return String::new();
    }
    match serde_json::from_str::<serde_json::Value>(raw) {
        Ok(value) => serde_json::to_string_pretty(&value).unwrap_or_else(|_| raw.to_string()),
        Err(_) => raw.to_string(),
    }
}

/// Axis label of a dashboard bucket start: time of day for sub-hour buckets,
/// day + hour for hourly ones, and the date for daily or multi-day buckets.
pub fn format_bucket_label(t: &str, bucket_seconds: i64) -> String {
    let Some(time) = parse_time(t) else {
        return t.to_string();
    };
    if bucket_seconds >= 86_400 {
        time.format("%d %b").to_string()
    } else if bucket_seconds >= 3600 {
        time.format("%d %H:%M").to_string()
    } else {
        time.format("%H:%M").to_string()
    }
}

/// Hover label of a dashboard bucket: a date for daily buckets, a start–end
/// date range for multi-day buckets, and the exact start for sub-day buckets.
pub fn format_bucket_tooltip(t: &str, bucket_seconds: i64) -> String {
    let Some(time) = parse_time(t) else {
        return t.to_string();
    };
    if bucket_seconds >= 86_400 {
        if bucket_seconds > 86_400 {
            let end = time
                .checked_add_signed(ChronoDuration::seconds(bucket_seconds - 1))
                .unwrap_or(time);
            let start_day = time.format("%Y-%m-%d").to_string();
            let end_day = end.format("%Y-%m-%d").to_string();
            if end_day != start_day {
                return format!("{start_day} – {end_day}");
            }
        }
        return time.format("%Y-%m-%d").to_string();
    }
    format_exact(t)
}

/// Indexes of the buckets that carry an axis label (about six per chart).
pub fn axis_label_indexes(count: usize) -> Vec<usize> {
    let step = count.div_ceil(6).max(1);
    (0..count)
        .filter(|index| index % step == 0 && (step == 1 || index + step <= count))
        .collect()
}

pub fn format_showing(shown: usize, total: i64) -> String {
    if shown == 0 {
        format!("Showing 0 of {}", total.max(0))
    } else {
        format!("Showing 1–{shown} of {}", total.max(shown as i64))
    }
}

/// `≥5 in 10m` style label for an alarm rule threshold.
pub fn format_threshold(threshold: i64, window_seconds: i64) -> String {
    let window = if window_seconds > 0 && window_seconds % 3600 == 0 {
        format!("{}h", window_seconds / 3600)
    } else if window_seconds > 0 && window_seconds % 60 == 0 {
        format!("{}m", window_seconds / 60)
    } else {
        format!("{window_seconds}s")
    };
    format!("≥{threshold} in {window}")
}

pub fn format_count(value: i64) -> String {
    let digits = value.unsigned_abs().to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    if value < 0 {
        format!("-{out}")
    } else {
        out
    }
}

pub fn is_online(last_seen_at: Option<&str>, now: DateTime<Utc>) -> bool {
    let Some(last_seen_at) = last_seen_at else {
        return false;
    };
    let Some(time) = parse_time(last_seen_at) else {
        return false;
    };
    now.signed_duration_since(time).num_seconds() <= 120
}

#[cfg(test)]
mod bucket_tests {
    use super::*;

    #[test]
    fn bucket_label_depends_on_bucket_size() {
        let t = "2026-03-05T14:30:00Z";
        assert_eq!(format_bucket_label(t, 900), "14:30");
        assert_eq!(format_bucket_label(t, 3600), "05 14:30");
        assert_eq!(format_bucket_label(t, 21_600), "05 14:30");
        assert_eq!(format_bucket_label(t, 86_400), "05 Mar");
        assert_eq!(format_bucket_label(t, 2 * 86_400), "05 Mar");
        assert_eq!(
            format_bucket_label("2026-12-16T00:00:00Z", 86_400),
            "16 Dec"
        );
        assert_eq!(format_bucket_label("nope", 900), "nope");
    }

    #[test]
    fn bucket_tooltip_shows_day_and_multi_day_ranges() {
        assert_eq!(
            format_bucket_tooltip("2026-12-16T00:00:00Z", 86_400),
            "2026-12-16"
        );
        assert_eq!(
            format_bucket_tooltip("2026-12-16T00:00:00Z", 2 * 86_400),
            "2026-12-16 – 2026-12-17"
        );
        assert_eq!(
            format_bucket_tooltip("2026-12-15T17:14:22.123Z", 3600),
            "2026-12-15 17:14:22 UTC"
        );
        assert_eq!(format_bucket_tooltip("nope", 86_400), "nope");
    }

    #[test]
    fn axis_labels_are_spread_and_stay_inside_the_chart() {
        assert_eq!(axis_label_indexes(0), Vec::<usize>::new());
        assert_eq!(axis_label_indexes(5), vec![0, 1, 2, 3, 4]);
        assert_eq!(axis_label_indexes(24), vec![0, 4, 8, 12, 16, 20]);
        assert_eq!(axis_label_indexes(7), vec![0, 2, 4]);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn threshold_label() {
        assert_eq!(super::format_threshold(5, 600), "≥5 in 10m");
        assert_eq!(super::format_threshold(3, 7200), "≥3 in 2h");
        assert_eq!(super::format_threshold(2, 45), "≥2 in 45s");
    }

    use super::*;
    use chrono::{TimeZone, Utc};
    use std::time::Duration;

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 15, 17, 15, 30).unwrap()
    }

    #[test]
    fn relative_time_covers_ranges() {
        assert_eq!(format_relative("2026-12-15T17:15:28Z", now()), "just now");
        assert_eq!(format_relative("2026-12-15T17:15:00Z", now()), "30s ago");
        assert_eq!(format_relative("2026-12-15T17:13:30Z", now()), "2m ago");
        assert_eq!(format_relative("2026-12-15T15:15:30Z", now()), "2h ago");
        assert_eq!(format_relative("2026-12-13T17:15:30Z", now()), "2d ago");
        assert_eq!(
            format_relative("2026-11-01T17:15:30Z", now()),
            "Nov 1, 2026"
        );
        assert_eq!(format_relative("not-a-time", now()), "not-a-time");
    }

    #[test]
    fn exact_time_is_utc() {
        assert_eq!(
            format_exact("2026-12-15T17:14:22.123Z"),
            "2026-12-15 17:14:22 UTC"
        );
        assert_eq!(format_exact("bogus"), "bogus");
    }

    #[test]
    fn freshness_updates_with_age() {
        let base = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000);
        assert_eq!(format_freshness(None, base), "Not updated yet");
        assert_eq!(format_freshness(Some(base), base), "Updated just now");
        assert_eq!(
            format_freshness(Some(base), base + Duration::from_secs(12)),
            "Updated 12s ago"
        );
        assert_eq!(
            format_freshness(Some(base), base + Duration::from_secs(120)),
            "Updated 2m ago"
        );
        assert_eq!(
            format_freshness(Some(base), base + Duration::from_secs(125)),
            "Updated 2m 5s ago"
        );
        assert_eq!(
            format_freshness(Some(base), base + Duration::from_secs(3 * 3600)),
            "Updated 3h ago"
        );
    }

    #[test]
    fn raw_json_is_pretty_printed_when_valid() {
        assert_eq!(
            pretty_raw_json("{\"b\":1,\"a\":[1,2]}"),
            "{\n  \"b\": 1,\n  \"a\": [\n    1,\n    2\n  ]\n}"
        );
        assert_eq!(pretty_raw_json("not json"), "not json");
        assert_eq!(pretty_raw_json(""), "");
    }

    #[test]
    fn showing_range_formats_counts() {
        assert_eq!(format_showing(0, 0), "Showing 0 of 0");
        assert_eq!(format_showing(0, 12), "Showing 0 of 12");
        assert_eq!(format_showing(12, 12), "Showing 1–12 of 12");
        assert_eq!(format_showing(200, 1250), "Showing 1–200 of 1250");
    }

    #[test]
    fn counts_group_thousands() {
        assert_eq!(format_count(0), "0");
        assert_eq!(format_count(999), "999");
        assert_eq!(format_count(1_250), "1,250");
        assert_eq!(format_count(1_234_567), "1,234,567");
        assert_eq!(format_count(-1_250), "-1,250");
    }

    #[test]
    fn agent_online_window_is_two_minutes() {
        let value = "2026-12-15T17:13:30Z";
        assert!(is_online(Some(value), now()));
        assert!(!is_online(Some("2026-12-15T17:13:29Z"), now()));
        assert!(!is_online(None, now()));
        assert!(!is_online(Some("not-a-time"), now()));
    }
}
