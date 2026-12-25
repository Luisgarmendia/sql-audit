pub static ES: &[(&str, &str)] = &[
    (
        "certificates.warning",
        "El agente dejará de poder enviar eventos hasta que prepares un instalador nuevo para esta instancia.",
    ),
    ("certificates.reason_label", "Motivo *"),
    ("certificates.reason_required", "El motivo es obligatorio"),
    (
        "certificates.reason_too_long",
        "El motivo debe tener como máximo 200 caracteres",
    ),
    ("certificates.instance_not_found", "La instancia no existe"),
    ("certificates.invalid_date", "fecha no válida"),
    (
        "certificates.invalid_response",
        "Respuesta de certificados no válida del plano de control: {err}",
    ),
    ("certificates.kind_client", "cliente"),
    ("certificates.kind_server", "servidor"),
    ("certificates.expired", "vencido"),
    ("certificates.expires_one_day", "vence en 1 día"),
    ("certificates.expires_days", "vence en {days} días"),
    ("certificates.revoked", "revocado"),
    ("certificates.revoked_with_time", "revocado · {time}"),
    ("certificates.reason_suffix", " · motivo: {reason}"),
    ("certificates.instance_not_revoked", "Instancia no revocada"),
    ("certificates.instance_revoked", "Instancia revocada"),
];

pub static EN: &[(&str, &str)] = &[
    (
        "certificates.warning",
        "The agent will not be able to send events until you prepare a new installer for this instance.",
    ),
    ("certificates.reason_label", "Reason *"),
    ("certificates.reason_required", "Reason is required"),
    (
        "certificates.reason_too_long",
        "Reason must be at most 200 characters",
    ),
    ("certificates.instance_not_found", "The instance does not exist"),
    ("certificates.invalid_date", "invalid date"),
    (
        "certificates.invalid_response",
        "Invalid certificates response from the control plane: {err}",
    ),
    ("certificates.kind_client", "client"),
    ("certificates.kind_server", "server"),
    ("certificates.expired", "expired"),
    ("certificates.expires_one_day", "expires in 1 day"),
    ("certificates.expires_days", "expires in {days} days"),
    ("certificates.revoked", "revoked"),
    ("certificates.revoked_with_time", "revoked · {time}"),
    ("certificates.reason_suffix", " · reason: {reason}"),
    ("certificates.instance_not_revoked", "Instance not revoked"),
    ("certificates.instance_revoked", "Instance revoked"),
];
