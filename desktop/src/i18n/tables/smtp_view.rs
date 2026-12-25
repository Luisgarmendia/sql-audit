pub static ES: &[(&str, &str)] = &[
    (
        "smtp_view.not_loaded",
        "La configuración SMTP aún no está cargada · r reintenta",
    ),
    ("smtp_view.loading_hint", "actualizando…"),
    (
        "smtp_view.subtitle",
        "servidor de correo de las notificaciones de alarmas",
    ),
    (
        "smtp_view.load_failed",
        "No se pudo cargar la configuración SMTP: {error} · r reintenta",
    ),
    ("smtp_view.loading", "Cargando configuración SMTP…"),
    ("smtp_view.status_label", "Estado"),
    (
        "smtp_view.refresh_error",
        "Error al actualizar — mostrando los últimos datos: {error}",
    ),
    ("smtp_view.password_configured", "(configurada)"),
    ("smtp_view.saving", "Guardando…"),
    ("smtp_view.save", "Guardar"),
    ("smtp_view.sending", "Enviando…"),
    ("smtp_view.send_test", "Probar envío"),
];

pub static EN: &[(&str, &str)] = &[
    (
        "smtp_view.not_loaded",
        "SMTP settings are not loaded yet · r retries",
    ),
    ("smtp_view.loading_hint", "refreshing…"),
    (
        "smtp_view.subtitle",
        "mail server for alarm notifications",
    ),
    (
        "smtp_view.load_failed",
        "Could not load SMTP settings: {error} · r retries",
    ),
    ("smtp_view.loading", "Loading SMTP settings…"),
    ("smtp_view.status_label", "Status"),
    (
        "smtp_view.refresh_error",
        "Refresh error — showing the last data: {error}",
    ),
    ("smtp_view.password_configured", "(configured)"),
    ("smtp_view.saving", "Saving…"),
    ("smtp_view.save", "Save"),
    ("smtp_view.sending", "Sending…"),
    ("smtp_view.send_test", "Send test"),
];
