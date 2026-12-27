pub static ES: &[(&str, &str)] = &[
    ("api.range_all", "Todo el tiempo"),
    ("api.range_last_15m", "Últimos 15 minutos"),
    ("api.range_last_1h", "Última hora"),
    ("api.range_last_24h", "Últimas 24 horas"),
    ("api.range_last_7d", "Últimos 7 días"),
    ("api.range_all_short", "Todo"),
    ("api.preview_window_1h", "la última hora"),
    ("api.preview_window_24h", "las últimas 24 h"),
    ("api.preview_window_7d", "los últimos 7 días"),
    ("api.preview_window_30d", "los últimos 30 días"),
    ("api.preview_window_all", "todo el tiempo"),
    (
        "api.health_exclusions_degraded",
        "reglas de exclusión reducidas; se reintentará aplicar el conjunto completo",
    ),
    (
        "api.health_coverage_at_risk",
        "cobertura de auditoría en riesgo: el agente va retrasado",
    ),
    (
        "api.health_coverage_exceeded",
        "cobertura de auditoría superada: el agente puede estar perdiendo eventos",
    ),
    ("api.control_plane_version", "plano de control {version}"),
    (
        "api.control_plane_version_unknown",
        "versión del plano de control desconocida",
    ),
    (
        "api.update_available_with_version",
        "actualización disponible → {version}",
    ),
    ("api.update_available", "actualización disponible"),
    ("api.last_apply_failed", "última instalación falló"),
    (
        "api.last_apply_failed_reason",
        "última instalación falló: {reason}",
    ),
    (
        "api.sidebar_update_available",
        "Actualización disponible → {version}",
    ),
    ("api.checked_never", "sin comprobar todavía"),
    ("api.checked_raw", "comprobado {checked}"),
    ("api.checked_at", "comprobado {relative} · {exact}"),
    (
        "api.installer_forbidden",
        "No tienes permiso para descargar el instalador (requiere rol Administrador)",
    ),
    (
        "api.installer_not_offered",
        "El plano de control no ofrece el instalador de actualización",
    ),
    (
        "api.installer_upstream",
        "No se pudo obtener el instalador del servidor de actualizaciones",
    ),
    (
        "api.log_installer_error",
        "instalador de actualización: {message}",
    ),
    (
        "api.log_installer_info",
        "instalador de actualización: HTTP {status} · {bytes} bytes",
    ),
    (
        "api.invalid_response_base",
        "Respuesta no válida del plano de control en {base}: {err}",
    ),
    ("api.any_event", "cualquier evento"),
    ("api.summary_instance", "instancia={value}"),
    ("api.summary_database", "bd={value}"),
    ("api.summary_success", "éxito"),
    ("api.summary_failed", "fallido"),
    ("api.and_separator", " y "),
    (
        "api.filter_negation_help",
        "Una negación solo coincide si el campo existe",
    ),
    ("api.filter_key_object", "objeto"),
    ("api.filter_key_application", "aplicación"),
    ("api.filter_key_principal", "principal"),
    ("api.filter_key_action", "acción"),
    ("api.filter_key_category", "categoría"),
    ("api.filter_key_database", "base de datos"),
    ("api.filter_key_instance", "instancia"),
    ("api.filter_key_client_host", "host cliente"),
    ("api.filter_key_statement", "sentencia"),
    ("api.operator_none", "sin filtro"),
    ("api.operator_eq", "igual"),
    ("api.operator_contains", "contiene"),
    ("api.operator_prefix", "empieza con"),
    ("api.operator_suffix", "termina con"),
    ("api.operator_not_equal", "distinto"),
    ("api.operator_not_contains", "no contiene"),
    ("api.operator_not_prefix", "no empieza con"),
    ("api.operator_not_suffix", "no termina con"),
    ("api.operator_in", "en lista"),
    ("api.operator_not_in", "no en lista"),
    ("api.operator_contains_any", "contiene alguno de"),
    (
        "api.filter_preserved_conflict",
        "El filtro «{label}» ya tiene una condición que este formulario no muestra; no se puede cambiar aquí",
    ),
    (
        "api.filter_condition_required",
        "El filtro «{label}» necesita al menos una condición",
    ),
    (
        "api.filter_max_conditions",
        "El filtro «{label}» admite como máximo {limit} condiciones",
    ),
    (
        "api.filter_duplicate_operator",
        "El filtro «{label}» repite el operador «{operator}»",
    ),
    ("api.filter_value_required", "El filtro «{label}» necesita un valor"),
    (
        "api.filter_list_required",
        "El filtro «{label}» necesita al menos un valor en la lista",
    ),
    (
        "api.filter_max_values",
        "El filtro «{label}» admite como máximo {limit} valores",
    ),
    (
        "api.invalid_event_detail",
        "Respuesta de detalle de evento no válida: {err}",
    ),
    (
        "api.invalid_incident_detail",
        "Respuesta de detalle de incidencia no válida: {err}",
    ),
    (
        "api.invalid_incident_breakdown",
        "Respuesta de desglose de incidencia no válida: {err}",
    ),
    (
        "api.invalid_incident_events",
        "Respuesta de eventos relacionados no válida: {err}",
    ),
    ("api.note_empty", "La nota no puede estar vacía"),
    (
        "api.note_too_long",
        "La nota no puede superar {limit} caracteres",
    ),
    ("api.incident_status_active", "abiertas + reconocidas"),
    ("api.incident_status_open", "abiertas"),
    ("api.incident_status_ack", "reconocidas"),
    ("api.incident_status_resolved", "resueltas"),
    ("api.incident_status_all", "todas"),
    ("api.window_24h", "últimas 24 h"),
    ("api.window_7d", "últimos 7 d"),
    ("api.window_30d", "últimos 30 d"),
    ("api.window_all", "todo el tiempo"),
    ("api.delta_no_previous", "→ sin comparación"),
    ("api.delta_no_base", "→ sin base"),
    (
        "api.ca_file_load_failed",
        "no se pudo cargar el certificado CA {path}: {err}",
    ),
    ("api.api_base_empty", "La URL del servidor no puede estar vacía"),
    (
        "api.api_base_invalid",
        "URL del servidor no válida: {url} (usa http:// o https://)",
    ),
    (
        "api.api_base_http_remote",
        "No se permite http:// sin cifrar para el host remoto {host}; usa https:// o una dirección local (127.0.0.1, ::1, localhost)",
    ),
    (
        "api.server_config_write_failed",
        "no se pudo escribir la configuración del servidor {path}: {err}",
    ),
    (
        "api.server_config_create_dir_failed",
        "no se pudo crear la carpeta de configuración {path}: {err}",
    ),
    (
        "api.server_config_remove_ca_failed",
        "no se pudo eliminar el certificado CA importado {path}: {err}",
    ),
    (
        "api.probe_http_status",
        "el servidor {base} respondió HTTP {status} al probar la conexión",
    ),
    ("api.invalid_pem", "PEM no válido: {err}"),
    ("api.no_pem_certs", "no se encontraron certificados PEM"),
    (
        "api.no_valid_ca_certs",
        "no hay certificados CA válidos en el archivo PEM",
    ),
    ("api.invalid_tls_config", "configuración TLS no válida: {err}"),
    (
        "api.invalid_row_counts",
        "Respuesta de filas y duración no válida: {err}",
    ),
    (
        "api.invalid_timeline",
        "Respuesta de línea de tiempo no válida: {err}",
    ),
    (
        "api.unauthorized_message",
        "No autorizado — define SQLAUDIT_TOKEN o apunta --token-file a controld-data/admin.token",
    ),
    (
        "api.unreachable",
        "El plano de control no está accesible en {base} — en este host inicia el servicio: sc start SqlAuditPlatformControl",
    ),
    (
        "api.timeout",
        "El plano de control no respondió a tiempo en {base}",
    ),
    (
        "api.http_error",
        "El plano de control devolvió HTTP {code} para {path}",
    ),
    (
        "api.http_error_detail",
        "El plano de control devolvió HTTP {code} para {path}: {detail}",
    ),
    ("api.used_by_rule", "regla"),
    ("api.used_by_rule_named", "regla «{name}»"),
    ("api.used_by_health", "salud de la auditoría"),
    (
        "api.channel_in_use",
        "El canal está en uso por: {items}. Quítalo de ahí antes de eliminarlo.",
    ),
    (
        "api.invalid_response",
        "Respuesta no válida del plano de control: {err}",
    ),
    (
        "api.log_invalid_response",
        "API {method} {path} -> respuesta no válida: {error}",
    ),
    (
        "api.log_unauthorized",
        "API {method} {path} -> HTTP 401: no autorizado",
    ),
    (
        "api.log_http_error",
        "API {method} {path} -> HTTP {code}: {error}",
    ),
    (
        "api.log_offline",
        "API {method} {path} -> sin conexión: {error}",
    ),
    (
        "api.log_timeout",
        "API {method} {path} -> tiempo de espera agotado: {error}",
    ),
    (
        "api.log_http_status",
        "API {method} {path} -> HTTP {status}: {error}",
    ),
    (
        "api.read_response_failed",
        "Error al leer la respuesta de {path}: {err}",
    ),
    (
        "api.invalid_integrity_seals",
        "Respuesta de sellos de integridad no válida: {err}",
    ),
    (
        "api.invalid_integrity_seal_created",
        "Respuesta de sellado de integridad no válida: {err}",
    ),
    (
        "api.invalid_integrity_verify",
        "Respuesta de verificación de integridad no válida: {err}",
    ),
    (
        "api.invalid_integrity_reconciliation",
        "Respuesta de reconciliación de integridad no válida: {err}",
    ),
    (
        "api.invalid_instance_detail_base",
        "Respuesta de detalle de instancia no válida del plano de control en {base}: {err}",
    ),
    (
        "api.invalid_preview_base",
        "Respuesta de vista previa no válida del plano de control en {base}: {err}",
    ),
    ("api.identifier_empty", "El {label} no puede estar vacío"),
    (
        "api.identifier_too_long",
        "El {label} es demasiado largo (máximo {limit} bytes)",
    ),
    (
        "api.identifier_control",
        "El {label} contiene caracteres de control",
    ),
    ("api.identifier_bracket", "El {label} no puede contener ]"),
    ("api.identifier_label_database", "la base de datos"),
    ("api.identifier_label_schema", "el esquema"),
    ("api.identifier_label_procedure", "el nombre del procedimiento"),
    (
        "api.object_type_invalid",
        "El tipo de objeto debe ser table o procedure",
    ),
    (
        "api.label_too_long",
        "La etiqueta debe tener como máximo 64 caracteres",
    ),
    (
        "api.template_failed_login_burst",
        "Ráfaga de inicios de sesión fallidos",
    ),
    (
        "api.port_invalid",
        "El puerto debe ser un número entre 1 y 65535",
    ),
    (
        "api.sql_auth_invalid",
        "La autenticación SQL debe ser windows o sql",
    ),
    (
        "api.unknown_category",
        "Categoría desconocida \"{category}\"",
    ),
    ("api.name_required", "El nombre es obligatorio"),
    ("api.host_required", "El host es obligatorio"),
    (
        "api.group_by_required",
        "Agrupar por necesita al menos un campo",
    ),
    (
        "api.group_by_invalid_field",
        "El campo de agrupación \"{field}\" no está permitido",
    ),
    (
        "api.threshold_invalid",
        "El umbral debe ser un número entero >= 1",
    ),
    (
        "api.window_invalid",
        "La ventana (minutos) debe ser un número entero >= 1",
    ),
    (
        "api.window_too_large",
        "La ventana (minutos) es demasiado grande",
    ),
    (
        "api.silence_invalid",
        "El silencio (minutos) debe ser un número entero >= 0",
    ),
    (
        "api.rule_max_channels",
        "Una regla admite como máximo {limit} canales",
    ),
    (
        "api.create_folder_failed",
        "No se pudo crear la carpeta {path}: {err}",
    ),
    ("api.save_failed", "No se pudo guardar {path}: {err}"),
    (
        "api.invalid_timezone_response",
        "Respuesta no válida de la zona horaria",
    ),
    (
        "api.invalid_timezone_response_err",
        "Respuesta no válida de la zona horaria: {err}",
    ),
    (
        "api.retention_range",
        "Los días en caliente deben ser un número entero entre 0 y 3650 (0 = conservar todo)",
    ),
    (
        "api.invalid_retention_response",
        "Respuesta de retención no válida del plano de control en {base}: {err}",
    ),
    ("api.report_kind_principal", "Usuario"),
    ("api.report_kind_instance", "Instancia"),
    ("api.report_kind_risk", "Actividad para revisar"),
    ("api.report_kind_trends", "Tendencias"),
    (
        "api.invalid_tls_response",
        "Respuesta no válida del certificado TLS del portal: {err}",
    ),
    (
        "api.tls_error_invalid_certificate",
        "El certificado no es válido (PEM X.509)",
    ),
    ("api.tls_error_invalid_key", "La clave privada no es válida"),
    (
        "api.tls_error_mismatch",
        "El certificado y la clave privada no corresponden",
    ),
    ("api.tls_error_expired", "El certificado está vencido"),
    (
        "api.tls_error_not_yet_valid",
        "El certificado todavía no es válido",
    ),
    (
        "api.tls_error_host_mismatch",
        "El certificado no coincide con el host {host}",
    ),
    (
        "api.tls_error_not_managed",
        "El TLS del portal no lo gestiona controld",
    ),
    (
        "api.tls_cert_path_required",
        "Indica la ruta del archivo del certificado",
    ),
    (
        "api.tls_key_path_required",
        "Indica la ruta del archivo de la clave privada",
    ),
    ("api.tls_path_missing", "No se encontró el archivo {path}"),
    (
        "api.tls_path_unreadable",
        "No se pudo leer el archivo {path}: {err}",
    ),
    (
        "api.tls_path_too_large",
        "El archivo {path} supera el máximo de {limit}",
    ),
    (
        "api.tls_path_not_utf8",
        "El archivo {path} no es texto UTF-8 válido",
    ),
];

pub static EN: &[(&str, &str)] = &[
    ("api.range_all", "All time"),
    ("api.range_last_15m", "Last 15 minutes"),
    ("api.range_last_1h", "Last hour"),
    ("api.range_last_24h", "Last 24 hours"),
    ("api.range_last_7d", "Last 7 days"),
    ("api.range_all_short", "All"),
    ("api.preview_window_1h", "the last hour"),
    ("api.preview_window_24h", "the last 24 h"),
    ("api.preview_window_7d", "the last 7 days"),
    ("api.preview_window_30d", "the last 30 days"),
    ("api.preview_window_all", "all time"),
    (
        "api.health_exclusions_degraded",
        "reduced exclusion rules; the full set will be reapplied",
    ),
    (
        "api.health_coverage_at_risk",
        "audit coverage at risk: the agent is running behind",
    ),
    (
        "api.health_coverage_exceeded",
        "audit coverage exceeded: the agent may be losing events",
    ),
    ("api.control_plane_version", "control plane {version}"),
    (
        "api.control_plane_version_unknown",
        "unknown control plane version",
    ),
    (
        "api.update_available_with_version",
        "update available → {version}",
    ),
    ("api.update_available", "update available"),
    ("api.last_apply_failed", "last install failed"),
    (
        "api.last_apply_failed_reason",
        "last install failed: {reason}",
    ),
    (
        "api.sidebar_update_available",
        "Update available → {version}",
    ),
    ("api.checked_never", "not checked yet"),
    ("api.checked_raw", "checked {checked}"),
    ("api.checked_at", "checked {relative} · {exact}"),
    (
        "api.installer_forbidden",
        "You do not have permission to download the installer (Administrator role required)",
    ),
    (
        "api.installer_not_offered",
        "The control plane does not offer the update installer",
    ),
    (
        "api.installer_upstream",
        "Could not fetch the installer from the update server",
    ),
    ("api.log_installer_error", "update installer: {message}"),
    (
        "api.log_installer_info",
        "update installer: HTTP {status} · {bytes} bytes",
    ),
    (
        "api.invalid_response_base",
        "Invalid response from the control plane at {base}: {err}",
    ),
    ("api.any_event", "any event"),
    ("api.summary_instance", "instance={value}"),
    ("api.summary_database", "db={value}"),
    ("api.summary_success", "success"),
    ("api.summary_failed", "failed"),
    ("api.and_separator", " and "),
    (
        "api.filter_negation_help",
        "A negation only matches when the field exists",
    ),
    ("api.filter_key_object", "object"),
    ("api.filter_key_application", "application"),
    ("api.filter_key_principal", "principal"),
    ("api.filter_key_action", "action"),
    ("api.filter_key_category", "category"),
    ("api.filter_key_database", "database"),
    ("api.filter_key_instance", "instance"),
    ("api.filter_key_client_host", "client host"),
    ("api.filter_key_statement", "statement"),
    ("api.operator_none", "no filter"),
    ("api.operator_eq", "equals"),
    ("api.operator_contains", "contains"),
    ("api.operator_prefix", "starts with"),
    ("api.operator_suffix", "ends with"),
    ("api.operator_not_equal", "not equal"),
    ("api.operator_not_contains", "does not contain"),
    ("api.operator_not_prefix", "does not start with"),
    ("api.operator_not_suffix", "does not end with"),
    ("api.operator_in", "in list"),
    ("api.operator_not_in", "not in list"),
    ("api.operator_contains_any", "contains any of"),
    (
        "api.filter_preserved_conflict",
        "The filter \"{label}\" already has a condition this form does not show; it cannot be changed here",
    ),
    (
        "api.filter_condition_required",
        "The filter \"{label}\" needs at least one condition",
    ),
    (
        "api.filter_max_conditions",
        "The filter \"{label}\" accepts at most {limit} conditions",
    ),
    (
        "api.filter_duplicate_operator",
        "The filter \"{label}\" repeats the operator \"{operator}\"",
    ),
    (
        "api.filter_value_required",
        "The filter \"{label}\" needs a value",
    ),
    (
        "api.filter_list_required",
        "The filter \"{label}\" needs at least one value in the list",
    ),
    (
        "api.filter_max_values",
        "The filter \"{label}\" accepts at most {limit} values",
    ),
    (
        "api.invalid_event_detail",
        "Invalid event detail response: {err}",
    ),
    (
        "api.invalid_incident_detail",
        "Invalid incident detail response: {err}",
    ),
    (
        "api.invalid_incident_breakdown",
        "Invalid incident breakdown response: {err}",
    ),
    (
        "api.invalid_incident_events",
        "Invalid related events response: {err}",
    ),
    ("api.note_empty", "The note cannot be empty"),
    (
        "api.note_too_long",
        "The note cannot exceed {limit} characters",
    ),
    ("api.incident_status_active", "open + acknowledged"),
    ("api.incident_status_open", "open"),
    ("api.incident_status_ack", "acknowledged"),
    ("api.incident_status_resolved", "resolved"),
    ("api.incident_status_all", "all"),
    ("api.window_24h", "last 24 h"),
    ("api.window_7d", "last 7 d"),
    ("api.window_30d", "last 30 d"),
    ("api.window_all", "all time"),
    ("api.delta_no_previous", "→ no comparison"),
    ("api.delta_no_base", "→ no baseline"),
    (
        "api.ca_file_load_failed",
        "could not load the CA certificate {path}: {err}",
    ),
    ("api.api_base_empty", "Server URL cannot be empty"),
    (
        "api.api_base_invalid",
        "Invalid server URL: {url} (use http:// or https://)",
    ),
    (
        "api.api_base_http_remote",
        "Plaintext http:// is not allowed for remote host {host}; use https:// or a loopback address (127.0.0.1, ::1, localhost)",
    ),
    (
        "api.server_config_write_failed",
        "could not write server configuration {path}: {err}",
    ),
    (
        "api.server_config_create_dir_failed",
        "could not create configuration folder {path}: {err}",
    ),
    (
        "api.server_config_remove_ca_failed",
        "could not remove imported CA certificate {path}: {err}",
    ),
    (
        "api.probe_http_status",
        "server {base} answered HTTP {status} while probing the connection",
    ),
    ("api.invalid_pem", "Invalid PEM: {err}"),
    ("api.no_pem_certs", "no PEM certificates found"),
    (
        "api.no_valid_ca_certs",
        "no valid CA certificates in the PEM file",
    ),
    ("api.invalid_tls_config", "Invalid TLS configuration: {err}"),
    (
        "api.invalid_row_counts",
        "Invalid row-count and duration response: {err}",
    ),
    ("api.invalid_timeline", "Invalid timeline response: {err}"),
    (
        "api.unauthorized_message",
        "Unauthorized — set SQLAUDIT_TOKEN or point --token-file to controld-data/admin.token",
    ),
    (
        "api.unreachable",
        "The control plane is not reachable at {base} — on this host start the service: sc start SqlAuditPlatformControl",
    ),
    (
        "api.timeout",
        "The control plane did not respond in time at {base}",
    ),
    (
        "api.http_error",
        "The control plane returned HTTP {code} for {path}",
    ),
    (
        "api.http_error_detail",
        "The control plane returned HTTP {code} for {path}: {detail}",
    ),
    ("api.used_by_rule", "rule"),
    ("api.used_by_rule_named", "rule \"{name}\""),
    ("api.used_by_health", "audit health"),
    (
        "api.channel_in_use",
        "The channel is in use by: {items}. Remove it from there before deleting it.",
    ),
    (
        "api.invalid_response",
        "Invalid control plane response: {err}",
    ),
    (
        "api.log_invalid_response",
        "API {method} {path} -> invalid response: {error}",
    ),
    (
        "api.log_unauthorized",
        "API {method} {path} -> HTTP 401: unauthorized",
    ),
    (
        "api.log_http_error",
        "API {method} {path} -> HTTP {code}: {error}",
    ),
    (
        "api.log_offline",
        "API {method} {path} -> offline: {error}",
    ),
    (
        "api.log_timeout",
        "API {method} {path} -> timeout: {error}",
    ),
    (
        "api.log_http_status",
        "API {method} {path} -> HTTP {status}: {error}",
    ),
    (
        "api.read_response_failed",
        "Error reading the response for {path}: {err}",
    ),
    (
        "api.invalid_integrity_seals",
        "Invalid integrity seals response: {err}",
    ),
    (
        "api.invalid_integrity_seal_created",
        "Invalid integrity sealing response: {err}",
    ),
    (
        "api.invalid_integrity_verify",
        "Invalid integrity verification response: {err}",
    ),
    (
        "api.invalid_integrity_reconciliation",
        "Invalid integrity reconciliation response: {err}",
    ),
    (
        "api.invalid_instance_detail_base",
        "Invalid instance detail response from the control plane at {base}: {err}",
    ),
    (
        "api.invalid_preview_base",
        "Invalid preview response from the control plane at {base}: {err}",
    ),
    ("api.identifier_empty", "The {label} cannot be empty"),
    (
        "api.identifier_too_long",
        "The {label} is too long (maximum {limit} bytes)",
    ),
    (
        "api.identifier_control",
        "The {label} contains control characters",
    ),
    ("api.identifier_bracket", "The {label} cannot contain ]"),
    ("api.identifier_label_database", "database"),
    ("api.identifier_label_schema", "schema"),
    ("api.identifier_label_procedure", "procedure name"),
    (
        "api.object_type_invalid",
        "The object type must be table or procedure",
    ),
    (
        "api.label_too_long",
        "The label must be at most 64 characters",
    ),
    (
        "api.template_failed_login_burst",
        "Burst of failed logins",
    ),
    (
        "api.port_invalid",
        "The port must be a number between 1 and 65535",
    ),
    (
        "api.sql_auth_invalid",
        "SQL authentication must be windows or sql",
    ),
    (
        "api.unknown_category",
        "Unknown category \"{category}\"",
    ),
    ("api.name_required", "Name is required"),
    ("api.host_required", "Host is required"),
    (
        "api.group_by_required",
        "Group by needs at least one field",
    ),
    (
        "api.group_by_invalid_field",
        "The group-by field \"{field}\" is not allowed",
    ),
    (
        "api.threshold_invalid",
        "The threshold must be an integer >= 1",
    ),
    (
        "api.window_invalid",
        "The window (minutes) must be an integer >= 1",
    ),
    (
        "api.window_too_large",
        "The window (minutes) is too large",
    ),
    (
        "api.silence_invalid",
        "The silence (minutes) must be an integer >= 0",
    ),
    (
        "api.rule_max_channels",
        "A rule accepts at most {limit} channels",
    ),
    (
        "api.create_folder_failed",
        "Could not create the folder {path}: {err}",
    ),
    ("api.save_failed", "Could not save {path}: {err}"),
    (
        "api.invalid_timezone_response",
        "Invalid time zone response",
    ),
    (
        "api.invalid_timezone_response_err",
        "Invalid time zone response: {err}",
    ),
    (
        "api.retention_range",
        "Hot days must be an integer between 0 and 3650 (0 = keep everything)",
    ),
    (
        "api.invalid_retention_response",
        "Invalid retention response from the control plane at {base}: {err}",
    ),
    ("api.report_kind_principal", "User"),
    ("api.report_kind_instance", "Instance"),
    ("api.report_kind_risk", "Activity to review"),
    ("api.report_kind_trends", "Trends"),
    (
        "api.invalid_tls_response",
        "Invalid portal TLS certificate response: {err}",
    ),
    (
        "api.tls_error_invalid_certificate",
        "The certificate is not valid (X.509 PEM)",
    ),
    ("api.tls_error_invalid_key", "The private key is not valid"),
    (
        "api.tls_error_mismatch",
        "The certificate and private key do not match",
    ),
    ("api.tls_error_expired", "The certificate is expired"),
    (
        "api.tls_error_not_yet_valid",
        "The certificate is not yet valid",
    ),
    (
        "api.tls_error_host_mismatch",
        "The certificate does not match host {host}",
    ),
    (
        "api.tls_error_not_managed",
        "Portal TLS is not managed by controld",
    ),
    (
        "api.tls_cert_path_required",
        "Enter the certificate file path",
    ),
    (
        "api.tls_key_path_required",
        "Enter the private key file path",
    ),
    ("api.tls_path_missing", "File not found: {path}"),
    (
        "api.tls_path_unreadable",
        "Could not read file {path}: {err}",
    ),
    (
        "api.tls_path_too_large",
        "File {path} exceeds the maximum of {limit}",
    ),
    (
        "api.tls_path_not_utf8",
        "File {path} is not valid UTF-8 text",
    ),
];
