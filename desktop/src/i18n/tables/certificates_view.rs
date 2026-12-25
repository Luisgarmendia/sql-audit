pub static ES: &[(&str, &str)] = &[
    (
        "certificates_view.select_instance",
        "Selecciona una instancia o agente",
    ),
    ("certificates_view.revoked_notice", "Certificados revocados"),
    (
        "certificates_view.reason_placeholder",
        "motivo de la revocación",
    ),
    ("certificates_view.revoke_title", "REVOCAR AGENTE"),
    ("certificates_view.instance_subtitle", "instancia {instance}"),
    (
        "certificates_view.revoke_hints",
        "Enter confirma · Esc cancela",
    ),
    ("certificates_view.reason_label", "Motivo *"),
    ("certificates_view.revoking", "Revocando…"),
    (
        "certificates_view.confirm_revoke",
        "Confirmar revocación (Enter)",
    ),
    ("certificates_view.cancel", "Cancelar (Esc)"),
    ("certificates_view.title", "CERTIFICADOS"),
    ("certificates_view.close_hint", "Esc cerrar"),
    ("certificates_view.back", "← Volver (Esc)"),
    ("certificates_view.loading", "Cargando certificados…"),
    (
        "certificates_view.refresh_error",
        "Error al actualizar — mostrando los últimos datos: {error}",
    ),
    (
        "certificates_view.empty_title",
        "Sin certificados registrados",
    ),
    (
        "certificates_view.empty_body",
        "La CA todavía no ha emitido certificados para esta instancia.",
    ),
    ("certificates_view.issued_at", "emitido: {date}"),
    ("certificates_view.expires_at", "vence: {date}"),
];

pub static EN: &[(&str, &str)] = &[
    (
        "certificates_view.select_instance",
        "Select an instance or agent",
    ),
    ("certificates_view.revoked_notice", "Certificates revoked"),
    (
        "certificates_view.reason_placeholder",
        "revocation reason",
    ),
    ("certificates_view.revoke_title", "REVOKE AGENT"),
    ("certificates_view.instance_subtitle", "instance {instance}"),
    ("certificates_view.revoke_hints", "Enter confirms · Esc cancels"),
    ("certificates_view.reason_label", "Reason *"),
    ("certificates_view.revoking", "Revoking…"),
    (
        "certificates_view.confirm_revoke",
        "Confirm revocation (Enter)",
    ),
    ("certificates_view.cancel", "Cancel (Esc)"),
    ("certificates_view.title", "CERTIFICATES"),
    ("certificates_view.close_hint", "Esc close"),
    ("certificates_view.back", "← Back (Esc)"),
    ("certificates_view.loading", "Loading certificates…"),
    (
        "certificates_view.refresh_error",
        "Refresh error — showing the last data: {error}",
    ),
    ("certificates_view.empty_title", "No certificates registered"),
    (
        "certificates_view.empty_body",
        "The CA has not issued any certificates for this instance yet.",
    ),
    ("certificates_view.issued_at", "issued: {date}"),
    ("certificates_view.expires_at", "expires: {date}"),
];
