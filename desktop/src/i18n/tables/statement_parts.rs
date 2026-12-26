pub static ES: &[(&str, &str)] = &[
    (
        "statement_parts.missing",
        "Faltan partes de esta sentencia ({parts}): el texto no está completo.",
    ),
    (
        "statement_parts.missing_end",
        "Puede que falte el final de esta sentencia: el texto podría no estar completo.",
    ),
    ("statement_parts.missing_also_end", "También puede faltar el final."),
    (
        "statement_parts.incomplete_summary",
        "Sentencia incompleta: {parts} partes",
    ),
];

pub static EN: &[(&str, &str)] = &[
    (
        "statement_parts.missing",
        "Parts of this statement are missing ({parts}): the text is not complete.",
    ),
    (
        "statement_parts.missing_end",
        "The end of this statement may be missing: the text may not be complete.",
    ),
    ("statement_parts.missing_also_end", "The end may be missing too."),
    (
        "statement_parts.incomplete_summary",
        "Incomplete statement: {parts} parts",
    ),
];
