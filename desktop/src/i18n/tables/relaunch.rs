pub static ES: &[(&str, &str)] = &[
    ("relaunch.old_pid_invalid", "el PID anterior debe ser mayor que 0"),
    (
        "relaunch.desktop_exe_missing",
        "falta la ruta del ejecutable del escritorio",
    ),
    (
        "relaunch.started_timestamp_invalid",
        "la marca de tiempo debe ser mayor que 0",
    ),
    (
        "relaunch.helper_args_usage",
        "{flag} requiere 3 argumentos: <pid> <exe> <ms>",
    ),
    ("relaunch.invalid_pid", "PID inválido: {value}"),
    ("relaunch.invalid_timestamp", "marca de tiempo inválida: {value}"),
    (
        "relaunch.current_exe_no_folder",
        "el ejecutable actual no tiene carpeta: {path}",
    ),
    ("relaunch.spawn_failed", "no se pudo iniciar {helper}: {error}"),
    (
        "relaunch.current_exe_unknown",
        "no se pudo determinar el ejecutable actual",
    ),
    (
        "relaunch.desktop_exe_not_found",
        "no se encontró el ejecutable del escritorio: {path}",
    ),
    ("relaunch.open_failed", "no se pudo abrir {path}: {error}"),
];

pub static EN: &[(&str, &str)] = &[
    (
        "relaunch.old_pid_invalid",
        "the previous PID must be greater than 0",
    ),
    (
        "relaunch.desktop_exe_missing",
        "the desktop executable path is missing",
    ),
    (
        "relaunch.started_timestamp_invalid",
        "the timestamp must be greater than 0",
    ),
    (
        "relaunch.helper_args_usage",
        "{flag} requires 3 arguments: <pid> <exe> <ms>",
    ),
    ("relaunch.invalid_pid", "Invalid PID: {value}"),
    ("relaunch.invalid_timestamp", "Invalid timestamp: {value}"),
    (
        "relaunch.current_exe_no_folder",
        "the current executable has no folder: {path}",
    ),
    ("relaunch.spawn_failed", "could not start {helper}: {error}"),
    (
        "relaunch.current_exe_unknown",
        "could not determine the current executable",
    ),
    (
        "relaunch.desktop_exe_not_found",
        "the desktop executable was not found: {path}",
    ),
    ("relaunch.open_failed", "could not open {path}: {error}"),
];
