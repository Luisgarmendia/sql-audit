pub static ES: &[(&str, &str)] = &[
    ("smtp.section_title", "Correo (SMTP)"),
    (
        "smtp.note",
        "Las reglas con canal Email requieren SMTP configurado. La contraseña se guarda cifrada y no se muestra.",
    ),
    (
        "smtp.password_placeholder",
        "dejar vacío para mantener la actual",
    ),
    ("smtp.host_placeholder", "vacío = SMTP deshabilitado"),
    ("smtp.field_server", "Servidor"),
    ("smtp.field_port", "Puerto"),
    ("smtp.field_user", "Usuario"),
    ("smtp.field_password", "Contraseña"),
    ("smtp.field_from", "Remitente"),
    ("smtp.field_tls", "Seguridad (TLS)"),
    ("smtp.field_to", "Para"),
    ("smtp.status_configured", "configurado"),
    ("smtp.status_unconfigured", "sin configurar"),
    (
        "smtp.port_invalid",
        "El puerto debe ser un número entre 1 y 65535",
    ),
    (
        "smtp.tls_invalid",
        "La seguridad debe ser starttls, tls o none",
    ),
    (
        "smtp.host_required",
        "El servidor es obligatorio para habilitar el correo (déjalo vacío solo para deshabilitar SMTP)",
    ),
    (
        "smtp.recipient_required",
        "Indica el correo al que enviar la prueba",
    ),
    (
        "smtp.recipient_invalid",
        "El destinatario debe ser un correo válido (usuario@dominio)",
    ),
    (
        "smtp.unsaved_test",
        "Guarda los cambios antes de probar el envío",
    ),
    (
        "smtp.unconfigured_test",
        "Configura y guarda un servidor SMTP antes de probar el envío",
    ),
    (
        "smtp.invalid_response",
        "Respuesta de configuración SMTP no válida: {err}",
    ),
    (
        "smtp.invalid_test_response",
        "Respuesta de prueba SMTP no válida: {detail}",
    ),
    ("smtp.missing_ok", "falta \"ok\": true"),
    ("smtp.saved", "Configuración SMTP guardada"),
    ("smtp.disabled", "SMTP deshabilitado"),
    ("smtp.test_sent", "Correo de prueba enviado"),
];

pub static EN: &[(&str, &str)] = &[
    ("smtp.section_title", "Email (SMTP)"),
    (
        "smtp.note",
        "Rules with an Email channel require SMTP to be configured. The password is stored encrypted and never shown.",
    ),
    (
        "smtp.password_placeholder",
        "leave empty to keep the current one",
    ),
    ("smtp.host_placeholder", "empty = SMTP disabled"),
    ("smtp.field_server", "Server"),
    ("smtp.field_port", "Port"),
    ("smtp.field_user", "User"),
    ("smtp.field_password", "Password"),
    ("smtp.field_from", "Sender"),
    ("smtp.field_tls", "Security (TLS)"),
    ("smtp.field_to", "To"),
    ("smtp.status_configured", "configured"),
    ("smtp.status_unconfigured", "not configured"),
    (
        "smtp.port_invalid",
        "Port must be a number between 1 and 65535",
    ),
    ("smtp.tls_invalid", "Security must be starttls, tls or none"),
    (
        "smtp.host_required",
        "Server is required to enable mail (leave it empty only to disable SMTP)",
    ),
    (
        "smtp.recipient_required",
        "Enter the address to send the test to",
    ),
    (
        "smtp.recipient_invalid",
        "The recipient must be a valid address (user@domain)",
    ),
    (
        "smtp.unsaved_test",
        "Save the changes before testing the send",
    ),
    (
        "smtp.unconfigured_test",
        "Configure and save an SMTP server before testing the send",
    ),
    (
        "smtp.invalid_response",
        "Invalid SMTP settings response: {err}",
    ),
    (
        "smtp.invalid_test_response",
        "Invalid SMTP test response: {detail}",
    ),
    ("smtp.missing_ok", "missing \"ok\": true"),
    ("smtp.saved", "SMTP settings saved"),
    ("smtp.disabled", "SMTP disabled"),
    ("smtp.test_sent", "Test email sent"),
];
