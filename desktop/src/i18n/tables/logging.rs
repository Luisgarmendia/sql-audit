pub static ES: &[(&str, &str)] = &[
    ("logging.log_file", "archivo de log: {path}"),
    ("logging.unknown_user", "desconocido"),
    ("logging.open_folder", "Abrir carpeta de logs"),
    ("logging.open_file", "Abrir el log"),
    ("logging.create_dir_failed", "no se pudo crear {path}: {err}"),
    ("logging.panic_no_message", "panic sin mensaje"),
    ("logging.panic_unknown_location", "ubicación desconocida"),
    ("logging.panic_line", "panic: {message} en {location}"),
];

pub static EN: &[(&str, &str)] = &[
    ("logging.log_file", "log file: {path}"),
    ("logging.unknown_user", "unknown"),
    ("logging.open_folder", "Open logs folder"),
    ("logging.open_file", "Open log file"),
    ("logging.create_dir_failed", "could not create {path}: {err}"),
    ("logging.panic_no_message", "panic without message"),
    ("logging.panic_unknown_location", "unknown location"),
    ("logging.panic_line", "panic: {message} at {location}"),
];
