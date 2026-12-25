pub static ES: &[(&str, &str)] = &[
    ("auth.viewer_hint", "Requiere rol Administrador"),
    ("auth.session_expired", "Sesión vencida"),
    ("auth.invalid_credentials", "Usuario o contraseña incorrectos"),
    (
        "auth.not_in_group",
        "El usuario no pertenece a un grupo autorizado",
    ),
    (
        "auth.not_configured",
        "El inicio de sesión con directorio no está configurado: usa el token de administrador",
    ),
    (
        "auth.locked_out",
        "Demasiados intentos fallidos: espera unos minutos antes de volver a intentarlo",
    ),
    ("auth.username_required", "Escribe el usuario"),
    ("auth.password_required", "Escribe la contraseña"),
    (
        "auth.bind_password_required",
        "Al cambiar la URL o el DN de enlace hay que volver a escribir la contraseña de enlace",
    ),
    (
        "auth.token_not_found",
        "No se encontró el token de administrador",
    ),
    (
        "auth.token_rejected",
        "El token de administrador no es válido",
    ),
    ("auth.role_admin", "Administrador"),
    ("auth.role_viewer", "Lector"),
    ("auth.method_ldap", "Directorio (LDAP)"),
    ("auth.method_admin_token", "Token de administrador"),
    ("auth.admin_display_name", "Administrador"),
    (
        "auth.expiry_invalid",
        "Fecha de vencimiento no válida ({raw}): {err}",
    ),
    (
        "auth.login_response_invalid",
        "Respuesta de inicio de sesión no válida: {err}",
    ),
    (
        "auth.login_response_no_token",
        "Respuesta de inicio de sesión sin token",
    ),
    ("auth.me_response_invalid", "Respuesta de sesión no válida: {err}"),
    (
        "auth.dir_unavailable",
        "El directorio no está disponible: revisa la conexión con el servidor de directorio",
    ),
    (
        "auth.dir_not_configured",
        "El directorio no está configurado: guarda la URL y el DN base antes de probar",
    ),
    (
        "auth.username_password_required",
        "Escribe el usuario y la contraseña",
    ),
    (
        "auth.dir_storage_unavailable",
        "El servidor no puede guardar la configuración del directorio (almacenamiento no disponible)",
    ),
    (
        "auth.url_must_be_ldaps",
        "La URL debe ser ldaps://host[:puerto], o ldap://host[:puerto] con StartTLS",
    ),
    (
        "auth.plain_ldap",
        "ldap:// sin StartTLS se rechaza (las contraseñas viajarían en claro): usa ldaps:// o activa StartTLS",
    ),
    (
        "auth.user_filter_username",
        "El filtro de usuario debe contener {username}",
    ),
    (
        "auth.ca_pem_required",
        "La CA debe contener un certificado en formato PEM",
    ),
    (
        "auth.session_hours_invalid",
        "Las horas de sesión deben ser un número entero entre 1 y 720",
    ),
    (
        "auth.base_dn_required",
        "El DN base es obligatorio para habilitar el directorio",
    ),
    (
        "auth.groups_required",
        "Indica al menos un grupo (administradores o lectores) para habilitar el directorio",
    ),
    (
        "auth.invalid_json_body",
        "Petición no válida: JSON incorrecto o campo desconocido",
    ),
    ("auth.request_too_large", "La petición es demasiado grande"),
    (
        "auth.locked_out_wait",
        "Demasiados intentos fallidos: espera {wait} antes de volver a intentarlo",
    ),
    (
        "auth.directory_test_failed",
        "Falló la prueba del directorio: {detail}",
    ),
    ("auth.field_username", "Usuario"),
    ("auth.field_password", "Contraseña"),
];

pub static EN: &[(&str, &str)] = &[
    ("auth.viewer_hint", "Requires the Administrator role"),
    ("auth.session_expired", "Session expired"),
    ("auth.invalid_credentials", "Invalid username or password"),
    (
        "auth.not_in_group",
        "The user does not belong to an authorized group",
    ),
    (
        "auth.not_configured",
        "Directory login is not configured: use the administrator token",
    ),
    (
        "auth.locked_out",
        "Too many failed attempts: wait a few minutes before trying again",
    ),
    ("auth.username_required", "Enter the username"),
    ("auth.password_required", "Enter the password"),
    (
        "auth.bind_password_required",
        "After changing the URL or bind DN you must re-enter the bind password",
    ),
    ("auth.token_not_found", "Administrator token not found"),
    ("auth.token_rejected", "The administrator token is not valid"),
    ("auth.role_admin", "Administrator"),
    ("auth.role_viewer", "Viewer"),
    ("auth.method_ldap", "Directory (LDAP)"),
    ("auth.method_admin_token", "Administrator token"),
    ("auth.admin_display_name", "Administrator"),
    (
        "auth.expiry_invalid",
        "Invalid expiration date ({raw}): {err}",
    ),
    (
        "auth.login_response_invalid",
        "Invalid login response: {err}",
    ),
    (
        "auth.login_response_no_token",
        "Login response without a token",
    ),
    ("auth.me_response_invalid", "Invalid session response: {err}"),
    (
        "auth.dir_unavailable",
        "The directory is unavailable: check the connection to the directory server",
    ),
    (
        "auth.dir_not_configured",
        "The directory is not configured: save the URL and base DN before testing",
    ),
    (
        "auth.username_password_required",
        "Enter the username and password",
    ),
    (
        "auth.dir_storage_unavailable",
        "The server cannot save the directory settings (storage unavailable)",
    ),
    (
        "auth.url_must_be_ldaps",
        "The URL must be ldaps://host[:port], or ldap://host[:port] with StartTLS",
    ),
    (
        "auth.plain_ldap",
        "Plain ldap:// without StartTLS is rejected (passwords would travel in clear): use ldaps:// or enable StartTLS",
    ),
    (
        "auth.user_filter_username",
        "The user filter must contain {username}",
    ),
    (
        "auth.ca_pem_required",
        "The CA must contain a PEM-format certificate",
    ),
    (
        "auth.session_hours_invalid",
        "Session hours must be an integer between 1 and 720",
    ),
    (
        "auth.base_dn_required",
        "The base DN is required to enable the directory",
    ),
    (
        "auth.groups_required",
        "Specify at least one group (administrators or viewers) to enable the directory",
    ),
    (
        "auth.invalid_json_body",
        "Invalid request: malformed JSON or unknown field",
    ),
    ("auth.request_too_large", "The request is too large"),
    (
        "auth.locked_out_wait",
        "Too many failed attempts: wait {wait} before trying again",
    ),
    (
        "auth.directory_test_failed",
        "Directory test failed: {detail}",
    ),
    ("auth.field_username", "Username"),
    ("auth.field_password", "Password"),
];
