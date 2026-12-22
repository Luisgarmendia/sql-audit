//! Formatting helpers for table cells, detail panes and freshness labels.

use std::time::SystemTime;

use chrono::{DateTime, Datelike, Duration as ChronoDuration, Utc};

pub fn parse_time(value: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|time| time.with_timezone(&Utc))
}

fn spanish_month_abbr(month: u32) -> &'static str {
    match month {
        1 => "ene",
        2 => "feb",
        3 => "mar",
        4 => "abr",
        5 => "may",
        6 => "jun",
        7 => "jul",
        8 => "ago",
        9 => "sep",
        10 => "oct",
        11 => "nov",
        12 => "dic",
        _ => "",
    }
}

pub fn format_relative(value: &str, now: DateTime<Utc>) -> String {
    let Some(time) = parse_time(value) else {
        return value.to_string();
    };
    let seconds = now.signed_duration_since(time).num_seconds().max(0);
    if seconds < 5 {
        "justo ahora".to_string()
    } else if seconds < 60 {
        format!("hace {seconds} s")
    } else if seconds < 3600 {
        format!("hace {} min", seconds / 60)
    } else if seconds < 86_400 {
        format!("hace {} h", seconds / 3600)
    } else {
        let days = seconds / 86_400;
        if days == 1 {
            "ayer".to_string()
        } else if days < 30 {
            format!("hace {days} d")
        } else {
            format!(
                "{} {} {}",
                time.day(),
                spanish_month_abbr(time.month()),
                time.year()
            )
        }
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
        return "Sin actualizar todavía".to_string();
    };
    let seconds = now.duration_since(updated).unwrap_or_default().as_secs();
    if seconds == 0 {
        "Actualizado ahora mismo".to_string()
    } else if seconds < 60 {
        format!("Actualizado hace {seconds} s")
    } else if seconds < 3600 {
        let minutes = seconds / 60;
        let rest = seconds % 60;
        if rest == 0 {
            format!("Actualizado hace {minutes} min")
        } else {
            format!("Actualizado hace {minutes} min {rest} s")
        }
    } else if seconds < 86_400 {
        format!("Actualizado hace {} h", seconds / 3600)
    } else {
        format!("Actualizado hace {} d", seconds / 86_400)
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
        format!("{:02} {}", time.day(), spanish_month_abbr(time.month()))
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
        format!("Mostrando 0 de {}", total.max(0))
    } else {
        format!("Mostrando 1–{shown} de {}", total.max(shown as i64))
    }
}

/// Spanish pagination summary for the Audit log, e.g.
/// `1–200 de 5.230 · página 1/27`. Returns `None` when there are no events.
pub fn format_event_page(offset: usize, limit: usize, total: i64) -> Option<String> {
    if total <= 0 || limit == 0 {
        return None;
    }
    let total = total as usize;
    let offset = offset.min(((total - 1) / limit) * limit);
    let start = offset + 1;
    let end = offset.saturating_add(limit).min(total);
    let page = offset / limit + 1;
    let pages = total.div_ceil(limit);
    Some(format!(
        "{}–{} de {} · página {page}/{pages}",
        format_count_dot(start),
        format_count_dot(end),
        format_count_dot(total),
    ))
}

/// `≥5 en 10m` style label for an alarm rule threshold.
pub fn format_threshold(threshold: i64, window_seconds: i64) -> String {
    let window = if window_seconds > 0 && window_seconds % 3600 == 0 {
        format!("{}h", window_seconds / 3600)
    } else if window_seconds > 0 && window_seconds % 60 == 0 {
        format!("{}m", window_seconds / 60)
    } else {
        format!("{window_seconds}s")
    };
    format!("≥{threshold} en {window}")
}

/// Compact duration such as `45 s`, `5 min`, `1 h 5 min` or `1 d 1 h`.
pub fn format_duration(seconds: i64) -> String {
    let seconds = seconds.max(0);
    let (days, hours, minutes) = (
        seconds / 86_400,
        seconds % 86_400 / 3600,
        seconds % 3600 / 60,
    );
    let pair = |big: i64, big_unit: &str, small: i64, small_unit: &str| {
        if small == 0 {
            format!("{big} {big_unit}")
        } else {
            format!("{big} {big_unit} {small} {small_unit}")
        }
    };
    if days > 0 {
        pair(days, "d", hours, "h")
    } else if hours > 0 {
        pair(hours, "h", minutes, "min")
    } else if minutes > 0 {
        format!("{minutes} min")
    } else {
        format!("{seconds} s")
    }
}

/// Human-readable database/backup size using MB below one GiB and GB above.
pub fn format_size(bytes: i64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let value = bytes.max(0) as f64;
    if value >= GB {
        format!("{:.2} GB", value / GB)
    } else if value >= MB {
        format!("{:.1} MB", value / MB)
    } else if value > 0.0 {
        format!("{:.2} MB", value / MB)
    } else {
        "0 MB".to_string()
    }
}

fn group_thousands(value: i64, separator: char) -> String {
    let digits = value.unsigned_abs().to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(separator);
        }
        out.push(ch);
    }
    if value < 0 {
        format!("-{out}")
    } else {
        out
    }
}

pub fn format_count(value: i64) -> String {
    group_thousands(value, ',')
}

fn format_count_dot(value: usize) -> String {
    group_thousands(value as i64, '.')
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
        assert_eq!(format_bucket_label(t, 86_400), "05 mar");
        assert_eq!(format_bucket_label(t, 2 * 86_400), "05 mar");
        assert_eq!(
            format_bucket_label("2026-12-16T00:00:00Z", 86_400),
            "16 dic"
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
    fn duration_uses_the_two_largest_units() {
        assert_eq!(format_duration(-5), "0 s");
        assert_eq!(format_duration(0), "0 s");
        assert_eq!(format_duration(45), "45 s");
        assert_eq!(format_duration(300), "5 min");
        assert_eq!(format_duration(3900), "1 h 5 min");
        assert_eq!(format_duration(7200), "2 h");
        assert_eq!(format_duration(90_000), "1 d 1 h");
        assert_eq!(format_duration(86_400), "1 d");
    }

    #[test]
    fn threshold_label() {
        assert_eq!(super::format_threshold(5, 600), "≥5 en 10m");
        assert_eq!(super::format_threshold(3, 7200), "≥3 en 2h");
        assert_eq!(super::format_threshold(2, 45), "≥2 en 45s");
    }

    use super::*;
    use chrono::{TimeZone, Utc};
    use std::time::Duration;

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 15, 17, 15, 30).unwrap()
    }

    #[test]
    fn relative_time_covers_ranges() {
        assert_eq!(
            format_relative("2026-12-15T17:15:28Z", now()),
            "justo ahora"
        );
        assert_eq!(format_relative("2026-12-15T17:15:00Z", now()), "hace 30 s");
        assert_eq!(format_relative("2026-12-15T17:13:30Z", now()), "hace 2 min");
        assert_eq!(format_relative("2026-12-15T15:15:30Z", now()), "hace 2 h");
        assert_eq!(format_relative("2026-12-14T17:15:30Z", now()), "ayer");
        assert_eq!(format_relative("2026-12-13T17:15:30Z", now()), "hace 2 d");
        assert_eq!(format_relative("2026-11-01T17:15:30Z", now()), "1 nov 2026");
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
        assert_eq!(format_freshness(None, base), "Sin actualizar todavía");
        assert_eq!(
            format_freshness(Some(base), base),
            "Actualizado ahora mismo"
        );
        assert_eq!(
            format_freshness(Some(base), base + Duration::from_secs(12)),
            "Actualizado hace 12 s"
        );
        assert_eq!(
            format_freshness(Some(base), base + Duration::from_secs(120)),
            "Actualizado hace 2 min"
        );
        assert_eq!(
            format_freshness(Some(base), base + Duration::from_secs(125)),
            "Actualizado hace 2 min 5 s"
        );
        assert_eq!(
            format_freshness(Some(base), base + Duration::from_secs(3 * 3600)),
            "Actualizado hace 3 h"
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
        assert_eq!(format_showing(0, 0), "Mostrando 0 de 0");
        assert_eq!(format_showing(0, 12), "Mostrando 0 de 12");
        assert_eq!(format_showing(12, 12), "Mostrando 1–12 de 12");
        assert_eq!(format_showing(200, 1250), "Mostrando 1–200 de 1250");
    }

    #[test]
    fn event_pagination_info_formats_spanish_range_and_pages() {
        assert_eq!(format_event_page(0, 200, 0), None);
        assert_eq!(
            format_event_page(0, 200, 5230).as_deref(),
            Some("1–200 de 5.230 · página 1/27")
        );
        assert_eq!(
            format_event_page(5200, 200, 5230).as_deref(),
            Some("5.201–5.230 de 5.230 · página 27/27")
        );
        assert_eq!(
            format_event_page(200, 200, 350).as_deref(),
            Some("201–350 de 350 · página 2/2")
        );
        assert_eq!(
            format_event_page(1000, 200, 350).as_deref(),
            Some("201–350 de 350 · página 2/2")
        );
    }

    #[test]
    fn sizes_use_mb_and_gb() {
        assert_eq!(format_size(0), "0 MB");
        assert_eq!(format_size(512 * 1024), "0.50 MB");
        assert_eq!(format_size(12 * 1024 * 1024), "12.0 MB");
        assert_eq!(format_size(3 * 1024 * 1024 * 1024), "3.00 GB");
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
