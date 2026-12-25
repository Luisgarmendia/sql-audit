pub static ES: &[(&str, &str)] = &[
    ("main.window_title", "SQL Audit — Plano de control"),
    (
        "main.startup_log",
        "inicio: versión={version} usuario={user} datos={data} api={api}",
    ),
    (
        "main.ca_load_failed",
        "no se pudo cargar la CA {path}: {error}",
    ),
];

pub static EN: &[(&str, &str)] = &[
    ("main.window_title", "SQL Audit — Control Plane"),
    (
        "main.startup_log",
        "start: version={version} user={user} data={data} api={api}",
    ),
    (
        "main.ca_load_failed",
        "could not load the CA {path}: {error}",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn lookup(table: &'static [(&'static str, &'static str)], key: &str) -> Option<&'static str> {
        table.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
    }

    #[test]
    fn startup_and_ca_errors_keep_spanish_and_translate_to_english() {
        assert_eq!(
            lookup(ES, "main.window_title"),
            Some("SQL Audit — Plano de control")
        );
        assert_eq!(
            lookup(EN, "main.window_title"),
            Some("SQL Audit — Control Plane")
        );
        assert_eq!(
            lookup(ES, "main.startup_log"),
            Some("inicio: versión={version} usuario={user} datos={data} api={api}")
        );
        assert_eq!(
            lookup(EN, "main.startup_log"),
            Some("start: version={version} user={user} data={data} api={api}")
        );
        assert_eq!(
            lookup(ES, "main.ca_load_failed"),
            Some("no se pudo cargar la CA {path}: {error}")
        );
        assert_eq!(
            lookup(EN, "main.ca_load_failed"),
            Some("could not load the CA {path}: {error}")
        );
    }
}
