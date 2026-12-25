pub static ES: &[(&str, &str)] = &[
    (
        "health_detail.outdated_script",
        "Informativo · El script de auditoría está desactualizado: los cambios de contraseña y desbloqueos de cuentas todavía no se auditan. Vuelva a generar el script server-spec y ejecútelo en ese SQL Server.",
    ),
    ("health_detail.covered_one", "cubierta"),
    ("health_detail.covered_many", "cubiertas"),
    (
        "health_detail.coverage_summary",
        "Tablas seguidas: {covered} {noun} por especificación · {uncovered} sin cubrir",
    ),
    (
        "health_detail.row_covered",
        "cubierta por especificación",
    ),
    (
        "health_detail.row_uncovered",
        "sin cubrir por especificación",
    ),
];

pub static EN: &[(&str, &str)] = &[
    (
        "health_detail.outdated_script",
        "Informational · The audit script is outdated: password changes and account unlocks are not audited yet. Regenerate the server-spec script and run it on that SQL Server.",
    ),
    ("health_detail.covered_one", "covered"),
    ("health_detail.covered_many", "covered"),
    (
        "health_detail.coverage_summary",
        "Followed tables: {covered} {noun} by specification · {uncovered} uncovered",
    ),
    (
        "health_detail.row_covered",
        "covered by specification",
    ),
    (
        "health_detail.row_uncovered",
        "not covered by specification",
    ),
];
