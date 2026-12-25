use agent_core::pb::{BaselineBatch, BaselineItem};
use agent_core::{
    batch_baseline, database_items, database_principal_items, login_items, permission_items,
    role_items, server_config_items, BaselineError, BaselineGroup, ConfigRow, DatabasePrincipalRow,
    DatabaseRow, LoginRow, PermissionRow, RoleMemberRow, BASELINE_BATCH_ITEMS, BASELINE_MAX_ITEMS,
    BASELINE_MAX_KEY_BYTES, BASELINE_MAX_VALUE_BYTES,
};
use prost::Message;

fn item(key: &str, value: &str) -> BaselineItem {
    BaselineItem {
        key: key.into(),
        value: value.into(),
    }
}

fn group(section: &str, database_name: &str, items: Vec<BaselineItem>) -> BaselineGroup {
    BaselineGroup {
        section: section.into(),
        database_name: database_name.into(),
        items,
    }
}

#[test]
fn server_config_items_use_name_key_and_compact_json() {
    let items = server_config_items(&[
        ConfigRow {
            name: "xp_cmdshell".into(),
            value: Some(0),
            value_in_use: Some(0),
            is_dynamic: true,
            is_advanced: true,
        },
        ConfigRow {
            name: "unknown".into(),
            value: None,
            value_in_use: None,
            is_dynamic: false,
            is_advanced: false,
        },
    ])
    .unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].key, "xp_cmdshell");
    assert_eq!(
        items[0].value,
        r#"{"value":0,"value_in_use":0,"is_dynamic":true,"is_advanced":true}"#
    );
    assert_eq!(items[1].key, "unknown");
    assert_eq!(
        items[1].value,
        r#"{"value":null,"value_in_use":null,"is_dynamic":false,"is_advanced":false}"#
    );
}

#[test]
fn permission_items_keep_identity_stable_across_state_and_grantor_changes() {
    let base = PermissionRow {
        grantee: "app".into(),
        class: "SERVER_PRINCIPAL".into(),
        permission: "IMPERSONATE".into(),
        state: "GRANT".into(),
        grantor: Some("sa".into()),
        major_id: 5,
        minor_id: 0,
        schema: None,
        object: None,
        column: None,
    };
    let changed = PermissionRow {
        state: "DENY".into(),
        grantor: None,
        ..base.clone()
    };
    let items = permission_items(&[base, changed]).unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(
        items[0].key,
        r#"["app","SERVER_PRINCIPAL","IMPERSONATE",5,0]"#
    );
    assert_eq!(items[1].key, items[0].key);
    assert_eq!(
        items[0].value,
        r#"{"grantee":"app","class":"SERVER_PRINCIPAL","permission":"IMPERSONATE","state":"GRANT","grantor":"sa"}"#
    );
    assert_eq!(
        items[1].value,
        r#"{"grantee":"app","class":"SERVER_PRINCIPAL","permission":"IMPERSONATE","state":"DENY","grantor":null}"#
    );
}

#[test]
fn object_permissions_include_schema_and_object_with_unchanged_key() {
    let items = permission_items(&[PermissionRow {
        grantee: "app".into(),
        class: "OBJECT_OR_COLUMN".into(),
        permission: "SELECT".into(),
        state: "GRANT".into(),
        grantor: Some("dbo".into()),
        major_id: 123,
        minor_id: 0,
        schema: Some("dbo".into()),
        object: Some("T".into()),
        column: None,
    }])
    .unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].key, r#"["app","OBJECT_OR_COLUMN","SELECT",123,0]"#);
    assert_eq!(
        items[0].value,
        r#"{"grantee":"app","class":"OBJECT_OR_COLUMN","permission":"SELECT","state":"GRANT","grantor":"dbo","schema":"dbo","object":"T"}"#
    );
}

#[test]
fn column_permissions_include_column_only_when_minor_id_is_positive() {
    let items = permission_items(&[
        PermissionRow {
            grantee: "app".into(),
            class: "OBJECT_OR_COLUMN".into(),
            permission: "SELECT".into(),
            state: "GRANT".into(),
            grantor: Some("dbo".into()),
            major_id: 123,
            minor_id: 2,
            schema: Some("dbo".into()),
            object: Some("T".into()),
            column: Some("Amount".into()),
        },
        PermissionRow {
            grantee: "app".into(),
            class: "OBJECT_OR_COLUMN".into(),
            permission: "UPDATE".into(),
            state: "DENY".into(),
            grantor: Some("dbo".into()),
            major_id: 123,
            minor_id: 0,
            schema: Some("dbo".into()),
            object: Some("T".into()),
            column: Some("Ignored".into()),
        },
    ])
    .unwrap();
    assert_eq!(
        items[0].value,
        r#"{"grantee":"app","class":"OBJECT_OR_COLUMN","permission":"SELECT","state":"GRANT","grantor":"dbo","schema":"dbo","object":"T","column":"Amount"}"#
    );
    assert_eq!(
        items[1].value,
        r#"{"grantee":"app","class":"OBJECT_OR_COLUMN","permission":"UPDATE","state":"DENY","grantor":"dbo","schema":"dbo","object":"T"}"#
    );
}

#[test]
fn missing_object_omits_schema_object_and_column_fields() {
    let items = permission_items(&[PermissionRow {
        grantee: "app".into(),
        class: "OBJECT_OR_COLUMN".into(),
        permission: "SELECT".into(),
        state: "GRANT".into(),
        grantor: Some("dbo".into()),
        major_id: 999,
        minor_id: 0,
        schema: None,
        object: None,
        column: None,
    }])
    .unwrap();
    assert_eq!(items[0].key, r#"["app","OBJECT_OR_COLUMN","SELECT",999,0]"#);
    assert_eq!(
        items[0].value,
        r#"{"grantee":"app","class":"OBJECT_OR_COLUMN","permission":"SELECT","state":"GRANT","grantor":"dbo"}"#
    );
}

#[test]
fn role_members_use_role_and_member_tuple_keys() {
    let items = role_items(&[RoleMemberRow {
        role: "sysadmin".into(),
        member: "app".into(),
    }])
    .unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].key, r#"["sysadmin","app"]"#);
    assert_eq!(items[0].value, r#"{"role":"sysadmin","member":"app"}"#);
}

#[test]
fn logins_use_name_key_and_documented_fields() {
    let items = login_items(&[LoginRow {
        name: "app".into(),
        login_type: "SQL_LOGIN".into(),
        disabled: true,
        default_database: "master".into(),
    }])
    .unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].key, "app");
    assert_eq!(
        items[0].value,
        r#"{"name":"app","type":"SQL_LOGIN","disabled":true,"default_database":"master"}"#
    );
}

#[test]
fn databases_use_name_key_and_include_options() {
    let items = database_items(&[DatabaseRow {
        name: "TestDb".into(),
        state: "ONLINE".into(),
        trustworthy: true,
        db_chaining: false,
        auto_close: false,
        recovery: "FULL".into(),
        owner: "sa".into(),
        read_only: false,
    }])
    .unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].key, "TestDb");
    assert_eq!(
        items[0].value,
        r#"{"name":"TestDb","state":"ONLINE","trustworthy":true,"db_chaining":false,"auto_close":false,"recovery":"FULL","owner":"sa","read_only":false}"#
    );
}

#[test]
fn database_principals_use_name_key_and_documented_fields() {
    let items = database_principal_items(&[DatabasePrincipalRow {
        name: "dbo".into(),
        principal_type: "SQL_USER".into(),
        default_schema: "dbo".into(),
        owner: String::new(),
        is_fixed_role: true,
    }])
    .unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].key, "dbo");
    assert_eq!(
        items[0].value,
        r#"{"name":"dbo","type":"SQL_USER","default_schema":"dbo","owner":"","is_fixed_role":true}"#
    );
}

#[test]
fn batches_keep_group_order_and_mark_only_the_final_batch_complete() {
    let groups = vec![
        group("server_config", "", vec![item("a", "1"), item("b", "2")]),
        group("server_roles", "", Vec::new()),
        group("databases", "", vec![item("d", "1")]),
        group(
            "db_permissions",
            "alpha",
            (0..=BASELINE_BATCH_ITEMS)
                .map(|i| item(&format!("k{i:04}"), "{}"))
                .collect(),
        ),
        group("db_roles", "alpha", vec![item("r", "1")]),
    ];
    let batches = batch_baseline("inst-1", &groups).unwrap();
    assert_eq!(
        batches
            .iter()
            .map(|b| (b.section.as_str(), b.database_name.as_str()))
            .collect::<Vec<_>>(),
        [
            ("server_config", ""),
            ("databases", ""),
            ("db_permissions", "alpha"),
            ("db_permissions", "alpha"),
            ("db_roles", "alpha"),
        ]
    );
    assert_eq!(
        batches.iter().map(|b| b.items.len()).collect::<Vec<_>>(),
        [2, 1, BASELINE_BATCH_ITEMS, 1, 1]
    );
    assert_eq!(
        batches.iter().map(|b| b.complete).collect::<Vec<_>>(),
        [false, false, false, false, true]
    );
    assert!(batches.iter().all(|b| b.instance_id == "inst-1"));

    let flattened: Vec<BaselineItem> = batches
        .iter()
        .flat_map(|b| b.items.iter().cloned())
        .collect();
    let expected: Vec<BaselineItem> = groups
        .iter()
        .flat_map(|g| g.items.iter().cloned())
        .collect();
    assert_eq!(flattened, expected);
    for batch in &batches {
        let decoded = BaselineBatch::decode(batch.encode_to_vec().as_slice()).unwrap();
        assert_eq!(&decoded, batch);
        assert!(decoded.items.len() <= BASELINE_BATCH_ITEMS);
    }
}

#[test]
fn exact_multiple_has_no_extra_empty_batch_and_empty_snapshot_completes() {
    let exact = batch_baseline(
        "inst-1",
        &[group(
            "db_roles",
            "db",
            (0..2 * BASELINE_BATCH_ITEMS)
                .map(|i| item(&format!("k{i}"), "{}"))
                .collect(),
        )],
    )
    .unwrap();
    assert_eq!(exact.len(), 2);
    assert_eq!(
        exact.iter().map(|b| b.items.len()).collect::<Vec<_>>(),
        [BASELINE_BATCH_ITEMS, BASELINE_BATCH_ITEMS]
    );
    assert_eq!(
        exact.iter().map(|b| b.complete).collect::<Vec<_>>(),
        [false, true]
    );

    let empty = batch_baseline("inst-1", &[group("server_config", "", Vec::new())]).unwrap();
    assert_eq!(empty.len(), 1);
    assert_eq!(empty[0].section, "server_config");
    assert!(empty[0].items.is_empty());
    assert!(empty[0].complete);
    assert_eq!(BASELINE_BATCH_ITEMS, 500);
    assert_eq!(BASELINE_MAX_ITEMS, 50_000);
    assert_eq!(BASELINE_MAX_KEY_BYTES, 256);
    assert_eq!(BASELINE_MAX_VALUE_BYTES, 1_000);
}

#[test]
fn caps_reject_too_many_items_and_oversized_key_or_value() {
    let many: Vec<BaselineItem> = (0..=BASELINE_MAX_ITEMS)
        .map(|i| BaselineItem {
            key: format!("k{i}"),
            value: "{}".into(),
        })
        .collect();
    let error = batch_baseline("inst-1", &[group("logins", "", many)]).unwrap_err();
    assert!(
        matches!(error, BaselineError::TooManyItems { count, max } if count == BASELINE_MAX_ITEMS + 1 && max == BASELINE_MAX_ITEMS),
        "unexpected error: {error}"
    );

    let max_items: Vec<BaselineItem> = (0..BASELINE_MAX_ITEMS)
        .map(|i| BaselineItem {
            key: format!("k{i}"),
            value: "{}".into(),
        })
        .collect();
    assert!(batch_baseline("inst-1", &[group("logins", "", max_items)]).is_ok());

    let key_ok = "k".repeat(BASELINE_MAX_KEY_BYTES);
    let value_ok = "v".repeat(BASELINE_MAX_VALUE_BYTES);
    assert!(batch_baseline(
        "inst-1",
        &[group(
            "logins",
            "",
            vec![BaselineItem {
                key: key_ok,
                value: value_ok,
            }]
        )]
    )
    .is_ok());

    let key_long = "k".repeat(BASELINE_MAX_KEY_BYTES + 1);
    let error = batch_baseline(
        "inst-1",
        &[group(
            "logins",
            "",
            vec![BaselineItem {
                key: key_long,
                value: "{}".into(),
            }],
        )],
    )
    .unwrap_err();
    assert!(
        matches!(error, BaselineError::KeyTooLong { len, max, .. } if len == BASELINE_MAX_KEY_BYTES + 1 && max == BASELINE_MAX_KEY_BYTES),
        "unexpected error: {error}"
    );

    let value_long = "v".repeat(BASELINE_MAX_VALUE_BYTES + 1);
    let error = batch_baseline(
        "inst-1",
        &[group(
            "logins",
            "",
            vec![BaselineItem {
                key: "k".into(),
                value: value_long,
            }],
        )],
    )
    .unwrap_err();
    assert!(
        matches!(error, BaselineError::ValueTooLong { len, max, .. } if len == BASELINE_MAX_VALUE_BYTES + 1 && max == BASELINE_MAX_VALUE_BYTES),
        "unexpected error: {error}"
    );
}
