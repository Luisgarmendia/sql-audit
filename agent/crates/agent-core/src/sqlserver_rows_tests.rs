//! Reading audit rows that hold what a user typed: nothing in one row may stop the
//! rows after it.

use super::*;
use crate::sqlserver_map::normalize;
use crate::sqlserver_paging::{settle, Page};
use chrono::NaiveDate;
use tiberius::error::Error;
use tiberius::ColumnData;

/// Every column of an audit row that carries text.
const TEXT_COLUMNS: &[&str] = &[
    "action_id",
    "class_type",
    "server_principal_name",
    "database_name",
    "schema_name",
    "object_name",
    "client_ip",
    "application_name",
    "statement",
    "additional_information",
    "file_name",
    "session_server_principal_name",
    "database_principal_name",
    "target_server_principal_name",
    "target_database_principal_name",
    "host_name",
    "connection_id",
];

/// UTF-16LE bytes, as `CAST(.. AS varbinary(max))` of an nvarchar returns them.
fn wide(units: &[u16]) -> ColumnData<'static> {
    ColumnData::Binary(Some(
        units
            .iter()
            .flat_map(|u| u.to_le_bytes())
            .collect::<Vec<u8>>()
            .into(),
    ))
}

fn text(s: &str) -> ColumnData<'static> {
    wide(&s.encode_utf16().collect::<Vec<_>>())
}

fn event_time() -> ColumnData<'static> {
    // 2024-03-01 01:02:03 as datetime2(7).
    let days = NaiveDate::from_ymd_opt(2024, 3, 1)
        .unwrap()
        .signed_duration_since(NaiveDate::from_ymd_opt(1, 1, 1).unwrap())
        .num_days();
    ColumnData::DateTime2(Some(tiberius::time::DateTime2::new(
        tiberius::time::Date::new(u32::try_from(days).unwrap()),
        tiberius::time::Time::new(3723 * 10_000_000, 7),
    )))
}

fn cells(offset: i64) -> Vec<(&'static str, ColumnData<'static>)> {
    vec![
        ("event_time", event_time()),
        ("action_id", text("SL  ")),
        ("class_type", text("U ")),
        ("succeeded", ColumnData::Bit(Some(true))),
        ("session_id", ColumnData::I32(Some(57))),
        ("server_principal_name", text("sa")),
        ("statement", text("SELECT 1")),
        ("file_name", text("f.sqlaudit")),
        ("audit_file_offset", ColumnData::I64(Some(offset))),
        ("sequence_number", ColumnData::I64(Some(1))),
    ]
}

fn set(
    row: &mut Vec<(&'static str, ColumnData<'static>)>,
    name: &'static str,
    data: ColumnData<'static>,
) {
    row.retain(|(n, _)| *n != name);
    row.push((name, data));
}

fn read(row: &[(&'static str, ColumnData<'static>)]) -> AuditRow {
    read_row(|name| row.iter().find(|(n, _)| *n == name).map(|(_, d)| d))
}

#[test]
fn no_text_column_is_read_as_text() {
    let all = AuditColumns::from_names(EXTRA_COLUMNS.iter().map(|c| c.name));
    let poll = select_list(&all, None);
    for name in TEXT_COLUMNS {
        assert!(
            poll.contains(&format!(") AS {name}")) && !poll.contains("varbinary(max)"),
            "{name}: {poll}"
        );
    }
    let blocks = blocks_sql(&Cursor::default(), true, "p").0;
    for sql in [newest_sql(FILES_ALL), blocks, NEWEST_FILE.to_string()] {
        assert!(sql.contains("AS varbinary(1040)) AS file_name"), "{sql}");
    }
}

#[test]
fn half_a_surrogate_pair_in_any_text_column_is_replaced_not_rejected() {
    for name in TEXT_COLUMNS {
        for lone in [0xD83D_u16, 0xDE00] {
            let mut row = cells(1);
            set(
                &mut row,
                name,
                wide(&[u16::from(b'a'), lone, u16::from(b'b')]),
            );
            let read = read(&row);
            assert!(read.unreadable.is_empty(), "{name}: {:?}", read.unreadable);
            let raw = normalize(&read, "i", 1).raw;
            assert!(
                raw.contains('\u{FFFD}') || *name == "application_name",
                "{name}: {raw}"
            );
            if *name == "application_name" {
                assert_eq!(read.application_name.as_deref(), Some("a\u{FFFD}b"));
            }
        }
    }
}

#[test]
fn a_surrogate_pair_cut_between_two_parts_is_recorded_on_both() {
    // The emoji straddles the record boundary: unit 3999 ends one record and
    // unit 4000 starts the next.
    let mut units: Vec<u16> = "a".repeat(3999).encode_utf16().collect();
    units.extend("\u{1F600}rest".encode_utf16());
    let (first, second) = units.split_at(4000);
    for (part, key, value) in [
        (first, "statement_tail_surrogate", "d83d"),
        (second, "statement_head_surrogate", "de00"),
    ] {
        let mut row = cells(1);
        set(&mut row, "statement", wide(part));
        let raw: serde_json::Value =
            serde_json::from_str(&normalize(&read(&row), "i", 1).raw).unwrap();
        assert_eq!(raw[key], value);
    }
    // A whole emoji ending the record (units 3998-3999) is left alone.
    let mut whole = "a".repeat(3998);
    whole.push('\u{1F600}');
    let mut row = cells(1);
    set(&mut row, "statement", text(&whole));
    let event = normalize(&read(&row), "i", 1);
    assert_eq!(event.statement.as_deref(), Some(whole.as_str()));
    assert!(!event.raw.contains("surrogate"));
}

#[test]
fn a_value_that_cannot_be_converted_marks_the_row_and_keeps_the_rest() {
    let mut row = cells(9);
    set(&mut row, "session_id", text("not a number"));
    set(&mut row, "statement", ColumnData::I32(Some(5)));
    let read = read(&row);
    assert_eq!(read.unreadable, ["session_id", "statement"]);
    let event = normalize(&read, "i", 3);
    let raw: serde_json::Value = serde_json::from_str(&event.raw).unwrap();
    assert_eq!(
        raw["unreadable"],
        serde_json::json!(["session_id", "statement"])
    );
    assert_eq!(raw["audit_file_offset"], 9);
    assert_eq!(event.principal, "sa");
    assert_eq!(event.action, "SELECT");
    assert_eq!(
        event.statement.as_deref(),
        Some("[unreadable audit record: session_id, statement]")
    );
}

#[test]
fn an_unreadable_row_is_never_filtered_out_nor_moves_the_cursor_back() {
    let good = read(&cells(1));
    let mut broken = cells(2);
    set(&mut broken, "action_id", ColumnData::I32(Some(1)));
    let mut timeless = cells(3);
    set(&mut timeless, "event_time", ColumnData::DateTime2(None));
    let rows = [good, read(&broken), read(&timeless)];
    let page = Page {
        rows: rows.to_vec(),
        newest: Vec::new(),
        full: true,
    };
    let (next, events) = settle(&Cursor::default(), &page, "i", &[Category::Dml]);
    assert_eq!(events.len(), 3);
    assert_eq!(events[1].action, "UNREADABLE_RECORD");
    // Without its own time it takes the previous one and does not move the scan.
    assert_eq!(events[2].occurred_at, events[1].occurred_at);
    assert_eq!(next.last.unwrap().offset, 2);
}

#[test]
fn only_decoding_errors_can_ever_blame_a_row() {
    for bad in [
        Error::Utf16,
        Error::Utf8,
        Error::Conversion("x".into()),
        Error::Encoding("x".into()),
        Error::Protocol("x".into()),
    ] {
        assert!(is_decode_error(&bad), "{bad}");
    }
    for infrastructure in [
        Error::Io {
            kind: std::io::ErrorKind::ConnectionReset,
            message: "reset".into(),
        },
        Error::Tls("handshake".into()),
    ] {
        assert!(!is_decode_error(&infrastructure), "{infrastructure}");
    }
}
