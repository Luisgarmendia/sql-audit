pub static ES: &[(&str, &str)] = &[
    ("titlebar.minimize", "Minimizar"),
    ("titlebar.restore", "Restaurar"),
    ("titlebar.maximize", "Maximizar"),
    ("titlebar.close", "Cerrar"),
];

pub static EN: &[(&str, &str)] = &[
    ("titlebar.minimize", "Minimize"),
    ("titlebar.restore", "Restore"),
    ("titlebar.maximize", "Maximize"),
    ("titlebar.close", "Close"),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn lookup(table: &'static [(&'static str, &'static str)], key: &str) -> Option<&'static str> {
        table.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
    }

    #[test]
    fn tooltips_keep_spanish_and_translate_to_english() {
        for (key, es, en) in [
            ("titlebar.minimize", "Minimizar", "Minimize"),
            ("titlebar.restore", "Restaurar", "Restore"),
            ("titlebar.maximize", "Maximizar", "Maximize"),
            ("titlebar.close", "Cerrar", "Close"),
        ] {
            assert_eq!(lookup(ES, key), Some(es), "ES {key}");
            assert_eq!(lookup(EN, key), Some(en), "EN {key}");
        }
    }
}
