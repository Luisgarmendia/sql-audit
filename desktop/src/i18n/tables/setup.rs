pub static ES: &[(&str, &str)] = &[
    // args
    ("setup.args.unrecognised", "<unrecognised>"),
    ("setup.args.unknown_option", "unknown or incomplete option: {name}"),
    ("setup.args.unrecognised_argument", "unrecognised argument: {arg}"),
    (
        "setup.args.usage",
        "Uso: sqlaudit-agent-setup [/quiet | --quiet | -quiet] [/installdir=<dir>] [/extract=<dir>] [CLAVE=VALOR ...] [--lang es|en]\n\n  /quiet, /q, /silent   instala sin ventana (modo desatendido)\n  /installdir=<dir>     directorio de instalación\n  /extract=<dir>        extrae el paquete en <dir> y sale\n  --help                muestra esta ayuda y sale\n  --lang es|en          idioma de la interfaz (por defecto es)\n  SQLAUDIT_LANG         variable de entorno; --lang tiene prioridad\n",
    ),
    // log title
    ("setup.log.title", "SQL Audit Platform Agent Setup"),
    // main
    (
        "setup.main.elevation_handoff_failed",
        "elevation handoff failed: {error}",
    ),
    ("setup.main.args_logged", "args: {args}"),
    (
        "setup.main.invalid_args_log",
        "invalid arguments: {error}",
    ),
    (
        "setup.main.extracting_payload",
        "extracting payload to {dir}",
    ),
    (
        "setup.main.payload_extracted",
        "payload extracted to {dir}",
    ),
    (
        "setup.main.elevated_relaunch_exited",
        "elevated relaunch exited with code {code}",
    ),
    ("setup.main.prefixed_error", "sqlaudit-agent-setup: {error}"),
    // elevate
    (
        "setup.elevate.handoff_failed",
        "cannot create elevation handoff file: {error}",
    ),
    // core
    (
        "setup.core.cannot_read_conf",
        "cannot read agent.conf: {error}",
    ),
    (
        "setup.core.cannot_write_conf",
        "cannot write agent.conf: {error}",
    ),
    (
        "setup.core.removing_temp_payload",
        "removing temp payload dir {dir}",
    ),
    ("setup.core.secret_empty", "<empty>"),
    ("setup.core.secret_redacted", "<redacted>"),
    ("setup.core.config_line", "config {key}={value}"),
    (
        "setup.core.payload_read_failed",
        "payload read failed: {message}",
    ),
    ("setup.core.payload_bytes", "payload: {bytes} bytes"),
    (
        "setup.core.cannot_create_temp_dir",
        "cannot create temp dir: {error}",
    ),
    (
        "setup.core.extracting_payload",
        "extracting payload to {dir}",
    ),
    (
        "setup.core.payload_missing",
        "payload is missing {required}",
    ),
    (
        "setup.core.payload_extracted",
        "payload extracted to {dir}",
    ),
    ("setup.core.cannot_create_dir", "cannot create {dir}: {error}"),
    ("setup.core.cmd_line", "[CMD] {command}"),
    (
        "setup.core.cannot_start_agent",
        "cannot start {agent}: {error}",
    ),
    ("setup.core.fail_line", "[FAIL] {message}"),
    (
        "setup.core.cannot_wait_agent",
        "cannot wait for {agent}: {error}",
    ),
    (
        "setup.core.agent_exited_ok",
        "[OK] {agent} exited with code {code}",
    ),
    (
        "setup.core.agent_exited_fail",
        "[FAIL] {agent} exited with code {code}",
    ),
    (
        "setup.core.exec_failed",
        "no se pudo ejecutar {agent}: {error}",
    ),
    ("setup.core.out_stderr", "[OUT] stderr: {line}"),
    ("setup.core.out", "[OUT] {line}"),
    // quiet
    ("setup.quiet.mode", "mode: /quiet install"),
    ("setup.quiet.result_success", "result: success"),
    ("setup.quiet.result_failed", "result: failed"),
    ("setup.quiet.override", "override {key}"),
    (
        "setup.quiet.saving_conf",
        "saving agent.conf at {path}",
    ),
    (
        "setup.quiet.pre_install_check",
        "running pre-install check",
    ),
    (
        "setup.quiet.pre_install_check_failed",
        "pre-install check failed",
    ),
    ("setup.quiet.running_install", "running install"),
    ("setup.quiet.install_failed", "install failed"),
    // discovery
    (
        "setup.discovery.invalid_response",
        "La respuesta del descubrimiento no es válida: {error}",
    ),
    (
        "setup.discovery.agent_exited_code",
        "el agente terminó con el código {code}",
    ),
    (
        "setup.discovery.agent_exited_no_code",
        "el agente terminó sin código de salida",
    ),
    (
        "setup.discovery.failed_no_detail",
        "No se pudieron descubrir las rutas de auditoría: {status}.",
    ),
    (
        "setup.discovery.failed_with_detail",
        "No se pudieron descubrir las rutas de auditoría: {status}. Detalle: {detail}",
    ),
    // payload
    (
        "setup.payload.missing",
        "This setup has no payload — it is the bare stub. Download the real installer from the SQL Audit console (Instances -> Prepare agent -> Download installer).",
    ),
    (
        "setup.payload.truncated",
        "The agent payload is truncated or corrupt — download the installer again from the SQL Audit console",
    ),
    (
        "setup.payload.read_failed",
        "cannot read the installer: {error}",
    ),
    ("setup.payload.bad_zip", "bad payload zip: {error}"),
    (
        "setup.payload.archive",
        "payload archive: {entries} entries -> {dir}",
    ),
    ("setup.payload.unsafe_path", "unsafe path in payload: {path}"),
    (
        "setup.payload.dir",
        "payload dir: {path} ({size} bytes) -> {target}",
    ),
    (
        "setup.payload.cannot_create_dir",
        "cannot create payload dir {dir}: {error}",
    ),
    (
        "setup.payload.entry",
        "payload entry: {path} ({size} bytes) -> {target}",
    ),
    (
        "setup.payload.cannot_create",
        "cannot create {path}: {error}",
    ),
    (
        "setup.payload.cannot_extract",
        "cannot extract {path}: {error}",
    ),
    // ui
    (
        "setup.ui.window_title",
        "SQL Audit Platform Agent Setup",
    ),
    ("setup.ui.titlebar", "SQL Audit · agent setup"),
    ("setup.ui.audit_path_required", "Audit path is required"),
    (
        "setup.ui.select_category",
        "Select at least one category",
    ),
    ("setup.ui.poll_number", "Poll seconds must be a number"),
    ("setup.ui.sql_host_required", "SQL host is required"),
    (
        "setup.ui.sql_port_number",
        "SQL port must be a number between 0 and 65535",
    ),
    (
        "setup.ui.sql_user_required",
        "SQL login requires a user",
    ),
    ("setup.ui.mode_wizard", "mode: wizard"),
    (
        "setup.ui.config_invalid",
        "configuration invalid: {error}",
    ),
    ("setup.ui.saved_conf", "saved agent.conf"),
    (
        "setup.ui.discovery_count_log",
        "audit discovery: {count} audit(s)",
    ),
    (
        "setup.ui.removing_temp_payload",
        "removing temp payload dir {dir}",
    ),
    (
        "setup.ui.discovery_interrupted",
        "El descubrimiento se interrumpió.",
    ),
    (
        "setup.ui.check_passed_line",
        "[OK] pre-install check passed",
    ),
    (
        "setup.ui.check_failed_line",
        "[FAIL] pre-install check failed",
    ),
    (
        "setup.ui.result_success_line",
        "[OK] result: success",
    ),
    (
        "setup.ui.result_failed_line",
        "[FAIL] result: failed",
    ),
    ("setup.ui.welcome_heading", "Welcome"),
    (
        "setup.ui.welcome_text",
        "This wizard installs the SQL Audit Platform Agent of this instance as its own Windows service ({service}) in {dir}. Other instances on this host keep their own service and directory.",
    ),
    ("setup.ui.instance_id", "Instance id"),
    ("setup.ui.control_plane", "Control plane"),
    (
        "setup.ui.welcome_press_next",
        "Press Next to review the SQL Server connection settings.",
    ),
    ("setup.ui.config_heading", "Configuration"),
    ("setup.ui.sql_host", "SQL host"),
    ("setup.ui.sql_port", "SQL port"),
    ("setup.ui.authentication", "Authentication"),
    ("setup.ui.windows_auth", "Windows"),
    ("setup.ui.sql_login", "SQL login"),
    ("setup.ui.user", "User"),
    ("setup.ui.password", "Password"),
    (
        "setup.ui.local_system_warning",
        "The service runs as LocalSystem — grant NT AUTHORITY\\SYSTEM access in SQL Server or use a SQL login.",
    ),
    ("setup.ui.certificate", "Certificate"),
    (
        "setup.ui.trust_server_cert",
        "Trust server certificate",
    ),
    ("setup.ui.audit_path", "Audit path"),
    ("setup.ui.category_login", "login"),
    ("setup.ui.category_permission", "permission"),
    ("setup.ui.category_ddl", "ddl"),
    ("setup.ui.category_dml", "dml"),
    ("setup.ui.category_admin", "admin"),
    ("setup.ui.categories", "Categories"),
    ("setup.ui.start_from", "Start from"),
    ("setup.ui.start_now", "now"),
    ("setup.ui.start_beginning", "beginning"),
    ("setup.ui.poll_seconds", "Poll seconds"),
    ("setup.ui.discovery_title", "Descubrir rutas de auditoría"),
    ("setup.ui.discovery_button", "Descubrir rutas"),
    ("setup.ui.discovery_button_busy", "Descubriendo…"),
    (
        "setup.ui.discovery_readonly",
        "Solo lectura: no se modifica SQL Server.",
    ),
    (
        "setup.ui.discovery_found",
        "{count} auditorías encontradas.",
    ),
    (
        "setup.ui.discovery_auto_detect",
        "Detectar nuevas rutas automáticamente",
    ),
    ("setup.ui.discovery_select_all", "Todas"),
    ("setup.ui.discovery_select_none", "Ninguna"),
    (
        "setup.ui.discovery_audit_row",
        "{name} · {path} · {state}",
    ),
    ("setup.ui.discovery_enabled", "habilitada"),
    ("setup.ui.discovery_disabled", "deshabilitada"),
    (
        "setup.ui.discovery_unsupported",
        "[-] {name} · log de aplicación/seguridad: no soportado",
    ),
    (
        "setup.ui.discovery_save_auto",
        "Se guardará AUDIT_PATH=AUTO; las auditorías no seleccionadas se añadirán a AUDIT_EXCLUDE.",
    ),
    (
        "setup.ui.discovery_save_explicit",
        "Se guardará AUDIT_PATH con las rutas seleccionadas separadas por ;.",
    ),
    ("setup.ui.log_file", "Log file"),
    ("setup.ui.open_log", "Open log"),
    ("setup.ui.running", "Running…"),
    ("setup.ui.check_title", "Check"),
    (
        "setup.ui.check_ok",
        "All checks passed. Press Next to install.",
    ),
    (
        "setup.ui.check_fail",
        "Some checks failed. Press Back to fix the configuration.",
    ),
    ("setup.ui.install_title", "Install"),
    (
        "setup.ui.install_ok",
        "Installation finished. Press Next.",
    ),
    (
        "setup.ui.install_fail",
        "Installation failed. See the output above.",
    ),
    ("setup.ui.done_heading", "Done"),
    (
        "setup.ui.installed_running",
        "The SQL Audit agent is installed and running.",
    ),
    ("setup.ui.service_name", "Service name"),
    ("setup.ui.installed_to", "Installed to"),
    (
        "setup.ui.uninstall_hint",
        "To uninstall, open Settings → Apps → Installed apps (Add/Remove Programs) and remove \"SQL Audit Platform Agent ({instance})\" from {dir}.",
    ),
    (
        "setup.ui.confirm_close",
        "Installation is running. Close anyway?",
    ),
    ("setup.ui.keep_installing", "Keep installing"),
    ("setup.ui.close_anyway", "Close anyway"),
    ("setup.ui.setup_failed", "setup failed"),
    ("setup.ui.fatal_title", "SQL Audit Platform Agent Setup"),
    ("setup.ui.cancel", "Cancel"),
    ("setup.ui.back", "Back"),
    ("setup.ui.close", "Close"),
    ("setup.ui.next", "Next"),
];

pub static EN: &[(&str, &str)] = &[
    // args
    ("setup.args.unrecognised", "<unrecognised>"),
    ("setup.args.unknown_option", "unknown or incomplete option: {name}"),
    ("setup.args.unrecognised_argument", "unrecognised argument: {arg}"),
    (
        "setup.args.usage",
        "Usage: sqlaudit-agent-setup [/quiet | --quiet | -quiet] [/installdir=<dir>] [/extract=<dir>] [KEY=VALUE ...] [--lang es|en]\n\n  /quiet, /q, /silent   install without a window (unattended mode)\n  /installdir=<dir>     installation directory\n  /extract=<dir>        extract the payload into <dir> and exit\n  --help                show this help and exit\n  --lang es|en          interface language (default es)\n  SQLAUDIT_LANG         environment variable; --lang takes priority\n",
    ),
    // log title
    ("setup.log.title", "SQL Audit Platform Agent Setup"),
    // main
    (
        "setup.main.elevation_handoff_failed",
        "elevation handoff failed: {error}",
    ),
    ("setup.main.args_logged", "args: {args}"),
    (
        "setup.main.invalid_args_log",
        "invalid arguments: {error}",
    ),
    (
        "setup.main.extracting_payload",
        "extracting payload to {dir}",
    ),
    (
        "setup.main.payload_extracted",
        "payload extracted to {dir}",
    ),
    (
        "setup.main.elevated_relaunch_exited",
        "elevated relaunch exited with code {code}",
    ),
    ("setup.main.prefixed_error", "sqlaudit-agent-setup: {error}"),
    // elevate
    (
        "setup.elevate.handoff_failed",
        "cannot create elevation handoff file: {error}",
    ),
    // core
    (
        "setup.core.cannot_read_conf",
        "cannot read agent.conf: {error}",
    ),
    (
        "setup.core.cannot_write_conf",
        "cannot write agent.conf: {error}",
    ),
    (
        "setup.core.removing_temp_payload",
        "removing temp payload dir {dir}",
    ),
    ("setup.core.secret_empty", "<empty>"),
    ("setup.core.secret_redacted", "<redacted>"),
    ("setup.core.config_line", "config {key}={value}"),
    (
        "setup.core.payload_read_failed",
        "payload read failed: {message}",
    ),
    ("setup.core.payload_bytes", "payload: {bytes} bytes"),
    (
        "setup.core.cannot_create_temp_dir",
        "cannot create temp dir: {error}",
    ),
    (
        "setup.core.extracting_payload",
        "extracting payload to {dir}",
    ),
    (
        "setup.core.payload_missing",
        "payload is missing {required}",
    ),
    (
        "setup.core.payload_extracted",
        "payload extracted to {dir}",
    ),
    ("setup.core.cannot_create_dir", "cannot create {dir}: {error}"),
    ("setup.core.cmd_line", "[CMD] {command}"),
    (
        "setup.core.cannot_start_agent",
        "cannot start {agent}: {error}",
    ),
    ("setup.core.fail_line", "[FAIL] {message}"),
    (
        "setup.core.cannot_wait_agent",
        "cannot wait for {agent}: {error}",
    ),
    (
        "setup.core.agent_exited_ok",
        "[OK] {agent} exited with code {code}",
    ),
    (
        "setup.core.agent_exited_fail",
        "[FAIL] {agent} exited with code {code}",
    ),
    (
        "setup.core.exec_failed",
        "could not run {agent}: {error}",
    ),
    ("setup.core.out_stderr", "[OUT] stderr: {line}"),
    ("setup.core.out", "[OUT] {line}"),
    // quiet
    ("setup.quiet.mode", "mode: /quiet install"),
    ("setup.quiet.result_success", "result: success"),
    ("setup.quiet.result_failed", "result: failed"),
    ("setup.quiet.override", "override {key}"),
    (
        "setup.quiet.saving_conf",
        "saving agent.conf at {path}",
    ),
    (
        "setup.quiet.pre_install_check",
        "running pre-install check",
    ),
    (
        "setup.quiet.pre_install_check_failed",
        "pre-install check failed",
    ),
    ("setup.quiet.running_install", "running install"),
    ("setup.quiet.install_failed", "install failed"),
    // discovery
    (
        "setup.discovery.invalid_response",
        "Discovery response is not valid: {error}",
    ),
    (
        "setup.discovery.agent_exited_code",
        "the agent exited with code {code}",
    ),
    (
        "setup.discovery.agent_exited_no_code",
        "the agent exited without an exit code",
    ),
    (
        "setup.discovery.failed_no_detail",
        "Could not discover audit paths: {status}.",
    ),
    (
        "setup.discovery.failed_with_detail",
        "Could not discover audit paths: {status}. Detail: {detail}",
    ),
    // payload
    (
        "setup.payload.missing",
        "This setup has no payload — it is the bare stub. Download the real installer from the SQL Audit console (Instances -> Prepare agent -> Download installer).",
    ),
    (
        "setup.payload.truncated",
        "The agent payload is truncated or corrupt — download the installer again from the SQL Audit console",
    ),
    (
        "setup.payload.read_failed",
        "cannot read the installer: {error}",
    ),
    ("setup.payload.bad_zip", "bad payload zip: {error}"),
    (
        "setup.payload.archive",
        "payload archive: {entries} entries -> {dir}",
    ),
    ("setup.payload.unsafe_path", "unsafe path in payload: {path}"),
    (
        "setup.payload.dir",
        "payload dir: {path} ({size} bytes) -> {target}",
    ),
    (
        "setup.payload.cannot_create_dir",
        "cannot create payload dir {dir}: {error}",
    ),
    (
        "setup.payload.entry",
        "payload entry: {path} ({size} bytes) -> {target}",
    ),
    (
        "setup.payload.cannot_create",
        "cannot create {path}: {error}",
    ),
    (
        "setup.payload.cannot_extract",
        "cannot extract {path}: {error}",
    ),
    // ui
    (
        "setup.ui.window_title",
        "SQL Audit Platform Agent Setup",
    ),
    ("setup.ui.titlebar", "SQL Audit · agent setup"),
    ("setup.ui.audit_path_required", "Audit path is required"),
    (
        "setup.ui.select_category",
        "Select at least one category",
    ),
    ("setup.ui.poll_number", "Poll seconds must be a number"),
    ("setup.ui.sql_host_required", "SQL host is required"),
    (
        "setup.ui.sql_port_number",
        "SQL port must be a number between 0 and 65535",
    ),
    (
        "setup.ui.sql_user_required",
        "SQL login requires a user",
    ),
    ("setup.ui.mode_wizard", "mode: wizard"),
    (
        "setup.ui.config_invalid",
        "configuration invalid: {error}",
    ),
    ("setup.ui.saved_conf", "saved agent.conf"),
    (
        "setup.ui.discovery_count_log",
        "audit discovery: {count} audit(s)",
    ),
    (
        "setup.ui.removing_temp_payload",
        "removing temp payload dir {dir}",
    ),
    (
        "setup.ui.discovery_interrupted",
        "Discovery was interrupted.",
    ),
    (
        "setup.ui.check_passed_line",
        "[OK] pre-install check passed",
    ),
    (
        "setup.ui.check_failed_line",
        "[FAIL] pre-install check failed",
    ),
    (
        "setup.ui.result_success_line",
        "[OK] result: success",
    ),
    (
        "setup.ui.result_failed_line",
        "[FAIL] result: failed",
    ),
    ("setup.ui.welcome_heading", "Welcome"),
    (
        "setup.ui.welcome_text",
        "This wizard installs the SQL Audit Platform Agent of this instance as its own Windows service ({service}) in {dir}. Other instances on this host keep their own service and directory.",
    ),
    ("setup.ui.instance_id", "Instance id"),
    ("setup.ui.control_plane", "Control plane"),
    (
        "setup.ui.welcome_press_next",
        "Press Next to review the SQL Server connection settings.",
    ),
    ("setup.ui.config_heading", "Configuration"),
    ("setup.ui.sql_host", "SQL host"),
    ("setup.ui.sql_port", "SQL port"),
    ("setup.ui.authentication", "Authentication"),
    ("setup.ui.windows_auth", "Windows"),
    ("setup.ui.sql_login", "SQL login"),
    ("setup.ui.user", "User"),
    ("setup.ui.password", "Password"),
    (
        "setup.ui.local_system_warning",
        "The service runs as LocalSystem — grant NT AUTHORITY\\SYSTEM access in SQL Server or use a SQL login.",
    ),
    ("setup.ui.certificate", "Certificate"),
    (
        "setup.ui.trust_server_cert",
        "Trust server certificate",
    ),
    ("setup.ui.audit_path", "Audit path"),
    ("setup.ui.category_login", "login"),
    ("setup.ui.category_permission", "permission"),
    ("setup.ui.category_ddl", "ddl"),
    ("setup.ui.category_dml", "dml"),
    ("setup.ui.category_admin", "admin"),
    ("setup.ui.categories", "Categories"),
    ("setup.ui.start_from", "Start from"),
    ("setup.ui.start_now", "now"),
    ("setup.ui.start_beginning", "beginning"),
    ("setup.ui.poll_seconds", "Poll seconds"),
    ("setup.ui.discovery_title", "Discover audit paths"),
    ("setup.ui.discovery_button", "Discover paths"),
    ("setup.ui.discovery_button_busy", "Discovering…"),
    (
        "setup.ui.discovery_readonly",
        "Read-only: SQL Server is not modified.",
    ),
    ("setup.ui.discovery_found", "{count} audits found."),
    (
        "setup.ui.discovery_auto_detect",
        "Detect new paths automatically",
    ),
    ("setup.ui.discovery_select_all", "All"),
    ("setup.ui.discovery_select_none", "None"),
    (
        "setup.ui.discovery_audit_row",
        "{name} · {path} · {state}",
    ),
    ("setup.ui.discovery_enabled", "enabled"),
    ("setup.ui.discovery_disabled", "disabled"),
    (
        "setup.ui.discovery_unsupported",
        "[-] {name} · application/security log: not supported",
    ),
    (
        "setup.ui.discovery_save_auto",
        "AUDIT_PATH=AUTO will be saved; unselected audits will be added to AUDIT_EXCLUDE.",
    ),
    (
        "setup.ui.discovery_save_explicit",
        "AUDIT_PATH will be saved with the selected paths separated by ;.",
    ),
    ("setup.ui.log_file", "Log file"),
    ("setup.ui.open_log", "Open log"),
    ("setup.ui.running", "Running…"),
    ("setup.ui.check_title", "Check"),
    (
        "setup.ui.check_ok",
        "All checks passed. Press Next to install.",
    ),
    (
        "setup.ui.check_fail",
        "Some checks failed. Press Back to fix the configuration.",
    ),
    ("setup.ui.install_title", "Install"),
    (
        "setup.ui.install_ok",
        "Installation finished. Press Next.",
    ),
    (
        "setup.ui.install_fail",
        "Installation failed. See the output above.",
    ),
    ("setup.ui.done_heading", "Done"),
    (
        "setup.ui.installed_running",
        "The SQL Audit agent is installed and running.",
    ),
    ("setup.ui.service_name", "Service name"),
    ("setup.ui.installed_to", "Installed to"),
    (
        "setup.ui.uninstall_hint",
        "To uninstall, open Settings → Apps → Installed apps (Add/Remove Programs) and remove \"SQL Audit Platform Agent ({instance})\" from {dir}.",
    ),
    (
        "setup.ui.confirm_close",
        "Installation is running. Close anyway?",
    ),
    ("setup.ui.keep_installing", "Keep installing"),
    ("setup.ui.close_anyway", "Close anyway"),
    ("setup.ui.setup_failed", "setup failed"),
    ("setup.ui.fatal_title", "SQL Audit Platform Agent Setup"),
    ("setup.ui.cancel", "Cancel"),
    ("setup.ui.back", "Back"),
    ("setup.ui.close", "Close"),
    ("setup.ui.next", "Next"),
];
