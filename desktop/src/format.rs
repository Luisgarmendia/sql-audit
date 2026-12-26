//! Formatting helpers for table cells, detail panes and freshness labels.

use std::cell::RefCell;
use std::time::SystemTime;

use chrono::{
    DateTime, Datelike, Duration as ChronoDuration, NaiveDateTime, NaiveTime, SecondsFormat, Utc,
};

use crate::i18n;

pub fn parse_time(value: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|time| time.with_timezone(&Utc))
}

/// The platform time zone as its UTC offset periods
/// (`GET /api/settings/timezone`), so no time zone database is needed.
#[derive(Clone, Debug, PartialEq)]
pub struct Zone {
    name: String,
    /// `(from, offset in seconds)`, ordered by `from`.
    periods: Vec<(DateTime<Utc>, i64)>,
}

impl Zone {
    /// `None` without a name or a period.
    pub fn new(name: impl Into<String>, periods: Vec<(DateTime<Utc>, i64)>) -> Option<Zone> {
        let name = name.into();
        (!name.is_empty() && !periods.is_empty()).then_some(Zone { name, periods })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Wall clock of `at`: the offset of the last period starting at or before
    /// it, the first one before them all.
    fn local(&self, at: DateTime<Utc>) -> NaiveDateTime {
        let index = self.periods.partition_point(|(from, _)| *from <= at);
        let (_, offset) = self.periods[index.saturating_sub(1)];
        at.naive_utc() + ChronoDuration::seconds(offset)
    }

    /// Instant of a wall clock in this zone. A repeated time is the first of
    /// the two; a skipped one moves forward by the size of the gap.
    fn wall_to_utc(&self, wall: NaiveDateTime) -> DateTime<Utc> {
        let wall_utc = DateTime::<Utc>::from_naive_utc_and_offset(wall, Utc);
        let offset_at = |at: DateTime<Utc>| {
            self.local(at)
                .signed_duration_since(at.naive_utc())
                .num_seconds()
        };
        // Offsets on both sides of any change near that time.
        let before =
            wall_utc - ChronoDuration::seconds(offset_at(wall_utc - ChronoDuration::days(1)));
        let after =
            wall_utc - ChronoDuration::seconds(offset_at(wall_utc + ChronoDuration::days(1)));
        [before, after]
            .into_iter()
            .filter(|instant| self.local(*instant) == wall)
            .min()
            .unwrap_or(before)
    }
}

fn parse_zone_input(value: &str) -> Option<NaiveDateTime> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M")
        .or_else(|_| NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S"))
        .ok()
}

/// Instant of a `YYYY-MM-DDTHH:MM` wall clock typed in `zone`, in RFC 3339
/// UTC. A repeated hour means the first of the two; a skipped one moves
/// forward by the gap.
pub fn zone_input_to_rfc3339(value: &str, zone: &Zone) -> Option<String> {
    let wall = parse_zone_input(value)?;
    Some(
        zone.wall_to_utc(wall)
            .to_rfc3339_opts(SecondsFormat::Secs, true),
    )
}

/// `YYYY-MM-DDTHH:MM` wall clock of an RFC 3339 instant in `zone`.
pub fn zone_rfc3339_to_input(value: &str, zone: &Zone) -> Option<String> {
    let time = parse_time(value)?;
    Some(zone.local(time).format("%Y-%m-%dT%H:%M").to_string())
}

/// [`zone_input_to_rfc3339`] in the platform zone (UTC while unknown).
pub fn local_input_to_rfc3339(value: &str) -> Option<String> {
    let wall = parse_zone_input(value)?;
    ZONE.with(|zone| match zone.borrow().as_ref() {
        Some(zone) => Some(
            zone.wall_to_utc(wall)
                .to_rfc3339_opts(SecondsFormat::Secs, true),
        ),
        None => Some(
            DateTime::<Utc>::from_naive_utc_and_offset(wall, Utc)
                .to_rfc3339_opts(SecondsFormat::Secs, true),
        ),
    })
}

/// [`zone_rfc3339_to_input`] in the platform zone (UTC while unknown).
pub fn rfc3339_to_local_input(value: &str) -> Option<String> {
    let time = parse_time(value)?;
    Some(local_time(time).format("%Y-%m-%dT%H:%M").to_string())
}

thread_local! {
    /// Zone every time is shown in; `None` (UTC, and labelled so) until the
    /// server says otherwise. Per thread: only the interface thread sets it and
    /// draws.
    static ZONE: RefCell<Option<Zone>> = const { RefCell::new(None) };
}

/// Replaces the zone; true when it differs from the one in use.
pub fn set_zone(zone: Option<Zone>) -> bool {
    ZONE.with(|current| {
        let changed = *current.borrow() != zone;
        *current.borrow_mut() = zone;
        changed
    })
}

/// Name of the platform zone, when the server has told it.
pub fn zone_name() -> Option<String> {
    ZONE.with(|zone| zone.borrow().as_ref().map(|zone| zone.name.clone()))
}

/// Name to show once per view for the times in it.
pub fn zone_label() -> String {
    zone_name().unwrap_or_else(|| "UTC".to_string())
}

/// Wall clock of `at` in the platform zone (UTC while unknown).
pub fn local_time(at: DateTime<Utc>) -> NaiveDateTime {
    ZONE.with(|zone| match zone.borrow().as_ref() {
        Some(zone) => zone.local(at),
        None => at.naive_utc(),
    })
}

/// The exact value in UTC, and says so.
pub fn format_exact_utc(value: &str) -> String {
    match parse_time(value) {
        Some(time) => time.format("%Y-%m-%d %H:%M:%S UTC").to_string(),
        None => value.to_string(),
    }
}

/// Event detail: the platform time and, once a zone is known, the UTC value.
pub fn format_exact_detail(value: &str) -> String {
    if zone_name().is_none() || parse_time(value).is_none() {
        return format_exact_utc(value);
    }
    format!("{} · {}", format_exact(value), format_exact_utc(value))
}

/// Timestamp of an agent log line: the numeric millis when present, the
/// RFC 3339 text otherwise, and a dash when the API sent neither.
pub fn format_log_time(unix_ms: i64, timestamp: &str) -> String {
    if unix_ms > 0 {
        if let Some(time) = DateTime::<Utc>::from_timestamp_millis(unix_ms) {
            return local_time(time).format("%m-%d %H:%M:%S").to_string();
        }
    }
    if timestamp.trim().is_empty() {
        "—".to_string()
    } else {
        format_exact(timestamp)
    }
}

fn month_abbr(month: u32) -> &'static str {
    match month {
        1 => i18n::t("format.month_jan"),
        2 => i18n::t("format.month_feb"),
        3 => i18n::t("format.month_mar"),
        4 => i18n::t("format.month_apr"),
        5 => i18n::t("format.month_may"),
        6 => i18n::t("format.month_jun"),
        7 => i18n::t("format.month_jul"),
        8 => i18n::t("format.month_aug"),
        9 => i18n::t("format.month_sep"),
        10 => i18n::t("format.month_oct"),
        11 => i18n::t("format.month_nov"),
        12 => i18n::t("format.month_dec"),
        _ => "",
    }
}

pub fn format_relative(value: &str, now: DateTime<Utc>) -> String {
    let Some(time) = parse_time(value) else {
        return value.to_string();
    };
    let seconds = now.signed_duration_since(time).num_seconds().max(0);
    if seconds < 5 {
        i18n::t("format.relative_now").to_string()
    } else if seconds < 60 {
        i18n::t_fmt(
            "format.relative_seconds",
            &[("seconds", &seconds.to_string())],
        )
    } else if seconds < 3600 {
        i18n::t_fmt(
            "format.relative_minutes",
            &[("minutes", &(seconds / 60).to_string())],
        )
    } else if seconds < 86_400 {
        i18n::t_fmt(
            "format.relative_hours",
            &[("hours", &(seconds / 3600).to_string())],
        )
    } else {
        let days = seconds / 86_400;
        if days == 1 {
            i18n::t("format.relative_yesterday").to_string()
        } else if days < 30 {
            i18n::t_fmt("format.relative_days", &[("days", &days.to_string())])
        } else {
            let date = local_time(time);
            i18n::t_fmt(
                "format.date_dmy",
                &[
                    ("day", &date.day().to_string()),
                    ("month", month_abbr(date.month())),
                    ("year", &date.year().to_string()),
                ],
            )
        }
    }
}

/// Date and time in the platform zone, without its name: each view names it
/// once. Until the zone is known it is UTC and says so.
pub fn format_exact(value: &str) -> String {
    match parse_time(value) {
        Some(time) if zone_name().is_some() => {
            local_time(time).format("%Y-%m-%d %H:%M:%S").to_string()
        }
        _ => format_exact_utc(value),
    }
}

pub fn format_freshness(updated: Option<SystemTime>, now: SystemTime) -> String {
    let Some(updated) = updated else {
        return i18n::t("format.freshness_never").to_string();
    };
    let seconds = now.duration_since(updated).unwrap_or_default().as_secs();
    if seconds == 0 {
        i18n::t("format.freshness_now").to_string()
    } else if seconds < 60 {
        i18n::t_fmt(
            "format.freshness_seconds",
            &[("seconds", &seconds.to_string())],
        )
    } else if seconds < 3600 {
        let minutes = seconds / 60;
        let rest = seconds % 60;
        if rest == 0 {
            i18n::t_fmt(
                "format.freshness_minutes",
                &[("minutes", &minutes.to_string())],
            )
        } else {
            i18n::t_fmt(
                "format.freshness_minutes_seconds",
                &[
                    ("minutes", &minutes.to_string()),
                    ("rest", &rest.to_string()),
                ],
            )
        }
    } else if seconds < 86_400 {
        i18n::t_fmt(
            "format.freshness_hours",
            &[("hours", &(seconds / 3600).to_string())],
        )
    } else {
        i18n::t_fmt(
            "format.freshness_days",
            &[("days", &(seconds / 86_400).to_string())],
        )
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
        // The server cuts days in UTC: name the platform day holding most.
        let shift = ChronoDuration::hours(if zone_name().is_some() { 12 } else { 0 });
        let day = local_time(time + shift);
        format!("{:02} {}", day.day(), month_abbr(day.month()))
    } else if bucket_seconds >= 3600 {
        local_time(time).format("%d %H:%M").to_string()
    } else {
        local_time(time).format("%H:%M").to_string()
    }
}

/// Exclusive end of the bucket starting at `start`: the one the server sent,
/// else the nominal width (a local day lasts 23 to 25 hours across DST).
pub fn bucket_end(start: DateTime<Utc>, end: &str, bucket_seconds: i64) -> DateTime<Utc> {
    parse_time(end)
        .filter(|end| *end > start)
        .unwrap_or_else(|| start + ChronoDuration::seconds(bucket_seconds.max(1)))
}

/// Hover label of a dashboard bucket: a date for daily buckets, a start–end
/// date range for multi-day buckets, and the exact start for sub-day buckets.
pub fn format_bucket_tooltip(t: &str, end: &str, bucket_seconds: i64) -> String {
    let Some(time) = parse_time(t) else {
        return t.to_string();
    };
    if bucket_seconds >= 86_400 {
        let start = local_time(time);
        let end = bucket_end(time, end, bucket_seconds);
        // A day cut elsewhere than at platform midnight: give both ends.
        if zone_name().is_some() && start.time() != NaiveTime::MIN {
            return format!(
                "{} – {}",
                start.format("%Y-%m-%d %H:%M"),
                local_time(end).format("%Y-%m-%d %H:%M")
            );
        }
        let start_day = start.format("%Y-%m-%d").to_string();
        if bucket_seconds > 86_400 {
            // Noon of the last day, so a DST hour does not move the date.
            let last = end - ChronoDuration::seconds(43_200);
            let end_day = local_time(last).format("%Y-%m-%d").to_string();
            if end_day != start_day {
                return format!("{start_day} – {end_day}");
            }
        }
        return start_day;
    }
    format_exact(t)
}

/// A `YYYY-MM-DD` calendar day, as written: no zone applies to it.
pub fn format_calendar_day(day: &str) -> String {
    match chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d") {
        Ok(date) => i18n::t_fmt(
            "format.date_dmy",
            &[
                ("day", &format!("{:02}", date.day())),
                ("month", month_abbr(date.month())),
                ("year", &date.year().to_string()),
            ],
        ),
        Err(_) => day.to_string(),
    }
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
        i18n::t_fmt(
            "format.showing_zero",
            &[("total", &total.max(0).to_string())],
        )
    } else {
        i18n::t_fmt(
            "format.showing_range",
            &[
                ("shown", &shown.to_string()),
                ("total", &total.max(shown as i64).to_string()),
            ],
        )
    }
}

/// Pagination summary for the Audit log, e.g.
/// `1–200 de 5.230 · página 1/27`. Returns `None` when there are no events.
pub fn format_event_page(offset: usize, limit: usize, total: i64) -> Option<String> {
    if total <= 0 || limit == 0 {
        return None;
    }
    let total_count = total as usize;
    let offset = offset.min(((total_count - 1) / limit) * limit);
    let start = offset + 1;
    let end = offset.saturating_add(limit).min(total_count);
    let page = offset / limit + 1;
    let pages = total_count.div_ceil(limit);
    let number = |value: usize| {
        if i18n::current() == i18n::Lang::En {
            format_count(value as i64)
        } else {
            format_count_dot(value)
        }
    };
    Some(i18n::t_fmt(
        "format.event_page",
        &[
            ("start", &number(start)),
            ("end", &number(end)),
            ("total", &number(total_count)),
            ("page", &page.to_string()),
            ("pages", &pages.to_string()),
        ],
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
    i18n::t_fmt(
        "format.threshold",
        &[
            ("threshold", &threshold.to_string()),
            ("window", &window),
        ],
    )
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
mod zone_tests {
    use super::*;

    fn at(text: &str) -> DateTime<Utc> {
        parse_time(text).unwrap()
    }

    fn zone(name: &str, periods: &[(&str, i64)]) -> Zone {
        Zone::new(
            name,
            periods
                .iter()
                .map(|(from, offset)| (at(from), *offset))
                .collect(),
        )
        .unwrap()
    }

    fn tegucigalpa() -> Zone {
        zone(
            "America/Tegucigalpa",
            &[
                ("2000-01-01T00:00:00Z", -21600),
                ("2006-05-07T06:00:00Z", -18000),
                ("2006-08-07T05:00:00Z", -21600),
            ],
        )
    }

    fn new_york() -> Zone {
        zone(
            "America/New_York",
            &[
                ("2025-11-02T06:00:00Z", -18000),
                ("2026-03-08T07:00:00Z", -14400),
                ("2026-11-01T06:00:00Z", -18000),
            ],
        )
    }

    #[test]
    fn a_zone_needs_a_name_and_a_period() {
        assert_eq!(Zone::new("", vec![(at("2000-01-01T00:00:00Z"), 0)]), None);
        assert_eq!(Zone::new("UTC", Vec::new()), None);
    }

    #[test]
    fn times_stay_labelled_utc_until_the_zone_is_known() {
        set_zone(None);
        assert_eq!((zone_name(), zone_label()), (None, "UTC".to_string()));
        let value = "2026-12-15T17:14:22Z";
        assert_eq!(format_exact(value), "2026-12-15 17:14:22 UTC");
        assert_eq!(format_exact_detail(value), "2026-12-15 17:14:22 UTC");
        assert_eq!(format_log_time(1_765_818_862_000, ""), "12-15 17:14:22");
    }

    #[test]
    fn tegucigalpa_times_are_six_hours_behind() {
        assert!(set_zone(Some(tegucigalpa())));
        assert!(!set_zone(Some(tegucigalpa())));
        assert_eq!(zone_label(), "America/Tegucigalpa");
        let value = "2026-12-15T17:14:22.5Z";
        assert_eq!(format_exact(value), "2026-12-15 11:14:22");
        assert_eq!(format_exact_utc(value), "2026-12-15 17:14:22 UTC");
        assert_eq!(
            format_exact_detail(value),
            "2026-12-15 11:14:22 · 2026-12-15 17:14:22 UTC"
        );
        assert_eq!(format_exact("bogus"), "bogus");
        assert_eq!(format_exact_detail("bogus"), "bogus");
        // Agent logs: millis first, the text otherwise.
        assert_eq!(format_log_time(1_765_818_862_000, ""), "12-15 11:14:22");
        assert_eq!(
            format_log_time(0, "2026-01-01T03:00:00Z"),
            "2025-12-31 21:00:00"
        );
        assert_eq!(format_log_time(0, " "), "—");
        // A past period, and the first one before the span.
        assert_eq!(format_exact("2006-06-01T12:00:00Z"), "2006-06-01 07:00:00");
        assert_eq!(format_exact("1999-01-01T12:00:00Z"), "1999-01-01 06:00:00");
        // Old relative times are dates, of the platform day.
        assert_eq!(
            format_relative("2026-11-01T03:00:00Z", at("2026-12-15T00:00:00Z")),
            "31 oct 2026"
        );
        set_zone(None);
    }

    #[test]
    fn skipped_and_repeated_hours_follow_the_offset_periods() {
        set_zone(Some(new_york()));
        // 02:00-03:00 does not happen on 8 March.
        assert_eq!(format_exact("2026-03-08T06:59:59Z"), "2026-03-08 01:59:59");
        assert_eq!(format_exact("2026-03-08T07:00:00Z"), "2026-03-08 03:00:00");
        // 01:00-02:00 happens twice on 1 November; UTC tells them apart.
        assert_eq!(
            format_exact_detail("2026-11-01T05:30:00Z"),
            "2026-11-01 01:30:00 · 2026-11-01 05:30:00 UTC"
        );
        assert_eq!(
            format_exact_detail("2026-11-01T06:30:00Z"),
            "2026-11-01 01:30:00 · 2026-11-01 06:30:00 UTC"
        );
        // After the last period it keeps applying.
        assert_eq!(format_exact("2030-07-01T12:00:00Z"), "2030-07-01 07:00:00");
        set_zone(None);
    }

    #[test]
    fn chart_labels_follow_the_zone() {
        set_zone(Some(tegucigalpa()));
        let hour = "2026-05-02T03:00:00Z";
        assert_eq!(format_bucket_label(hour, 900), "21:00");
        assert_eq!(format_bucket_label(hour, 3600), "01 21:00");
        assert_eq!(format_bucket_tooltip(hour, "", 3600), "2026-05-01 21:00:00");
        // A UTC day is named after the platform day holding most of it, and
        // its tooltip gives the platform bounds.
        let day = "2026-05-02T00:00:00Z";
        assert_eq!(format_bucket_label(day, 86_400), "02 may");
        assert_eq!(
            format_bucket_tooltip(day, "", 86_400),
            "2026-05-01 18:00 – 2026-05-02 18:00"
        );
        assert_eq!(
            format_bucket_tooltip(day, "", 2 * 86_400),
            "2026-05-01 18:00 – 2026-05-03 18:00"
        );
        // A day cut at platform midnight is just that date.
        set_zone(Some(tegucigalpa()));
        let local_day = "2026-05-02T06:00:00Z";
        assert_eq!(format_bucket_label(local_day, 86_400), "02 may");
        assert_eq!(format_bucket_tooltip(local_day, "", 86_400), "2026-05-02");
        assert_eq!(
            format_bucket_tooltip(local_day, "", 2 * 86_400),
            "2026-05-02 – 2026-05-03"
        );
        set_zone(Zone::new("UTC", vec![(at("2000-01-01T00:00:00Z"), 0)]));
        assert_eq!(format_bucket_tooltip(day, "", 86_400), "2026-05-02");
        set_zone(None);
    }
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
            format_bucket_tooltip("2026-12-16T00:00:00Z", "", 86_400),
            "2026-12-16"
        );
        assert_eq!(
            format_bucket_tooltip("2026-12-16T00:00:00Z", "", 2 * 86_400),
            "2026-12-16 – 2026-12-17"
        );
        assert_eq!(
            format_bucket_tooltip("2026-12-15T17:14:22.123Z", "", 3600),
            "2026-12-15 17:14:22 UTC"
        );
        assert_eq!(format_bucket_tooltip("nope", "", 86_400), "nope");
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

#[cfg(test)]
mod day_bucket_tests {
    use super::*;

    fn at(text: &str) -> DateTime<Utc> {
        parse_time(text).unwrap()
    }

    fn zone(name: &str, periods: &[(&str, i64)]) -> Zone {
        Zone::new(
            name,
            periods
                .iter()
                .map(|(from, offset)| (at(from), *offset))
                .collect(),
        )
        .unwrap()
    }

    fn tegucigalpa() -> Zone {
        zone("America/Tegucigalpa", &[("2000-01-01T00:00:00Z", -21600)])
    }

    fn new_york() -> Zone {
        zone(
            "America/New_York",
            &[
                ("2025-11-02T06:00:00Z", -18000),
                ("2026-03-08T07:00:00Z", -14400),
                ("2026-11-01T06:00:00Z", -18000),
            ],
        )
    }

    #[test]
    fn day_buckets_end_where_the_server_says() {
        // New York skips an hour on 2026-03-08, a day of 23 hours.
        set_zone(Zone::new(
            "America/New_York",
            vec![
                (at("2025-11-02T06:00:00Z"), -18_000),
                (at("2026-03-08T07:00:00Z"), -14_400),
            ],
        ));
        let (start, end) = ("2026-03-08T05:00:00Z", "2026-03-09T04:00:00Z");
        assert_eq!(format_bucket_label(start, 86_400), "08 mar");
        assert_eq!(format_bucket_tooltip(start, end, 86_400), "2026-03-08");
        // A day cut elsewhere gives both real ends.
        assert_eq!(
            format_bucket_tooltip("2026-03-08T06:00:00Z", end, 86_400),
            "2026-03-08 01:00 – 2026-03-09 00:00"
        );
        // Without an end the nominal width is all there is.
        assert_eq!(
            format_bucket_tooltip("2026-03-08T06:00:00Z", "", 86_400),
            "2026-03-08 01:00 – 2026-03-09 02:00"
        );
        // The last bucket of the whole range may hold fewer days than the rest.
        assert_eq!(format_bucket_tooltip(start, end, 2 * 86_400), "2026-03-08");
        set_zone(None);
    }

    #[test]
    fn calendar_days_are_not_shifted_by_the_zone() {
        set_zone(Zone::new("X", vec![(at("2000-01-01T00:00:00Z"), -43_200)]));
        assert_eq!(format_calendar_day("2026-12-01"), "01 dic 2026");
        assert_eq!(format_calendar_day("pronto"), "pronto");
        assert_eq!(format_calendar_day(""), "");
        set_zone(None);
    }

    #[test]
    fn wall_clock_inputs_round_trip_in_fixed_and_dst_zones() {
        let hn = tegucigalpa();
        assert_eq!(
            zone_input_to_rfc3339("2026-05-01T10:00", &hn).as_deref(),
            Some("2026-05-01T16:00:00Z")
        );
        assert_eq!(
            zone_rfc3339_to_input("2026-05-01T16:00:00Z", &hn).as_deref(),
            Some("2026-05-01T10:00")
        );
        assert_eq!(
            zone_input_to_rfc3339("2026-05-01T10:00:30", &hn).as_deref(),
            Some("2026-05-01T16:00:30Z")
        );
        // New York skips 02:00-03:00 on 8 March 2026 and repeats
        // 01:00-02:00 on 1 November 2026.
        let ny = new_york();
        assert_eq!(
            zone_input_to_rfc3339("2026-03-08T01:30", &ny).as_deref(),
            Some("2026-03-08T06:30:00Z")
        );
        assert_eq!(
            zone_input_to_rfc3339("2026-03-08T03:30", &ny).as_deref(),
            Some("2026-03-08T07:30:00Z")
        );
        assert_eq!(
            zone_input_to_rfc3339("2026-03-08T02:30", &ny).as_deref(),
            Some("2026-03-08T07:30:00Z")
        );
        assert_eq!(
            zone_input_to_rfc3339("2026-11-01T01:30", &ny).as_deref(),
            Some("2026-11-01T05:30:00Z")
        );
        assert_eq!(
            zone_input_to_rfc3339("2026-11-01T02:30", &ny).as_deref(),
            Some("2026-11-01T07:30:00Z")
        );
        assert_eq!(
            zone_rfc3339_to_input("2026-03-08T06:30:00Z", &ny).as_deref(),
            Some("2026-03-08T01:30")
        );
        assert_eq!(zone_input_to_rfc3339("", &hn), None);
        assert_eq!(zone_input_to_rfc3339("junk", &hn), None);
        assert_eq!(zone_rfc3339_to_input("junk", &hn), None);
    }

    #[test]
    fn current_zone_input_helpers_follow_the_platform_zone_or_utc() {
        set_zone(None);
        assert_eq!(
            local_input_to_rfc3339("2026-05-01T10:00").as_deref(),
            Some("2026-05-01T10:00:00Z")
        );
        assert_eq!(
            rfc3339_to_local_input("2026-05-01T10:00:00Z").as_deref(),
            Some("2026-05-01T10:00")
        );
        set_zone(Some(tegucigalpa()));
        assert_eq!(
            local_input_to_rfc3339("2026-05-01T10:00").as_deref(),
            Some("2026-05-01T16:00:00Z")
        );
        assert_eq!(
            rfc3339_to_local_input("2026-05-01T16:00:00Z").as_deref(),
            Some("2026-05-01T10:00")
        );
        assert_eq!(local_input_to_rfc3339("nope"), None);
        set_zone(None);
    }
}
