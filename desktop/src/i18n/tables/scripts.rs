pub static ES: &[(&str, &str)] = &[
    ("scripts.invalid_response", "Respuesta de scripts no válida: {err}"),
    (
        "scripts.warning_rollback",
        "La reversión desactiva la auditoría y sus especificaciones: la auditoría se detiene hasta que vuelvas a ejecutar los scripts de configuración.",
    ),
    (
        "scripts.warning_password_marker",
        "Sustituye el marcador de contraseña {marker} por una contraseña segura antes de ejecutar el script.",
    ),
];

pub static EN: &[(&str, &str)] = &[
    ("scripts.invalid_response", "Invalid scripts response: {err}"),
    (
        "scripts.warning_rollback",
        "The rollback disables auditing and its specifications: auditing stays stopped until you run the configuration scripts again.",
    ),
    (
        "scripts.warning_password_marker",
        "Replace the password marker {marker} with a strong password before running the script.",
    ),
];
