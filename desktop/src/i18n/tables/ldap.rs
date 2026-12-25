pub static ES: &[(&str, &str)] = &[
    ("ldap.section_title", "Directorio (LDAP)"),
    (
        "ldap.note",
        "Inicio de sesión de usuarios con Active Directory / LDAP. La contraseña de la cuenta se guarda cifrada y no se muestra. Enter guarda (en un grupo busca o comprueba el DN; en Opciones avanzadas abre/cierra; en «CA» inserta una línea; Ctrl+Enter guarda). Tab avanza, Esc descarta.",
    ),
    (
        "ldap.skip_verify_warning",
        "¡Peligro! Omitir la verificación del certificado permite que cualquiera en la red suplante al servidor de directorio y capture las contraseñas.",
    ),
    (
        "ldap.password_placeholder",
        "dejar vacío para mantener la actual",
    ),
    (
        "ldap.url_required",
        "El dominio o servidor es obligatorio para habilitar el directorio",
    ),
    (
        "ldap.server_format",
        "Escribe solo el nombre del servidor (por ejemplo dc01.example.local), sin ldap:// ni rutas",
    ),
    (
        "ldap.group_query_short",
        "Escribe al menos 2 letras del nombre del grupo para buscarlo",
    ),
    (
        "ldap.group_query_long",
        "Escribe como máximo 128 caracteres para buscar el grupo",
    ),
    (
        "ldap.group_needs_save",
        "Guarda el servidor y la cuenta de servicio para buscar grupos; también puedes escribir el DN completo",
    ),
    (
        "ldap.group_not_found",
        "No se encontró ese grupo en el directorio: revisa el DN",
    ),
    ("ldap.group_found", "El grupo existe en el directorio"),
    (
        "ldap.plain_ldap",
        "ldap:// sin StartTLS se rechaza (las contraseñas viajarían en claro): usa ldaps:// o activa StartTLS",
    ),
    (
        "ldap.hours_invalid",
        "Las horas de sesión deben ser un número entero entre 1 y 720",
    ),
    ("ldap.field_server", "Servidor (controlador de dominio)"),
    (
        "ldap.server_help",
        "Usá el nombre que figura en el certificado del controlador de dominio, no solo el dominio.",
    ),
    (
        "ldap.saved_disabled",
        "Guardado sin habilitar: elegí al menos un grupo y volvé a guardar para habilitar el directorio.",
    ),
    (
        "ldap.password_changed",
        "Cambiaste el servidor o la cuenta: volvé a escribir la contraseña de la cuenta de servicio.",
    ),
    (
        "ldap.unsaved_test",
        "Hay cambios sin guardar: pulsa Guardar (Ctrl+Enter) y luego Probar; la prueba usa la configuración guardada",
    ),
    (
        "ldap.unconfigured_test",
        "Configura y guarda el servidor antes de probar",
    ),
    ("ldap.security_ldaps", "LDAPS (recomendado)"),
    (
        "ldap.err_not_configured",
        "El directorio no está configurado: guarda el servidor, la cuenta de servicio y el DN base antes de probar",
    ),
    (
        "ldap.err_credentials_required",
        "Escribe el usuario y la contraseña de prueba",
    ),
    (
        "ldap.err_ambiguous_user",
        "El filtro de usuario encontró varias cuentas: revísalo en Avanzado",
    ),
    (
        "ldap.err_not_in_group",
        "El usuario existe, pero no pertenece al grupo de administradores ni al de lectores",
    ),
    (
        "ldap.err_unreachable",
        "No se pudo conectar con el servidor de directorio: revisa el nombre, el puerto y el firewall",
    ),
    (
        "ldap.err_tls",
        "Falló la conexión segura con el directorio: revisa el certificado (CA en Avanzado) o prueba con otro modo de seguridad",
    ),
    (
        "ldap.err_bind_failed",
        "El directorio rechazó la cuenta de servicio: revisa su usuario y contraseña",
    ),
    (
        "ldap.err_directory_error",
        "El directorio devolvió un error: revisa el DN base y el filtro de usuario en Avanzado",
    ),
    (
        "ldap.err_unavailable",
        "El directorio no está disponible en este momento: reintenta en unos segundos",
    ),
    (
        "ldap.cert_message",
        "El certificado es para {host}, no para {server}",
    ),
    ("ldap.status_enabled", "habilitado"),
    ("ldap.status_configured_disabled", "configurado, deshabilitado"),
    ("ldap.status_unconfigured", "sin configurar"),
    ("ldap.test_user_line", "{name} · rol {role}"),
    (
        "ldap.invalid_test_response",
        "Respuesta de prueba del directorio no válida: {detail}",
    ),
    ("ldap.missing_user", "falta \"user\""),
    ("ldap.missing_ok", "falta \"ok\": true"),
    (
        "ldap.placeholder_adv_url",
        "solo si el servidor no encaja arriba, p. ej. ldaps://dc:636",
    ),
    (
        "ldap.placeholder_ca_pem",
        "opcional · certificado(s) CA en formato PEM",
    ),
    ("ldap.placeholder_test_user", "usuario de prueba"),
    ("ldap.placeholder_test_password", "contraseña"),
    (
        "ldap.placeholder_bind_user",
        "svc-audit · DOMINIO\\svc-audit · svc-audit@dominio · o un DN",
    ),
    (
        "ldap.placeholder_group",
        "escribe parte del nombre y pulsa Enter para buscar",
    ),
    ("ldap.field_enabled", "Habilitado"),
    ("ldap.field_security", "Seguridad"),
    ("ldap.field_base_dn", "DN base"),
    ("ldap.field_bind_user", "Usuario de servicio"),
    ("ldap.field_bind_password", "Contraseña de la cuenta"),
    ("ldap.field_admin_group", "Grupo administradores"),
    ("ldap.field_viewer_group", "Grupo lectores"),
    ("ldap.field_advanced", "Opciones avanzadas"),
    ("ldap.field_adv_url", "URL completa"),
    ("ldap.field_user_filter", "Filtro de usuario"),
    ("ldap.field_ca_pem", "CA (PEM)"),
    ("ldap.field_skip_verify", "Omitir verificación TLS"),
    ("ldap.field_session_hours", "Horas de sesión"),
    ("ldap.field_test_user", "Usuario de prueba"),
    ("ldap.field_test_password", "Contraseña de prueba"),
    ("ldap.value_yes", "sí"),
    ("ldap.value_no", "no"),
    (
        "ldap.invalid_groups_response",
        "Respuesta de búsqueda de grupos no válida: {err}",
    ),
    (
        "ldap.invalid_settings_response",
        "Respuesta de configuración del directorio no válida: {err}",
    ),
    (
        "ldap.no_groups_found",
        "No hay grupos con ese nombre en el directorio",
    ),
    ("ldap.saved", "Configuración del directorio guardada"),
    ("ldap.test_ok", "Inicio de sesión correcto: {user}"),
];

pub static EN: &[(&str, &str)] = &[
    ("ldap.section_title", "Directory (LDAP)"),
    (
        "ldap.note",
        "Sign-in of users with Active Directory / LDAP. The account password is stored encrypted and never shown. Enter saves (in a group it searches or checks the DN; in Advanced options it opens/closes; in \"CA\" it inserts a line; Ctrl+Enter saves). Tab moves forward, Esc discards.",
    ),
    (
        "ldap.skip_verify_warning",
        "Warning! Skipping certificate verification lets anyone on the network impersonate the directory server and capture passwords.",
    ),
    (
        "ldap.password_placeholder",
        "leave empty to keep the current one",
    ),
    (
        "ldap.url_required",
        "Domain or server is required to enable the directory",
    ),
    (
        "ldap.server_format",
        "Enter only the server name (for example dc01.example.local), without ldap:// or paths",
    ),
    (
        "ldap.group_query_short",
        "Type at least 2 letters of the group name to search for it",
    ),
    (
        "ldap.group_query_long",
        "Type at most 128 characters to search for the group",
    ),
    (
        "ldap.group_needs_save",
        "Save the server and service account to search groups; you can also type the full DN",
    ),
    (
        "ldap.group_not_found",
        "That group was not found in the directory: check the DN",
    ),
    ("ldap.group_found", "The group exists in the directory"),
    (
        "ldap.plain_ldap",
        "ldap:// without StartTLS is rejected (passwords would travel in clear): use ldaps:// or enable StartTLS",
    ),
    (
        "ldap.hours_invalid",
        "Session hours must be a whole number between 1 and 720",
    ),
    ("ldap.field_server", "Server (domain controller)"),
    (
        "ldap.server_help",
        "Use the name that appears on the domain controller's certificate, not just the domain.",
    ),
    (
        "ldap.saved_disabled",
        "Saved without enabling: choose at least one group and save again to enable the directory.",
    ),
    (
        "ldap.password_changed",
        "You changed the server or account: type the service account password again.",
    ),
    (
        "ldap.unsaved_test",
        "There are unsaved changes: press Save (Ctrl+Enter) and then Test; the test uses the saved settings",
    ),
    (
        "ldap.unconfigured_test",
        "Configure and save the server before testing",
    ),
    ("ldap.security_ldaps", "LDAPS (recommended)"),
    (
        "ldap.err_not_configured",
        "The directory is not configured: save the server, service account and base DN before testing",
    ),
    (
        "ldap.err_credentials_required",
        "Enter the test user and password",
    ),
    (
        "ldap.err_ambiguous_user",
        "The user filter matched several accounts: review it in Advanced",
    ),
    (
        "ldap.err_not_in_group",
        "The user exists but is not in the administrators or readers group",
    ),
    (
        "ldap.err_unreachable",
        "Could not connect to the directory server: check the name, port and firewall",
    ),
    (
        "ldap.err_tls",
        "The secure connection to the directory failed: check the certificate (CA in Advanced) or try another security mode",
    ),
    (
        "ldap.err_bind_failed",
        "The directory rejected the service account: check its user and password",
    ),
    (
        "ldap.err_directory_error",
        "The directory returned an error: check the base DN and user filter in Advanced",
    ),
    (
        "ldap.err_unavailable",
        "The directory is not available right now: retry in a few seconds",
    ),
    (
        "ldap.cert_message",
        "The certificate is for {host}, not for {server}",
    ),
    ("ldap.status_enabled", "enabled"),
    ("ldap.status_configured_disabled", "configured, disabled"),
    ("ldap.status_unconfigured", "not configured"),
    ("ldap.test_user_line", "{name} · role {role}"),
    (
        "ldap.invalid_test_response",
        "Invalid directory test response: {detail}",
    ),
    ("ldap.missing_user", "missing \"user\""),
    ("ldap.missing_ok", "missing \"ok\": true"),
    (
        "ldap.placeholder_adv_url",
        "only if the server does not fit above, e.g. ldaps://dc:636",
    ),
    (
        "ldap.placeholder_ca_pem",
        "optional · CA certificate(s) in PEM format",
    ),
    ("ldap.placeholder_test_user", "test user"),
    ("ldap.placeholder_test_password", "password"),
    (
        "ldap.placeholder_bind_user",
        "svc-audit · DOMAIN\\svc-audit · svc-audit@domain · or a DN",
    ),
    (
        "ldap.placeholder_group",
        "type part of the name and press Enter to search",
    ),
    ("ldap.field_enabled", "Enabled"),
    ("ldap.field_security", "Security"),
    ("ldap.field_base_dn", "Base DN"),
    ("ldap.field_bind_user", "Service user"),
    ("ldap.field_bind_password", "Account password"),
    ("ldap.field_admin_group", "Administrators group"),
    ("ldap.field_viewer_group", "Readers group"),
    ("ldap.field_advanced", "Advanced options"),
    ("ldap.field_adv_url", "Full URL"),
    ("ldap.field_user_filter", "User filter"),
    ("ldap.field_ca_pem", "CA (PEM)"),
    ("ldap.field_skip_verify", "Skip TLS verification"),
    ("ldap.field_session_hours", "Session hours"),
    ("ldap.field_test_user", "Test user"),
    ("ldap.field_test_password", "Test password"),
    ("ldap.value_yes", "yes"),
    ("ldap.value_no", "no"),
    (
        "ldap.invalid_groups_response",
        "Invalid group search response: {err}",
    ),
    (
        "ldap.invalid_settings_response",
        "Invalid directory settings response: {err}",
    ),
    (
        "ldap.no_groups_found",
        "There are no groups with that name in the directory",
    ),
    ("ldap.saved", "Directory settings saved"),
    ("ldap.test_ok", "Sign-in successful: {user}"),
];
