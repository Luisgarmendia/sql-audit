pub static ES: &[(&str, &str)] = &[
    (
        "backup.warning",
        "Sin esta contraseña la copia no se puede restaurar. No la guardamos en ningún lado.",
    ),
    (
        "backup.short_message",
        "La contraseña debe tener al menos 12 caracteres",
    ),
    ("backup.mismatch_message", "Las contraseñas no coinciden"),
    ("backup.field_passphrase", "Contraseña"),
    ("backup.field_confirm", "Confirmar"),
];

pub static EN: &[(&str, &str)] = &[
    (
        "backup.warning",
        "Without this passphrase the backup cannot be restored. We never store it anywhere.",
    ),
    (
        "backup.short_message",
        "The passphrase must be at least 12 characters long",
    ),
    ("backup.mismatch_message", "The passphrases do not match"),
    ("backup.field_passphrase", "Passphrase"),
    ("backup.field_confirm", "Confirm"),
];
