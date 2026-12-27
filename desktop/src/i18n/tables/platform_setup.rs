pub static ES: &[(&str, &str)] = &[
    // api base
    (
        "platform_setup.core.api_base_written",
        "[OK] base de API {url} escrita en {path}",
    ),
    (
        "platform_setup.core.cannot_write_api_base",
        "no se pudo escribir el archivo de base de API {path}: {error}",
    ),
    (
        "platform_setup.core.removed_api_base",
        "[OK] archivo de base de API eliminado {path}",
    ),
    // args
    ("platform_setup.args.unrecognised", "<unrecognised>"),
    (
        "platform_setup.args.unknown_option",
        "unknown or incomplete option: {name}",
    ),
    ("platform_setup.args.unknown_variable", "unknown variable: {key}"),
    (
        "platform_setup.args.launch_invalid",
        "LAUNCH must be 0 or 1, got {value}",
    ),
    (
        "platform_setup.args.value_empty",
        "{key} must not be empty",
    ),
    (
        "platform_setup.args.unrecognised_argument",
        "unrecognised argument: {arg}",
    ),
    (
        "platform_setup.args.usage",
        "Uso: sqlaudit-platform-setup [/quiet | --quiet | -quiet] [/installdir=<dir>] [/datadir=<dir>] [/role=full|server|client | /server | /client] [/extract=<dir>] [/uninstall] [/keepdata] [CLAVE=VALOR ...] [--lang es|en]\n\n  /quiet, /q, /silent   instala o desinstala sin ventana (modo desatendido)\n  /installdir=<dir>     directorio de instalación\n  /datadir=<dir>        directorio de datos\n  /role=full|server|client  rol instalado (también ROLE=full|server|client)\n  /server, /client      atajos para /role=server y /role=client\n  /extract=<dir>        extrae el paquete en <dir> y sale\n  /uninstall            desinstala la plataforma\n  /keepdata             con /uninstall: conserva el directorio de datos\n  --help                muestra esta ayuda y sale\n  --lang es|en          idioma de la interfaz (por defecto es)\n  SQLAUDIT_LANG         variable de entorno; --lang tiene prioridad\n\n  TLS directo: HTTP_TLS_CERT y HTTP_TLS_KEY se validan y copian a las rutas\n  administradas <DATA_DIR>\\portal-tls.crt y <DATA_DIR>\\portal-tls.key (clave con\n  ACL restringida a usuario actual, Administradores y SYSTEM). Para renovar el\n  certificado, reemplace esos archivos o cárguelo en Ajustes; el servicio lo\n  recarga sin reinstalar.\n\nVariables: HTTP_ADDR, GRPC_ADDR, ADVERTISE_ADDR, INSTALL_DIR, DATA_DIR, LAUNCH,\n  SERVER_URL y CA_CERT (cliente); PUBLIC_URL, HTTP_HOSTS, HTTP_TLS_CERT,\n  HTTP_TLS_KEY, CLIENT_CA_CERT y PLATFORM_TIMEZONE (servidor/completo).\n",
    ),
    (
        "platform_setup.args.role_invalid",
        "rol inválido: {value} (use full, server o client)",
    ),
    // main
    ("platform_setup.log.title", "SQL Audit Platform Setup"),
    (
        "platform_setup.main.elevation_handoff_failed",
        "elevation handoff failed: {error}",
    ),
    ("platform_setup.main.args_logged", "args: {args}"),
    (
        "platform_setup.main.invalid_args_log",
        "invalid arguments: {error}",
    ),
    (
        "platform_setup.main.extracting_payload",
        "extracting payload to {dir}",
    ),
    (
        "platform_setup.main.payload_extracted",
        "payload extracted to {dir}",
    ),
    (
        "platform_setup.main.elevated_relaunch_exited",
        "elevated relaunch exited with code {code}",
    ),
    (
        "platform_setup.main.prefixed_error",
        "sqlaudit-platform-setup: {error}",
    ),
    // elevate
    (
        "platform_setup.elevate.handoff_failed",
        "cannot create elevation handoff file: {error}",
    ),
    // payload
    (
        "platform_setup.payload.missing",
        "This setup has no payload — it is the bare stub. Download the real installer from the SQL Audit console (Instances -> Prepare agent -> Download installer).",
    ),
    (
        "platform_setup.payload.truncated",
        "The platform payload is truncated or corrupt — rebuild the installer with the packaging script",
    ),
    (
        "platform_setup.payload.read_failed",
        "cannot read the installer: {error}",
    ),
    ("platform_setup.payload.bad_zip", "bad payload zip: {error}"),
    (
        "platform_setup.payload.archive",
        "payload archive: {entries} entries -> {dir}",
    ),
    (
        "platform_setup.payload.unsafe_path",
        "unsafe path in payload: {path}",
    ),
    (
        "platform_setup.payload.dir",
        "payload dir: {path} ({size} bytes) -> {target}",
    ),
    (
        "platform_setup.payload.cannot_create_dir",
        "cannot create payload dir {dir}: {error}",
    ),
    (
        "platform_setup.payload.entry",
        "payload entry: {path} ({size} bytes) -> {target}",
    ),
    (
        "platform_setup.payload.cannot_create",
        "cannot create {path}: {error}",
    ),
    (
        "platform_setup.payload.cannot_extract",
        "cannot extract {path}: {error}",
    ),
    // quiet
    ("platform_setup.quiet.mode_install", "mode: /quiet install"),
    (
        "platform_setup.quiet.mode_uninstall",
        "mode: /quiet /uninstall",
    ),
    ("platform_setup.quiet.result_success", "result: success"),
    ("platform_setup.quiet.result_failed", "result: failed"),
    (
        "platform_setup.quiet.removing_temp_payload",
        "removing temp payload dir {dir}",
    ),
    ("platform_setup.quiet.console_url", "console URL: {url}"),
    ("platform_setup.quiet.admin_token", "admin token: {path}"),
    ("platform_setup.quiet.launched", "launched {path}"),
    (
        "platform_setup.quiet.launch_failed",
        "could not launch console: {error}",
    ),
    (
        "platform_setup.quiet.prefixed_error",
        "sqlaudit-platform-setup: {message}",
    ),
    // core
    (
        "platform_setup.core.config_install",
        "config: HTTP_ADDR={http} GRPC_ADDR={grpc} INSTALL_DIR={install} DATA_DIR={data} ADVERTISE_ADDR={advertise} LAUNCH={launch}",
    ),
    (
        "platform_setup.core.config_uninstall",
        "config: INSTALL_DIR={install} DATA_DIR={data} KEEP_DATA={keep}",
    ),
    (
        "platform_setup.core.payload_read_failed",
        "payload read failed: {message}",
    ),
    ("platform_setup.core.payload_bytes", "payload: {bytes} bytes"),
    (
        "platform_setup.core.cannot_create_temp_dir",
        "cannot create temp dir: {error}",
    ),
    (
        "platform_setup.core.extracting_payload",
        "extracting payload to {dir}",
    ),
    (
        "platform_setup.core.payload_missing",
        "payload is missing {required}",
    ),
    (
        "platform_setup.core.payload_extracted",
        "payload extracted to {dir}",
    ),
    (
        "platform_setup.core.cannot_create_dir",
        "cannot create {dir}: {error}",
    ),
    (
        "platform_setup.core.cannot_copy",
        "cannot copy {src} -> {dst}: {message}",
    ),
    (
        "platform_setup.core.copied",
        "copied {src} -> {dst} ({bytes} bytes)",
    ),
    (
        "platform_setup.core.cannot_copy_to",
        "cannot copy {src} to {dst}: {error}",
    ),
    (
        "platform_setup.core.copy_failed_log",
        "{src} -> {dst}: {error}",
    ),
    ("platform_setup.core.cmd_line", "[CMD] {command}"),
    (
        "platform_setup.core.cannot_start",
        "cannot start {program}: {error}",
    ),
    ("platform_setup.core.fail_line", "[FAIL] {message}"),
    (
        "platform_setup.core.cannot_wait",
        "cannot wait for {program}: {error}",
    ),
    (
        "platform_setup.core.exited_with_code_fail",
        "[FAIL] {program} exited with code {code}",
    ),
    (
        "platform_setup.core.process_failed",
        "{program} {sub} failed with exit code {code}",
    ),
    (
        "platform_setup.core.exited_with_code_ok",
        "[OK] {program} exited with code {code}",
    ),
    (
        "platform_setup.core.out_stderr",
        "[OUT] stderr: {line}",
    ),
    ("platform_setup.core.out", "[OUT] {line}"),
    (
        "platform_setup.core.service_stopped_absent",
        "[OK] service {service} stopped after {seconds}s (service absent)",
    ),
    (
        "platform_setup.core.service_stopped",
        "[OK] service {service} stopped after {seconds}s",
    ),
    (
        "platform_setup.core.service_stop_timeout",
        "the {service} service did not stop within 20 seconds; stop it manually and run setup again",
    ),
    (
        "platform_setup.core.service_stop_timeout_line",
        "[FAIL] {message} (waited {seconds}s)",
    ),
    (
        "platform_setup.core.service_decision_absent",
        "[INFO] service decision: absent (no existing {service} service)",
    ),
    (
        "platform_setup.core.service_decision_foreign",
        "[FAIL] service decision: foreign service {service} binPath={bin}",
    ),
    (
        "platform_setup.core.service_foreign_error",
        "service {service} already exists but its binary is not under {dir} (binPath: {bin}); remove or rename the conflicting service first",
    ),
    (
        "platform_setup.core.service_decision_already_stopped",
        "[INFO] service decision: owned service {service} is already stopped (binPath: {bin})",
    ),
    (
        "platform_setup.core.existing_service_already_stopped",
        "[OK] existing control plane service {service} is already stopped",
    ),
    (
        "platform_setup.core.service_decision_stop_pending",
        "[INFO] service decision: owned service {service} stop pending (binPath: {bin})",
    ),
    (
        "platform_setup.core.waiting_service_stop",
        "[OK] waiting for existing control plane service {service} to stop",
    ),
    (
        "platform_setup.core.existing_service_stopped",
        "[OK] existing control plane service {service} stopped",
    ),
    (
        "platform_setup.core.service_decision_stop",
        "[INFO] service decision: owned service {service} running (binPath: {bin}); stopping",
    ),
    (
        "platform_setup.core.stopping_service",
        "[OK] stopping existing control plane service {service}",
    ),
    (
        "platform_setup.core.existing_install_files",
        "[INFO] existing installation files found in {dir}",
    ),
    (
        "platform_setup.core.terminated_desktop",
        "[OK] terminated running sql-audit-desktop.exe",
    ),
    (
        "platform_setup.core.no_running_desktop",
        "[INFO] no running sql-audit-desktop.exe process",
    ),
    (
        "platform_setup.core.legacy_skipped_dir",
        "[WARN] skipped legacy data directory {path}: {error}",
    ),
    (
        "platform_setup.core.legacy_skipped_target",
        "[WARN] skipped legacy data target {path}: {error}",
    ),
    (
        "platform_setup.core.legacy_skipped_entry",
        "[WARN] skipped legacy data entry in {path}: {error}",
    ),
    (
        "platform_setup.core.legacy_skipped_entry_simple",
        "[WARN] skipped legacy data entry {path}: {error}",
    ),
    (
        "platform_setup.core.legacy_migrated_file",
        "[OK] migrated legacy data file {from} -> {to} ({bytes} bytes)",
    ),
    (
        "platform_setup.core.legacy_skipped_file",
        "[WARN] skipped legacy data file {path}: {error}",
    ),
    (
        "platform_setup.core.legacy_skipped_non_regular",
        "[WARN] skipped legacy data entry {path} (not a regular file)",
    ),
    (
        "platform_setup.core.legacy_not_needed",
        "[INFO] legacy data migration not needed (new_has_db={new_db}, legacy_has_db={legacy_db})",
    ),
    (
        "platform_setup.core.legacy_migrating",
        "[OK] migrating legacy data from {source} to {target}",
    ),
    (
        "platform_setup.core.legacy_migration_summary",
        "[WARN] legacy data migration finished with {copied} copied, {skipped} skipped",
    ),
    (
        "platform_setup.core.legacy_migration_copied",
        "[OK] legacy data migration copied {count} file(s)",
    ),
    (
        "platform_setup.core.cannot_read_path",
        "cannot read {path}: {error}",
    ),
    ("platform_setup.core.not_shortcut", "{path} is not a shortcut"),
    (
        "platform_setup.core.cannot_write_path",
        "cannot write {path}: {error}",
    ),
    (
        "platform_setup.core.start_menu_shortcut_created",
        "[OK] Start Menu shortcut created at {path}",
    ),
    (
        "platform_setup.core.tui_shortcut_failed",
        "[WARN] terminal panel shortcut not created: {error}",
    ),
    (
        "platform_setup.core.tui_command_available",
        "[OK] sqlaudit-tui is available from new terminals",
    ),
    (
        "platform_setup.core.tui_command_failed",
        "[WARN] sqlaudit-tui command not added: {error}",
    ),
    ("platform_setup.core.warn_message", "[WARN] {message}"),
    (
        "platform_setup.core.command_folder_used",
        "[INFO] the command folder is still used; PATH is unchanged",
    ),
    (
        "platform_setup.core.path_entry_not_removed",
        "[WARN] PATH entry not removed: {error}",
    ),
    (
        "platform_setup.core.starting_install",
        "... starting platform install",
    ),
    (
        "platform_setup.core.installing_to",
        "[INFO] Installing SQL Audit Platform to {dir}",
    ),
    (
        "platform_setup.core.upgrading_existing",
        "[OK] upgrading existing installation in {dir}",
    ),
    (
        "platform_setup.core.copied_platform_files",
        "[OK] copied controld.exe, sql-audit-desktop.exe and sqlaudit-tui.exe to {dir}",
    ),
    (
        "platform_setup.core.no_agent_factory",
        "[WARN] payload has no agent factory binaries for {dir}",
    ),
    (
        "platform_setup.core.copied_agent_factory",
        "[OK] copied agent factory binaries to {dir}",
    ),
    (
        "platform_setup.core.service_installed",
        "[OK] control plane service installed and running",
    ),
    (
        "platform_setup.core.admin_token_missing",
        "admin token not found at {path}",
    ),
    (
        "platform_setup.core.copying_token",
        "copying admin token {src} -> {dst}",
    ),
    (
        "platform_setup.core.cannot_read_token",
        "cannot read admin token {path}: {error}",
    ),
    (
        "platform_setup.core.cannot_replace_token",
        "cannot replace admin token {path}: {error}",
    ),
    (
        "platform_setup.core.cannot_copy_token",
        "cannot copy admin token from {src} to {dst}: {error}",
    ),
    (
        "platform_setup.core.token_copied",
        "[OK] admin token copied to {path} (ACL: current user, Administrators, SYSTEM)",
    ),
    (
        "platform_setup.core.cannot_locate_setup",
        "cannot locate this setup executable: {error}",
    ),
    (
        "platform_setup.core.setup_already_at",
        "setup executable already at {path}; skipping copy",
    ),
    (
        "platform_setup.core.setup_available_uninstall",
        "[OK] setup available at {path} for uninstall",
    ),
    (
        "platform_setup.core.arp_skipped",
        "[OK] Add/Remove Programs entry skipped (SQLAUDIT_SETUP_NO_ELEVATE)",
    ),
    (
        "platform_setup.core.writing_arp",
        "[INFO] writing Add/Remove Programs entry HKLM\\{key}",
    ),
    (
        "platform_setup.core.registered_arp",
        "[OK] registered Add/Remove Programs entry HKLM\\{key}",
    ),
    (
        "platform_setup.core.cannot_remove",
        "cannot remove {path}: {error}",
    ),
    (
        "platform_setup.core.unsafe_remove",
        "refusing to remove unsafe directory: {path}",
    ),
    (
        "platform_setup.core.self_delete_cmd",
        "[CMD] cmd.exe /C {cmd}",
    ),
    (
        "platform_setup.core.self_delete_info",
        "[INFO] self-delete command runs detached after setup exits; its output and exit code are not captured",
    ),
    (
        "platform_setup.core.self_delete_started",
        "[OK] self-delete command started (detached)",
    ),
    (
        "platform_setup.core.cannot_schedule_removal",
        "cannot schedule removal of {path}: {error}",
    ),
    (
        "platform_setup.core.self_delete_not_needed",
        "[INFO] self-delete is not needed on this platform",
    ),
    (
        "platform_setup.core.install_dir_already_removed",
        "[OK] install directory already removed: {dir}",
    ),
    ("platform_setup.core.removed_path", "[OK] removed {path}"),
    (
        "platform_setup.core.scheduled_install_dir_removal",
        "[OK] scheduled removal of install directory {dir}",
    ),
    (
        "platform_setup.core.cannot_remove_install_dir",
        "cannot remove install directory {dir}: {error}",
    ),
    (
        "platform_setup.core.removed_install_dir",
        "[OK] removed install directory {dir}",
    ),
    (
        "platform_setup.core.starting_uninstall",
        "... starting platform uninstall",
    ),
    (
        "platform_setup.core.service_removed",
        "[OK] control plane service removed",
    ),
    (
        "platform_setup.core.service_not_found",
        "[WARN] {path} not found; skipping service removal",
    ),
    (
        "platform_setup.core.removed_start_menu_shortcut",
        "[OK] removed Start Menu shortcut {path}",
    ),
    (
        "platform_setup.core.removed_admin_token",
        "[OK] removed admin token {path}",
    ),
    (
        "platform_setup.core.removed_empty_token_dir",
        "[OK] removed empty token directory {path}",
    ),
    (
        "platform_setup.core.removing_arp",
        "[INFO] removing Add/Remove Programs entry HKLM\\{key}",
    ),
    (
        "platform_setup.core.removed_arp",
        "[OK] removed Add/Remove Programs entry HKLM\\{key}",
    ),
    (
        "platform_setup.core.kept_data_dir",
        "[OK] kept data directory {dir}",
    ),
    (
        "platform_setup.core.cannot_remove_data_dir",
        "cannot remove data directory {dir}: {error}",
    ),
    (
        "platform_setup.core.removed_data_dir",
        "[OK] removed data directory {dir}",
    ),
    (
        "platform_setup.core.data_dir_already_removed",
        "[OK] data directory already removed: {dir}",
    ),
    // sys
    (
        "platform_setup.sys.appdata_not_set",
        "APPDATA is not set; cannot locate the user profile",
    ),
    (
        "platform_setup.sys.cannot_determine_user",
        "cannot determine the current user: {error}",
    ),
    (
        "platform_setup.sys.cannot_determine_user_acl",
        "cannot determine the current user for the token ACL",
    ),
    (
        "platform_setup.sys.icacls_failed",
        "icacls.exe failed on {path} (exit code {code}): {output}",
    ),
    (
        "platform_setup.sys.token_acl_restricted",
        "restricted token ACL on {path}",
    ),
    (
        "platform_setup.sys.cannot_create_dir",
        "cannot create {dir}: {error}",
    ),
    (
        "platform_setup.sys.cannot_create_shortcut",
        "cannot create Start Menu shortcut {path} (exit code {code}): {output}",
    ),
    (
        "platform_setup.sys.shortcut_not_created",
        "Start Menu shortcut was not created at {path}",
    ),
    (
        "platform_setup.sys.shortcut_verified",
        "Start Menu shortcut verified at {path}",
    ),
    (
        "platform_setup.sys.cannot_create_shortcut_platform",
        "cannot create Start Menu shortcut {path} on this platform",
    ),
    (
        "platform_setup.sys.cannot_create_registry_key",
        "cannot create registry key {key} (Windows error {rc})",
    ),
    ("platform_setup.sys.arp_value", "ARP value {name} = {value}"),
    (
        "platform_setup.sys.cannot_write_registry_value",
        "cannot write registry value {name} (Windows error {rc})",
    ),
    ("platform_setup.sys.wrote_arp_value", "wrote ARP value {name}"),
    (
        "platform_setup.sys.deleting_registry_key",
        "deleting registry key {key}",
    ),
    (
        "platform_setup.sys.registry_key_absent",
        "registry key {key} already absent",
    ),
    (
        "platform_setup.sys.cannot_remove_registry_key",
        "cannot remove registry key {key} (Windows error {rc})",
    ),
    (
        "platform_setup.sys.deleted_registry_key",
        "deleted registry key {key}",
    ),
    (
        "platform_setup.sys.cannot_open_service_key",
        "cannot open service registry key {key} (Windows error {rc})",
    ),
    (
        "platform_setup.sys.cannot_read_imagepath",
        "cannot read ImagePath of service {service} (Windows error {rc})",
    ),
    (
        "platform_setup.sys.imagepath_not_string",
        "ImagePath of service {service} is not a string (registry type {kind})",
    ),
    (
        "platform_setup.sys.imagepath_too_long",
        "ImagePath of service {service} is too long",
    ),
    (
        "platform_setup.sys.writing_arp_entry",
        "writing Add/Remove Programs entry for {dir}",
    ),
    (
        "platform_setup.sys.removing_arp_entry",
        "removing Add/Remove Programs entry HKLM\\{key}",
    ),
    (
        "platform_setup.sys.cannot_open_machine_env",
        "cannot open the machine environment (Windows error {rc})",
    ),
    (
        "platform_setup.sys.cannot_read_machine_path",
        "cannot read the machine Path (Windows error {rc}, type {kind})",
    ),
    (
        "platform_setup.sys.cannot_read_machine_path_rc",
        "cannot read the machine Path (Windows error {rc})",
    ),
    (
        "platform_setup.sys.cannot_write_machine_path",
        "cannot write the machine Path (Windows error {rc})",
    ),
    (
        "platform_setup.sys.arp_entry_failed",
        "Add/Remove Programs entry failed: {error}",
    ),
    (
        "platform_setup.sys.arp_entry_written",
        "Add/Remove Programs entry written to HKLM\\{key}",
    ),
    (
        "platform_setup.sys.removing_arp_entry_failed",
        "removing Add/Remove Programs entry failed: {error}",
    ),
    (
        "platform_setup.sys.arp_entry_removed",
        "Add/Remove Programs entry removed from HKLM\\{key}",
    ),
    (
        "platform_setup.sys.program_exited",
        "{program} exited with code {code}",
    ),
    (
        "platform_setup.sys.cannot_start",
        "cannot start {program}: {error}",
    ),
    (
        "platform_setup.sys.service_key_not_found",
        "service {service} registry key not found",
    ),
    (
        "platform_setup.sys.service_image_path",
        "service image path: {path}",
    ),
    (
        "platform_setup.sys.cannot_query_service",
        "cannot query service {service} (exit code {code}): {output}",
    ),
    (
        "platform_setup.sys.cannot_determine_service_state",
        "cannot determine the state of service {service}: {text}",
    ),
    (
        "platform_setup.sys.service_state_code",
        "service state code: {state}",
    ),
    (
        "platform_setup.sys.service_stop_accepted",
        "service {service} stop accepted",
    ),
    (
        "platform_setup.sys.cannot_stop_service",
        "cannot stop service {service} (exit code {code}): {output}",
    ),
    (
        "platform_setup.sys.cannot_list_processes",
        "cannot list processes with tasklist.exe (exit code {code}): {output}",
    ),
    (
        "platform_setup.sys.service_start_accepted",
        "service {service} start accepted",
    ),
    (
        "platform_setup.sys.cannot_start_service",
        "cannot start service {service} (exit code {code}): {output}",
    ),
    (
        "platform_setup.sys.no_running_desktop",
        "no running sql-audit-desktop.exe process found",
    ),
    (
        "platform_setup.sys.cannot_terminate_desktop",
        "cannot terminate running sql-audit-desktop.exe (taskkill exit code {code}): {output}",
    ),
    (
        "platform_setup.sys.desktop_not_found",
        "desktop console not found at {path}",
    ),
    (
        "platform_setup.sys.started_desktop",
        "started desktop console {path} (detached)",
    ),
    (
        "platform_setup.sys.cannot_launch",
        "cannot launch {path}: {error}",
    ),
    // upgrade
    (
        "platform_setup.upgrade.desktop_still_running",
        "[WARN] sql-audit-desktop.exe still running after {seconds}s",
    ),
    (
        "platform_setup.upgrade.desktop_exited",
        "[OK] sql-audit-desktop.exe has exited",
    ),
    (
        "platform_setup.upgrade.renamed_aside",
        "[WARN] {path} is locked; renamed aside to {aside}",
    ),
    (
        "platform_setup.upgrade.left_at",
        "{error}; the {held} is left at {aside} ({rollback})",
    ),
    (
        "platform_setup.upgrade.cannot_read",
        "cannot read {path}: {error}",
    ),
    (
        "platform_setup.upgrade.cannot_copy",
        "cannot copy {name}: {error}",
    ),
    (
        "platform_setup.upgrade.cannot_verify",
        "cannot verify {name}: {error}",
    ),
    (
        "platform_setup.upgrade.sha_mismatch",
        "cannot install {name}: sha256 mismatch of the temporary copy (expected {expected}, got {actual})",
    ),
    (
        "platform_setup.upgrade.staged",
        "[OK] staged {path} (sha256 {expected})",
    ),
    (
        "platform_setup.upgrade.previous_service_started",
        "[OK] previous service started again",
    ),
    (
        "platform_setup.upgrade.cannot_start_previous_service",
        "[WARN] cannot start the previous service: {error}",
    ),
    (
        "platform_setup.upgrade.replaced",
        "[OK] replaced {path}",
    ),
    (
        "platform_setup.upgrade.cannot_replace",
        "cannot replace {path}: {error}",
    ),
    ("platform_setup.upgrade.restored", "[OK] restored {path}"),
    (
        "platform_setup.upgrade.state_new_in_place",
        "the NEW version is in place at {path}",
    ),
    (
        "platform_setup.upgrade.state_missing_new_at",
        "{path} is MISSING; the NEW version is at {aside}",
    ),
    ("platform_setup.upgrade.state_missing", "{path} is MISSING"),
    (
        "platform_setup.upgrade.kept_original",
        "; {state}; the original is kept at {backup} (the only remaining copy)",
    ),
    ("platform_setup.upgrade.kept_none", "; {state}"),
    (
        "platform_setup.upgrade.could_not_restore",
        "could not restore {path}: {error}{kept}",
    ),
    (
        "platform_setup.upgrade.copy_suffix",
        "{first}; copy: {error}",
    ),
    // ui
    (
        "platform_setup.ui.window_title",
        "SQL Audit Platform Setup",
    ),
    ("platform_setup.ui.titlebar", "SQL Audit · platform setup"),
    (
        "platform_setup.ui.http_required",
        "HTTP address is required",
    ),
    (
        "platform_setup.ui.grpc_required",
        "gRPC address is required",
    ),
    (
        "platform_setup.ui.install_dir_required",
        "Install directory is required",
    ),
    (
        "platform_setup.ui.data_dir_required",
        "Data directory is required",
    ),
    (
        "platform_setup.ui.config_invalid",
        "configuration invalid: {error}",
    ),
    (
        "platform_setup.ui.cannot_launch_console",
        "cannot launch console: {error}",
    ),
    (
        "platform_setup.ui.payload_unavailable",
        "the installer payload is not available",
    ),
    (
        "platform_setup.ui.mode_wizard_install",
        "mode: wizard install",
    ),
    (
        "platform_setup.ui.mode_wizard_uninstall",
        "mode: wizard uninstall",
    ),
    (
        "platform_setup.ui.console_url_line",
        "[OK] console URL: {url}",
    ),
    (
        "platform_setup.ui.admin_token_line",
        "[OK] admin token: {path}",
    ),
    (
        "platform_setup.ui.result_success_line",
        "[OK] result: success",
    ),
    (
        "platform_setup.ui.result_failed_line",
        "[FAIL] result: failed",
    ),
    ("platform_setup.ui.fail_line", "[FAIL] {message}"),
    ("platform_setup.ui.welcome_heading", "Welcome"),
    (
        "platform_setup.ui.welcome_text",
        "Install the SQL Audit Platform host on this server: control plane service, desktop console and agent factory",
    ),
    ("platform_setup.ui.service", "Service"),
    ("platform_setup.ui.http_address", "HTTP address"),
    ("platform_setup.ui.grpc_address", "gRPC address"),
    (
        "platform_setup.ui.press_next_host",
        "Press Next to review the host configuration.",
    ),
    ("platform_setup.ui.config_heading", "Configuration"),
    ("platform_setup.ui.install_dir", "Install dir"),
    ("platform_setup.ui.data_dir", "Data dir"),
    ("platform_setup.ui.advertise_url", "Advertise URL"),
    (
        "platform_setup.ui.advertise_hint",
        "Advertise URL is optional — derived from the gRPC address when empty.",
    ),
    ("platform_setup.ui.console", "Console"),
    (
        "platform_setup.ui.open_console_when_finished",
        "Open the console when finished",
    ),
    ("platform_setup.ui.log_file", "Log file"),
    ("platform_setup.ui.open_log", "Open log"),
    ("platform_setup.ui.running", "Running…"),
    ("platform_setup.ui.install_title", "Install"),
    (
        "platform_setup.ui.install_ok",
        "Installation finished. Press Next.",
    ),
    (
        "platform_setup.ui.install_fail",
        "Installation failed. See the output above.",
    ),
    ("platform_setup.ui.uninstall_title", "Uninstall"),
    (
        "platform_setup.ui.uninstall_ok",
        "Uninstall finished. Press Next.",
    ),
    (
        "platform_setup.ui.uninstall_fail",
        "Uninstall failed. See the output above.",
    ),
    ("platform_setup.ui.done_heading", "Done"),
    (
        "platform_setup.ui.done_upgraded_text",
        "An existing SQL Audit Platform installation was upgraded; the control plane service is running.",
    ),
    (
        "platform_setup.ui.done_installed_text",
        "The SQL Audit Platform host is installed and the control plane service is running.",
    ),
    ("platform_setup.ui.upgrade", "Upgrade"),
    (
        "platform_setup.ui.existing_upgraded",
        "existing installation upgraded",
    ),
    ("platform_setup.ui.installed_to", "Installed to"),
    ("platform_setup.ui.console_url", "Console URL"),
    ("platform_setup.ui.admin_token", "Admin token"),
    ("platform_setup.ui.launch_console", "Launch console"),
    (
        "platform_setup.ui.uninstall_hint",
        "To uninstall, open Settings → Apps → Installed apps and remove \"SQL Audit Platform\".",
    ),
    (
        "platform_setup.ui.confirm_uninstall_heading",
        "Uninstall SQL Audit Platform",
    ),
    (
        "platform_setup.ui.confirm_uninstall_text",
        "This removes the control plane service, desktop console, Start Menu shortcut, admin token and Add/Remove Programs entry from this host.",
    ),
    (
        "platform_setup.ui.delete_data_option",
        "Also delete data (database, CA, keys)?",
    ),
    (
        "platform_setup.ui.delete_data_warning",
        "The database, CA and keys in the data directory will be permanently deleted.",
    ),
    (
        "platform_setup.ui.uninstalled_text",
        "The SQL Audit Platform host has been uninstalled.",
    ),
    ("platform_setup.ui.removed_suffix", "{path} (removed)"),
    ("platform_setup.ui.kept_suffix", "{path} (kept)"),
    (
        "platform_setup.ui.confirm_close_install",
        "Installation is running. Close anyway?",
    ),
    (
        "platform_setup.ui.confirm_close_uninstall",
        "Uninstall is running. Close anyway?",
    ),
    ("platform_setup.ui.keep_running", "Keep running"),
    ("platform_setup.ui.close_anyway", "Close anyway"),
    ("platform_setup.ui.setup_failed", "setup failed"),
    ("platform_setup.ui.fatal_title", "SQL Audit Platform Setup"),
    ("platform_setup.ui.cancel", "Cancel"),
    ("platform_setup.ui.back", "Back"),
    ("platform_setup.ui.close", "Close"),
    ("platform_setup.ui.next", "Next"),
    ("platform_setup.ui.uninstall", "Uninstall"),
    // roles / modular install
    (
        "platform_setup.role.transition_unsupported",
        "No se puede cambiar el rol de esta instalación de {current} a {requested}; desinstale primero o use el mismo rol",
    ),
    (
        "platform_setup.validate.server_url_required",
        "La URL del servidor es obligatoria",
    ),
    (
        "platform_setup.validate.server_url_invalid",
        "La URL del servidor debe ser una URL http:// o https:// válida",
    ),
    (
        "platform_setup.validate.server_url_remote_http",
        "HTTP sin cifrar solo se permite para servidores locales (loopback); use https:// para servidores remotos",
    ),
    (
        "platform_setup.validate.public_url_invalid",
        "PUBLIC_URL debe ser una URL http:// o https:// válida",
    ),
    (
        "platform_setup.validate.public_url_tls_required",
        "PUBLIC_URL usa https; indique HTTP_TLS_CERT y HTTP_TLS_KEY",
    ),
    (
        "platform_setup.validate.public_url_required_remote",
        "PUBLIC_URL es obligatoria cuando HTTP_ADDR enlaza una dirección no local",
    ),
    (
        "platform_setup.validate.public_url_https_required",
        "PUBLIC_URL debe ser https cuando HTTP_ADDR enlaza una dirección no local",
    ),
    (
        "platform_setup.validate.http_bind_tls_required",
        "HTTP_ADDR {addr} no es local; indique HTTP_TLS_CERT y HTTP_TLS_KEY o enlace 127.0.0.1",
    ),
    (
        "platform_setup.validate.http_hosts_invalid",
        "Host HTTP inválido: {value}",
    ),
    (
        "platform_setup.validate.ca_cert_unreadable",
        "No se puede leer el certificado CA: {path}",
    ),
    (
        "platform_setup.validate.tls_pair_required",
        "El certificado y la clave TLS HTTP deben indicarse juntos",
    ),
    (
        "platform_setup.validate.tls_cert_unreadable",
        "No se puede leer el certificado TLS: {path}",
    ),
    (
        "platform_setup.validate.tls_key_unreadable",
        "No se puede leer la clave TLS: {path}",
    ),
    (
        "platform_setup.validate.tls_cert_invalid",
        "Certificado TLS no válido (use PEM o DER .cer/.crt): {path}",
    ),
    (
        "platform_setup.validate.tls_key_not_pem",
        "La clave TLS debe estar en formato PEM: {path}",
    ),
    (
        "platform_setup.validate.tls_pkcs12_unsupported",
        "Paquete PKCS#12 no soportado; exporte el certificado y la clave como PEM",
    ),
    (
        "platform_setup.validate.invalid_timezone",
        "Zona horaria IANA inválida: {value}",
    ),
    (
        "platform_setup.core.config_install_role",
        "rol: role={role} SERVER_URL={server_url} CA_CERT={ca_cert} PUBLIC_URL={public_url} HTTP_TLS_CERT={tls_cert} HTTP_TLS_KEY={tls_key} HTTP_HOSTS={http_hosts} CLIENT_CA_CERT={client_ca} PLATFORM_TIMEZONE={timezone}",
    ),
    (
        "platform_setup.core.config_uninstall_role",
        "rol: {role}",
    ),
    (
        "platform_setup.core.role_recorded",
        "[OK] rol de instalación {role} registrado en {path}",
    ),
    (
        "platform_setup.core.role_write_failed",
        "no se pudo guardar el rol de instalación en {path}: {error}",
    ),
    (
        "platform_setup.core.client_config_written",
        "[OK] configuración del cliente escrita en {path} para {url}",
    ),
    (
        "platform_setup.core.cannot_write_client_config",
        "no se pudo escribir la configuración del cliente {path}: {error}",
    ),
    (
        "platform_setup.core.client_ca_copied",
        "[OK] certificado CA copiado {src} -> {dst}",
    ),
    (
        "platform_setup.core.client_ca_removed",
        "[OK] certificado CA del servidor eliminado {path}",
    ),
    (
        "platform_setup.core.cannot_copy_client_ca",
        "no se pudo copiar el certificado CA {src} -> {dst}: {error}",
    ),
    (
        "platform_setup.core.copied_server_files",
        "[OK] controld.exe copiado a {dir}",
    ),
    (
        "platform_setup.core.copied_client_files",
        "[OK] ejecutables de escritorio y TUI copiados a {dir}",
    ),
    (
        "platform_setup.core.tls_cert_converted",
        "[OK] certificado TLS DER convertido a PEM en {dst} (origen {src})",
    ),
    (
        "platform_setup.core.cannot_write_tls_cert",
        "no se pudo escribir el certificado TLS administrado {path}: {error}",
    ),
    (
        "platform_setup.core.cannot_write_tls_key",
        "no se pudo escribir la clave TLS administrada {path}: {error}",
    ),
    (
        "platform_setup.core.tls_managed",
        "[OK] certificado y clave TLS del portal en rutas administradas ({cert}, {key}); reemplace esos archivos o suba un certificado nuevo en Ajustes para renovarlo sin reinstalar",
    ),
    (
        "platform_setup.core.tls_rollback_failed",
        "no se pudo restaurar un archivo TLS anterior: {error}",
    ),
    (
        "platform_setup.core.firewall_added",
        "[OK] regla de firewall de Windows creada para el puerto TCP {port} ({name})",
    ),
    (
        "platform_setup.core.firewall_failed",
        "[WARN] no se pudo crear la regla de firewall para el puerto TCP {port}: {error}",
    ),
    (
        "platform_setup.core.firewall_skipped_platform",
        "[INFO] regla de firewall omitida en esta plataforma",
    ),
    (
        "platform_setup.core.timezone_applied",
        "[OK] zona horaria de la plataforma aplicada: {timezone}",
    ),
    (
        "platform_setup.core.timezone_failed",
        "[WARN] no se pudo aplicar la zona horaria {timezone}: {error}",
    ),
    (
        "platform_setup.core.timezone_token_missing",
        "[WARN] no se pudo aplicar la zona horaria: falta el token de administrador en {path}",
    ),
    (
        "platform_setup.core.client_config_removed",
        "[OK] configuración del cliente eliminada {path}",
    ),
    (
        "platform_setup.core.server_leaves_appdata",
        "[INFO] la desinstalación del servidor no modifica los archivos del perfil de usuario",
    ),
    (
        "platform_setup.core.client_data_untouched",
        "[INFO] la desinstalación del cliente no modifica el directorio de datos {dir}",
    ),
    (
        "platform_setup.quiet.role",
        "rol: {role}",
    ),
    (
        "platform_setup.quiet.server_url",
        "URL del servidor: {url}",
    ),
    (
        "platform_setup.quiet.client_config",
        "configuración del servidor: {path}",
    ),
    (
        "platform_setup.ui.role",
        "Rol de instalación",
    ),
    (
        "platform_setup.ui.role_full",
        "Completo (servidor + cliente de escritorio)",
    ),
    (
        "platform_setup.ui.role_server",
        "Solo servidor",
    ),
    (
        "platform_setup.ui.role_client",
        "Solo cliente de escritorio",
    ),
    (
        "platform_setup.ui.server_url",
        "URL del servidor",
    ),
    (
        "platform_setup.ui.ca_cert",
        "Certificado CA (opcional)",
    ),
    (
        "platform_setup.ui.http_tls_cert",
        "Certificado TLS HTTP (opcional)",
    ),
    (
        "platform_setup.ui.http_tls_key",
        "Clave TLS HTTP (opcional)",
    ),
    (
        "platform_setup.ui.http_tls_hosts",
        "Hosts permitidos (opcional)",
    ),
    (
        "platform_setup.ui.public_url",
        "URL pública del portal (opcional)",
    ),
    (
        "platform_setup.ui.http_hosts",
        "Hosts HTTP permitidos (opcional)",
    ),
    (
        "platform_setup.ui.client_ca_cert",
        "CA de confianza para clientes (opcional)",
    ),
    (
        "platform_setup.ui.platform_timezone",
        "Zona horaria",
    ),
    (
        "platform_setup.ui.platform_timezone_hint",
        "Elija una zona de la lista; «Mantener la actual» conserva la configuración existente.",
    ),
    (
        "platform_setup.ui.timezone_keep_current",
        "Mantener la actual",
    ),
    (
        "platform_setup.ui.timezone_filter_placeholder",
        "Filtrar zonas horarias…",
    ),
    (
        "platform_setup.ui.timezone_no_matches",
        "Sin coincidencias",
    ),
    ("platform_setup.ui.browse", "Examinar…"),
    (
        "platform_setup.ui.browse_dialog_title",
        "Seleccionar archivo",
    ),
    (
        "platform_setup.ui.browse_failed",
        "No se pudo abrir el selector de archivos: {error}",
    ),
    (
        "platform_setup.ui.browse_unavailable",
        "El selector de archivos solo está disponible en Windows",
    ),
    (
        "platform_setup.ui.server_url_info",
        "URL del servidor de SQL Audit, por ejemplo https://servidor (puerto 443 implícito) o http://127.0.0.1:8080 para un servidor local.",
    ),
    (
        "platform_setup.ui.ca_cert_info",
        "Archivo PEM de la CA del servidor que se copia al perfil del usuario como server-ca.pem; déjelo vacío si el servidor usa una CA pública.",
    ),
    (
        "platform_setup.ui.http_address_info",
        "Dirección y puerto donde la consola escucha HTTP/HTTPS, por ejemplo 127.0.0.1:8080 o 0.0.0.0:443.",
    ),
    (
        "platform_setup.ui.grpc_address_info",
        "Dirección y puerto del servicio gRPC para agentes, por ejemplo 0.0.0.0:9443.",
    ),
    (
        "platform_setup.ui.install_dir_info",
        "Carpeta donde se instalan los binarios de la plataforma.",
    ),
    (
        "platform_setup.ui.data_dir_info",
        "Carpeta de datos de la plataforma: base de datos, CA, certificados y claves.",
    ),
    (
        "platform_setup.ui.advertise_info",
        "Dirección que los agentes usan para conectarse al control plane; si queda vacía se deriva de la dirección gRPC.",
    ),
    (
        "platform_setup.ui.public_url_info",
        "URL externa completa del portal, por ejemplo https://sql-audit.empresa.com (puerto 443 implícito). Obligatoria para acceso por red.",
    ),
    (
        "platform_setup.ui.tls_cert_info",
        "Certificado TLS del servidor en PEM (cadena completa) o DER .cer/.crt; debe ir junto con la clave. Se copia a la carpeta de datos como portal-tls.crt.",
    ),
    (
        "platform_setup.ui.tls_key_info",
        "Clave privada TLS del servidor en formato PEM. Se copia a la carpeta de datos como portal-tls.key con ACL restringida.",
    ),
    (
        "platform_setup.ui.tls_hosts_info",
        "Nombres de host o IPs permitidos en el certificado HTTP/HTTPS, separados por comas (opcional).",
    ),
    (
        "platform_setup.ui.client_ca_cert_info",
        "Bundle PEM de CA de confianza para que los clientes verifiquen el servidor (opcional con CA pública).",
    ),
    (
        "platform_setup.ui.timezone_info",
        "Zona horaria IANA de la plataforma; seleccione una de la lista o «Mantener la actual» para no cambiar la configuración existente.",
    ),
    (
        "platform_setup.ui.server_url_hint",
        "https://servidor (puerto 443 implícito) o http://127.0.0.1:8080 para un servidor local",
    ),
    (
        "platform_setup.ui.ca_cert_hint",
        "Archivo PEM opcional que se copia al perfil del usuario como server-ca.pem.",
    ),
    (
        "platform_setup.ui.role_line",
        "[OK] rol de instalación: {role}",
    ),
    (
        "platform_setup.ui.server_url_line",
        "[OK] URL del servidor: {url}",
    ),
    (
        "platform_setup.ui.client_config_line",
        "[OK] configuración del servidor: {path}",
    ),
    (
        "platform_setup.ui.tls_hint",
        "HTTPS opcional para la consola del servidor; el certificado y la clave van juntos.",
    ),
    (
        "platform_setup.ui.public_url_hint",
        "URL pública del portal, por ejemplo https://sql-audit.empresa.com (puerto 443 implícito). Obligatoria para acceso por red.",
    ),
    (
        "platform_setup.ui.server_url_required",
        "La URL del servidor es obligatoria",
    ),
    (
        "platform_setup.ui.tls_pair_required",
        "El certificado y la clave TLS HTTP deben indicarse juntos",
    ),
    (
        "platform_setup.ui.done_installed_client_text",
        "El cliente de escritorio quedó instalado y configurado para conectarse al servidor.",
    ),
    (
        "platform_setup.ui.done_installed_server_text",
        "El servidor SQL Audit Platform quedó instalado y el servicio del plano de control está en ejecución.",
    ),
    (
        "platform_setup.ui.done_upgraded_client_text",
        "Se actualizó una instalación existente del cliente de escritorio.",
    ),
    (
        "platform_setup.ui.done_upgraded_server_text",
        "Se actualizó una instalación existente; el servicio del plano de control está en ejecución.",
    ),
    (
        "platform_setup.ui.confirm_uninstall_text_server",
        "Esto elimina el servicio del plano de control, los datos administrados por el instalador y el registro de desinstalación de este servidor.",
    ),
    (
        "platform_setup.ui.confirm_uninstall_text_client",
        "Esto elimina los accesos directos, el cliente de escritorio, la configuración del servidor y el registro de desinstalación de este cliente.",
    ),
    (
        "platform_setup.ui.client_data_untouched",
        "El cliente no modifica el directorio de datos.",
    ),
];

pub static EN: &[(&str, &str)] = &[
    // api base
    (
        "platform_setup.core.api_base_written",
        "[OK] API base {url} written to {path}",
    ),
    (
        "platform_setup.core.cannot_write_api_base",
        "cannot write API base file {path}: {error}",
    ),
    (
        "platform_setup.core.removed_api_base",
        "[OK] removed API base file {path}",
    ),
    // args
    ("platform_setup.args.unrecognised", "<unrecognised>"),
    (
        "platform_setup.args.unknown_option",
        "unknown or incomplete option: {name}",
    ),
    ("platform_setup.args.unknown_variable", "unknown variable: {key}"),
    (
        "platform_setup.args.launch_invalid",
        "LAUNCH must be 0 or 1, got {value}",
    ),
    (
        "platform_setup.args.value_empty",
        "{key} must not be empty",
    ),
    (
        "platform_setup.args.unrecognised_argument",
        "unrecognised argument: {arg}",
    ),
    (
        "platform_setup.args.usage",
        "Usage: sqlaudit-platform-setup [/quiet | --quiet | -quiet] [/installdir=<dir>] [/datadir=<dir>] [/role=full|server|client | /server | /client] [/extract=<dir>] [/uninstall] [/keepdata] [KEY=VALUE ...] [--lang es|en]\n\n  /quiet, /q, /silent   install or uninstall without a window (unattended mode)\n  /installdir=<dir>     installation directory\n  /datadir=<dir>        data directory\n  /role=full|server|client  installed role (also ROLE=full|server|client)\n  /server, /client      shortcuts for /role=server and /role=client\n  /extract=<dir>        extract the payload into <dir> and exit\n  /uninstall            uninstall the platform\n  /keepdata             with /uninstall: keep the data directory\n  --help                show this help and exit\n  --lang es|en          interface language (default es)\n  SQLAUDIT_LANG         environment variable; --lang takes priority\n\n  Direct TLS: HTTP_TLS_CERT and HTTP_TLS_KEY are validated and copied to the\n  managed paths <DATA_DIR>\\portal-tls.crt and <DATA_DIR>\\portal-tls.key (key\n  ACL restricted to current user, Administrators and SYSTEM). To renew the\n  certificate, replace those files or upload it in Settings; the service reloads\n  it without reinstalling.\n\nVariables: HTTP_ADDR, GRPC_ADDR, ADVERTISE_ADDR, INSTALL_DIR, DATA_DIR, LAUNCH,\n  SERVER_URL and CA_CERT (client); PUBLIC_URL, HTTP_HOSTS, HTTP_TLS_CERT,\n  HTTP_TLS_KEY, CLIENT_CA_CERT and PLATFORM_TIMEZONE (server/full).\n",
    ),
    (
        "platform_setup.args.role_invalid",
        "invalid role: {value} (use full, server or client)",
    ),
    // main
    ("platform_setup.log.title", "SQL Audit Platform Setup"),
    (
        "platform_setup.main.elevation_handoff_failed",
        "elevation handoff failed: {error}",
    ),
    ("platform_setup.main.args_logged", "args: {args}"),
    (
        "platform_setup.main.invalid_args_log",
        "invalid arguments: {error}",
    ),
    (
        "platform_setup.main.extracting_payload",
        "extracting payload to {dir}",
    ),
    (
        "platform_setup.main.payload_extracted",
        "payload extracted to {dir}",
    ),
    (
        "platform_setup.main.elevated_relaunch_exited",
        "elevated relaunch exited with code {code}",
    ),
    (
        "platform_setup.main.prefixed_error",
        "sqlaudit-platform-setup: {error}",
    ),
    // elevate
    (
        "platform_setup.elevate.handoff_failed",
        "cannot create elevation handoff file: {error}",
    ),
    // payload
    (
        "platform_setup.payload.missing",
        "This setup has no payload — it is the bare stub. Download the real installer from the SQL Audit console (Instances -> Prepare agent -> Download installer).",
    ),
    (
        "platform_setup.payload.truncated",
        "The platform payload is truncated or corrupt — rebuild the installer with the packaging script",
    ),
    (
        "platform_setup.payload.read_failed",
        "cannot read the installer: {error}",
    ),
    ("platform_setup.payload.bad_zip", "bad payload zip: {error}"),
    (
        "platform_setup.payload.archive",
        "payload archive: {entries} entries -> {dir}",
    ),
    (
        "platform_setup.payload.unsafe_path",
        "unsafe path in payload: {path}",
    ),
    (
        "platform_setup.payload.dir",
        "payload dir: {path} ({size} bytes) -> {target}",
    ),
    (
        "platform_setup.payload.cannot_create_dir",
        "cannot create payload dir {dir}: {error}",
    ),
    (
        "platform_setup.payload.entry",
        "payload entry: {path} ({size} bytes) -> {target}",
    ),
    (
        "platform_setup.payload.cannot_create",
        "cannot create {path}: {error}",
    ),
    (
        "platform_setup.payload.cannot_extract",
        "cannot extract {path}: {error}",
    ),
    // quiet
    ("platform_setup.quiet.mode_install", "mode: /quiet install"),
    (
        "platform_setup.quiet.mode_uninstall",
        "mode: /quiet /uninstall",
    ),
    ("platform_setup.quiet.result_success", "result: success"),
    ("platform_setup.quiet.result_failed", "result: failed"),
    (
        "platform_setup.quiet.removing_temp_payload",
        "removing temp payload dir {dir}",
    ),
    ("platform_setup.quiet.console_url", "console URL: {url}"),
    ("platform_setup.quiet.admin_token", "admin token: {path}"),
    ("platform_setup.quiet.launched", "launched {path}"),
    (
        "platform_setup.quiet.launch_failed",
        "could not launch console: {error}",
    ),
    (
        "platform_setup.quiet.prefixed_error",
        "sqlaudit-platform-setup: {message}",
    ),
    // core
    (
        "platform_setup.core.config_install",
        "config: HTTP_ADDR={http} GRPC_ADDR={grpc} INSTALL_DIR={install} DATA_DIR={data} ADVERTISE_ADDR={advertise} LAUNCH={launch}",
    ),
    (
        "platform_setup.core.config_uninstall",
        "config: INSTALL_DIR={install} DATA_DIR={data} KEEP_DATA={keep}",
    ),
    (
        "platform_setup.core.payload_read_failed",
        "payload read failed: {message}",
    ),
    ("platform_setup.core.payload_bytes", "payload: {bytes} bytes"),
    (
        "platform_setup.core.cannot_create_temp_dir",
        "cannot create temp dir: {error}",
    ),
    (
        "platform_setup.core.extracting_payload",
        "extracting payload to {dir}",
    ),
    (
        "platform_setup.core.payload_missing",
        "payload is missing {required}",
    ),
    (
        "platform_setup.core.payload_extracted",
        "payload extracted to {dir}",
    ),
    (
        "platform_setup.core.cannot_create_dir",
        "cannot create {dir}: {error}",
    ),
    (
        "platform_setup.core.cannot_copy",
        "cannot copy {src} -> {dst}: {message}",
    ),
    (
        "platform_setup.core.copied",
        "copied {src} -> {dst} ({bytes} bytes)",
    ),
    (
        "platform_setup.core.cannot_copy_to",
        "cannot copy {src} to {dst}: {error}",
    ),
    (
        "platform_setup.core.copy_failed_log",
        "{src} -> {dst}: {error}",
    ),
    ("platform_setup.core.cmd_line", "[CMD] {command}"),
    (
        "platform_setup.core.cannot_start",
        "cannot start {program}: {error}",
    ),
    ("platform_setup.core.fail_line", "[FAIL] {message}"),
    (
        "platform_setup.core.cannot_wait",
        "cannot wait for {program}: {error}",
    ),
    (
        "platform_setup.core.exited_with_code_fail",
        "[FAIL] {program} exited with code {code}",
    ),
    (
        "platform_setup.core.process_failed",
        "{program} {sub} failed with exit code {code}",
    ),
    (
        "platform_setup.core.exited_with_code_ok",
        "[OK] {program} exited with code {code}",
    ),
    (
        "platform_setup.core.out_stderr",
        "[OUT] stderr: {line}",
    ),
    ("platform_setup.core.out", "[OUT] {line}"),
    (
        "platform_setup.core.service_stopped_absent",
        "[OK] service {service} stopped after {seconds}s (service absent)",
    ),
    (
        "platform_setup.core.service_stopped",
        "[OK] service {service} stopped after {seconds}s",
    ),
    (
        "platform_setup.core.service_stop_timeout",
        "the {service} service did not stop within 20 seconds; stop it manually and run setup again",
    ),
    (
        "platform_setup.core.service_stop_timeout_line",
        "[FAIL] {message} (waited {seconds}s)",
    ),
    (
        "platform_setup.core.service_decision_absent",
        "[INFO] service decision: absent (no existing {service} service)",
    ),
    (
        "platform_setup.core.service_decision_foreign",
        "[FAIL] service decision: foreign service {service} binPath={bin}",
    ),
    (
        "platform_setup.core.service_foreign_error",
        "service {service} already exists but its binary is not under {dir} (binPath: {bin}); remove or rename the conflicting service first",
    ),
    (
        "platform_setup.core.service_decision_already_stopped",
        "[INFO] service decision: owned service {service} is already stopped (binPath: {bin})",
    ),
    (
        "platform_setup.core.existing_service_already_stopped",
        "[OK] existing control plane service {service} is already stopped",
    ),
    (
        "platform_setup.core.service_decision_stop_pending",
        "[INFO] service decision: owned service {service} stop pending (binPath: {bin})",
    ),
    (
        "platform_setup.core.waiting_service_stop",
        "[OK] waiting for existing control plane service {service} to stop",
    ),
    (
        "platform_setup.core.existing_service_stopped",
        "[OK] existing control plane service {service} stopped",
    ),
    (
        "platform_setup.core.service_decision_stop",
        "[INFO] service decision: owned service {service} running (binPath: {bin}); stopping",
    ),
    (
        "platform_setup.core.stopping_service",
        "[OK] stopping existing control plane service {service}",
    ),
    (
        "platform_setup.core.existing_install_files",
        "[INFO] existing installation files found in {dir}",
    ),
    (
        "platform_setup.core.terminated_desktop",
        "[OK] terminated running sql-audit-desktop.exe",
    ),
    (
        "platform_setup.core.no_running_desktop",
        "[INFO] no running sql-audit-desktop.exe process",
    ),
    (
        "platform_setup.core.legacy_skipped_dir",
        "[WARN] skipped legacy data directory {path}: {error}",
    ),
    (
        "platform_setup.core.legacy_skipped_target",
        "[WARN] skipped legacy data target {path}: {error}",
    ),
    (
        "platform_setup.core.legacy_skipped_entry",
        "[WARN] skipped legacy data entry in {path}: {error}",
    ),
    (
        "platform_setup.core.legacy_skipped_entry_simple",
        "[WARN] skipped legacy data entry {path}: {error}",
    ),
    (
        "platform_setup.core.legacy_migrated_file",
        "[OK] migrated legacy data file {from} -> {to} ({bytes} bytes)",
    ),
    (
        "platform_setup.core.legacy_skipped_file",
        "[WARN] skipped legacy data file {path}: {error}",
    ),
    (
        "platform_setup.core.legacy_skipped_non_regular",
        "[WARN] skipped legacy data entry {path} (not a regular file)",
    ),
    (
        "platform_setup.core.legacy_not_needed",
        "[INFO] legacy data migration not needed (new_has_db={new_db}, legacy_has_db={legacy_db})",
    ),
    (
        "platform_setup.core.legacy_migrating",
        "[OK] migrating legacy data from {source} to {target}",
    ),
    (
        "platform_setup.core.legacy_migration_summary",
        "[WARN] legacy data migration finished with {copied} copied, {skipped} skipped",
    ),
    (
        "platform_setup.core.legacy_migration_copied",
        "[OK] legacy data migration copied {count} file(s)",
    ),
    (
        "platform_setup.core.cannot_read_path",
        "cannot read {path}: {error}",
    ),
    ("platform_setup.core.not_shortcut", "{path} is not a shortcut"),
    (
        "platform_setup.core.cannot_write_path",
        "cannot write {path}: {error}",
    ),
    (
        "platform_setup.core.start_menu_shortcut_created",
        "[OK] Start Menu shortcut created at {path}",
    ),
    (
        "platform_setup.core.tui_shortcut_failed",
        "[WARN] terminal panel shortcut not created: {error}",
    ),
    (
        "platform_setup.core.tui_command_available",
        "[OK] sqlaudit-tui is available from new terminals",
    ),
    (
        "platform_setup.core.tui_command_failed",
        "[WARN] sqlaudit-tui command not added: {error}",
    ),
    ("platform_setup.core.warn_message", "[WARN] {message}"),
    (
        "platform_setup.core.command_folder_used",
        "[INFO] the command folder is still used; PATH is unchanged",
    ),
    (
        "platform_setup.core.path_entry_not_removed",
        "[WARN] PATH entry not removed: {error}",
    ),
    (
        "platform_setup.core.starting_install",
        "... starting platform install",
    ),
    (
        "platform_setup.core.installing_to",
        "[INFO] Installing SQL Audit Platform to {dir}",
    ),
    (
        "platform_setup.core.upgrading_existing",
        "[OK] upgrading existing installation in {dir}",
    ),
    (
        "platform_setup.core.copied_platform_files",
        "[OK] copied controld.exe, sql-audit-desktop.exe and sqlaudit-tui.exe to {dir}",
    ),
    (
        "platform_setup.core.no_agent_factory",
        "[WARN] payload has no agent factory binaries for {dir}",
    ),
    (
        "platform_setup.core.copied_agent_factory",
        "[OK] copied agent factory binaries to {dir}",
    ),
    (
        "platform_setup.core.service_installed",
        "[OK] control plane service installed and running",
    ),
    (
        "platform_setup.core.admin_token_missing",
        "admin token not found at {path}",
    ),
    (
        "platform_setup.core.copying_token",
        "copying admin token {src} -> {dst}",
    ),
    (
        "platform_setup.core.cannot_read_token",
        "cannot read admin token {path}: {error}",
    ),
    (
        "platform_setup.core.cannot_replace_token",
        "cannot replace admin token {path}: {error}",
    ),
    (
        "platform_setup.core.cannot_copy_token",
        "cannot copy admin token from {src} to {dst}: {error}",
    ),
    (
        "platform_setup.core.token_copied",
        "[OK] admin token copied to {path} (ACL: current user, Administrators, SYSTEM)",
    ),
    (
        "platform_setup.core.cannot_locate_setup",
        "cannot locate this setup executable: {error}",
    ),
    (
        "platform_setup.core.setup_already_at",
        "setup executable already at {path}; skipping copy",
    ),
    (
        "platform_setup.core.setup_available_uninstall",
        "[OK] setup available at {path} for uninstall",
    ),
    (
        "platform_setup.core.arp_skipped",
        "[OK] Add/Remove Programs entry skipped (SQLAUDIT_SETUP_NO_ELEVATE)",
    ),
    (
        "platform_setup.core.writing_arp",
        "[INFO] writing Add/Remove Programs entry HKLM\\{key}",
    ),
    (
        "platform_setup.core.registered_arp",
        "[OK] registered Add/Remove Programs entry HKLM\\{key}",
    ),
    (
        "platform_setup.core.cannot_remove",
        "cannot remove {path}: {error}",
    ),
    (
        "platform_setup.core.unsafe_remove",
        "refusing to remove unsafe directory: {path}",
    ),
    (
        "platform_setup.core.self_delete_cmd",
        "[CMD] cmd.exe /C {cmd}",
    ),
    (
        "platform_setup.core.self_delete_info",
        "[INFO] self-delete command runs detached after setup exits; its output and exit code are not captured",
    ),
    (
        "platform_setup.core.self_delete_started",
        "[OK] self-delete command started (detached)",
    ),
    (
        "platform_setup.core.cannot_schedule_removal",
        "cannot schedule removal of {path}: {error}",
    ),
    (
        "platform_setup.core.self_delete_not_needed",
        "[INFO] self-delete is not needed on this platform",
    ),
    (
        "platform_setup.core.install_dir_already_removed",
        "[OK] install directory already removed: {dir}",
    ),
    ("platform_setup.core.removed_path", "[OK] removed {path}"),
    (
        "platform_setup.core.scheduled_install_dir_removal",
        "[OK] scheduled removal of install directory {dir}",
    ),
    (
        "platform_setup.core.cannot_remove_install_dir",
        "cannot remove install directory {dir}: {error}",
    ),
    (
        "platform_setup.core.removed_install_dir",
        "[OK] removed install directory {dir}",
    ),
    (
        "platform_setup.core.starting_uninstall",
        "... starting platform uninstall",
    ),
    (
        "platform_setup.core.service_removed",
        "[OK] control plane service removed",
    ),
    (
        "platform_setup.core.service_not_found",
        "[WARN] {path} not found; skipping service removal",
    ),
    (
        "platform_setup.core.removed_start_menu_shortcut",
        "[OK] removed Start Menu shortcut {path}",
    ),
    (
        "platform_setup.core.removed_admin_token",
        "[OK] removed admin token {path}",
    ),
    (
        "platform_setup.core.removed_empty_token_dir",
        "[OK] removed empty token directory {path}",
    ),
    (
        "platform_setup.core.removing_arp",
        "[INFO] removing Add/Remove Programs entry HKLM\\{key}",
    ),
    (
        "platform_setup.core.removed_arp",
        "[OK] removed Add/Remove Programs entry HKLM\\{key}",
    ),
    (
        "platform_setup.core.kept_data_dir",
        "[OK] kept data directory {dir}",
    ),
    (
        "platform_setup.core.cannot_remove_data_dir",
        "cannot remove data directory {dir}: {error}",
    ),
    (
        "platform_setup.core.removed_data_dir",
        "[OK] removed data directory {dir}",
    ),
    (
        "platform_setup.core.data_dir_already_removed",
        "[OK] data directory already removed: {dir}",
    ),
    // sys
    (
        "platform_setup.sys.appdata_not_set",
        "APPDATA is not set; cannot locate the user profile",
    ),
    (
        "platform_setup.sys.cannot_determine_user",
        "cannot determine the current user: {error}",
    ),
    (
        "platform_setup.sys.cannot_determine_user_acl",
        "cannot determine the current user for the token ACL",
    ),
    (
        "platform_setup.sys.icacls_failed",
        "icacls.exe failed on {path} (exit code {code}): {output}",
    ),
    (
        "platform_setup.sys.token_acl_restricted",
        "restricted token ACL on {path}",
    ),
    (
        "platform_setup.sys.cannot_create_dir",
        "cannot create {dir}: {error}",
    ),
    (
        "platform_setup.sys.cannot_create_shortcut",
        "cannot create Start Menu shortcut {path} (exit code {code}): {output}",
    ),
    (
        "platform_setup.sys.shortcut_not_created",
        "Start Menu shortcut was not created at {path}",
    ),
    (
        "platform_setup.sys.shortcut_verified",
        "Start Menu shortcut verified at {path}",
    ),
    (
        "platform_setup.sys.cannot_create_shortcut_platform",
        "cannot create Start Menu shortcut {path} on this platform",
    ),
    (
        "platform_setup.sys.cannot_create_registry_key",
        "cannot create registry key {key} (Windows error {rc})",
    ),
    ("platform_setup.sys.arp_value", "ARP value {name} = {value}"),
    (
        "platform_setup.sys.cannot_write_registry_value",
        "cannot write registry value {name} (Windows error {rc})",
    ),
    ("platform_setup.sys.wrote_arp_value", "wrote ARP value {name}"),
    (
        "platform_setup.sys.deleting_registry_key",
        "deleting registry key {key}",
    ),
    (
        "platform_setup.sys.registry_key_absent",
        "registry key {key} already absent",
    ),
    (
        "platform_setup.sys.cannot_remove_registry_key",
        "cannot remove registry key {key} (Windows error {rc})",
    ),
    (
        "platform_setup.sys.deleted_registry_key",
        "deleted registry key {key}",
    ),
    (
        "platform_setup.sys.cannot_open_service_key",
        "cannot open service registry key {key} (Windows error {rc})",
    ),
    (
        "platform_setup.sys.cannot_read_imagepath",
        "cannot read ImagePath of service {service} (Windows error {rc})",
    ),
    (
        "platform_setup.sys.imagepath_not_string",
        "ImagePath of service {service} is not a string (registry type {kind})",
    ),
    (
        "platform_setup.sys.imagepath_too_long",
        "ImagePath of service {service} is too long",
    ),
    (
        "platform_setup.sys.writing_arp_entry",
        "writing Add/Remove Programs entry for {dir}",
    ),
    (
        "platform_setup.sys.removing_arp_entry",
        "removing Add/Remove Programs entry HKLM\\{key}",
    ),
    (
        "platform_setup.sys.cannot_open_machine_env",
        "cannot open the machine environment (Windows error {rc})",
    ),
    (
        "platform_setup.sys.cannot_read_machine_path",
        "cannot read the machine Path (Windows error {rc}, type {kind})",
    ),
    (
        "platform_setup.sys.cannot_read_machine_path_rc",
        "cannot read the machine Path (Windows error {rc})",
    ),
    (
        "platform_setup.sys.cannot_write_machine_path",
        "cannot write the machine Path (Windows error {rc})",
    ),
    (
        "platform_setup.sys.arp_entry_failed",
        "Add/Remove Programs entry failed: {error}",
    ),
    (
        "platform_setup.sys.arp_entry_written",
        "Add/Remove Programs entry written to HKLM\\{key}",
    ),
    (
        "platform_setup.sys.removing_arp_entry_failed",
        "removing Add/Remove Programs entry failed: {error}",
    ),
    (
        "platform_setup.sys.arp_entry_removed",
        "Add/Remove Programs entry removed from HKLM\\{key}",
    ),
    (
        "platform_setup.sys.program_exited",
        "{program} exited with code {code}",
    ),
    (
        "platform_setup.sys.cannot_start",
        "cannot start {program}: {error}",
    ),
    (
        "platform_setup.sys.service_key_not_found",
        "service {service} registry key not found",
    ),
    (
        "platform_setup.sys.service_image_path",
        "service image path: {path}",
    ),
    (
        "platform_setup.sys.cannot_query_service",
        "cannot query service {service} (exit code {code}): {output}",
    ),
    (
        "platform_setup.sys.cannot_determine_service_state",
        "cannot determine the state of service {service}: {text}",
    ),
    (
        "platform_setup.sys.service_state_code",
        "service state code: {state}",
    ),
    (
        "platform_setup.sys.service_stop_accepted",
        "service {service} stop accepted",
    ),
    (
        "platform_setup.sys.cannot_stop_service",
        "cannot stop service {service} (exit code {code}): {output}",
    ),
    (
        "platform_setup.sys.cannot_list_processes",
        "cannot list processes with tasklist.exe (exit code {code}): {output}",
    ),
    (
        "platform_setup.sys.service_start_accepted",
        "service {service} start accepted",
    ),
    (
        "platform_setup.sys.cannot_start_service",
        "cannot start service {service} (exit code {code}): {output}",
    ),
    (
        "platform_setup.sys.no_running_desktop",
        "no running sql-audit-desktop.exe process found",
    ),
    (
        "platform_setup.sys.cannot_terminate_desktop",
        "cannot terminate running sql-audit-desktop.exe (taskkill exit code {code}): {output}",
    ),
    (
        "platform_setup.sys.desktop_not_found",
        "desktop console not found at {path}",
    ),
    (
        "platform_setup.sys.started_desktop",
        "started desktop console {path} (detached)",
    ),
    (
        "platform_setup.sys.cannot_launch",
        "cannot launch {path}: {error}",
    ),
    // upgrade
    (
        "platform_setup.upgrade.desktop_still_running",
        "[WARN] sql-audit-desktop.exe still running after {seconds}s",
    ),
    (
        "platform_setup.upgrade.desktop_exited",
        "[OK] sql-audit-desktop.exe has exited",
    ),
    (
        "platform_setup.upgrade.renamed_aside",
        "[WARN] {path} is locked; renamed aside to {aside}",
    ),
    (
        "platform_setup.upgrade.left_at",
        "{error}; the {held} is left at {aside} ({rollback})",
    ),
    (
        "platform_setup.upgrade.cannot_read",
        "cannot read {path}: {error}",
    ),
    (
        "platform_setup.upgrade.cannot_copy",
        "cannot copy {name}: {error}",
    ),
    (
        "platform_setup.upgrade.cannot_verify",
        "cannot verify {name}: {error}",
    ),
    (
        "platform_setup.upgrade.sha_mismatch",
        "cannot install {name}: sha256 mismatch of the temporary copy (expected {expected}, got {actual})",
    ),
    (
        "platform_setup.upgrade.staged",
        "[OK] staged {path} (sha256 {expected})",
    ),
    (
        "platform_setup.upgrade.previous_service_started",
        "[OK] previous service started again",
    ),
    (
        "platform_setup.upgrade.cannot_start_previous_service",
        "[WARN] cannot start the previous service: {error}",
    ),
    (
        "platform_setup.upgrade.replaced",
        "[OK] replaced {path}",
    ),
    (
        "platform_setup.upgrade.cannot_replace",
        "cannot replace {path}: {error}",
    ),
    ("platform_setup.upgrade.restored", "[OK] restored {path}"),
    (
        "platform_setup.upgrade.state_new_in_place",
        "the NEW version is in place at {path}",
    ),
    (
        "platform_setup.upgrade.state_missing_new_at",
        "{path} is MISSING; the NEW version is at {aside}",
    ),
    ("platform_setup.upgrade.state_missing", "{path} is MISSING"),
    (
        "platform_setup.upgrade.kept_original",
        "; {state}; the original is kept at {backup} (the only remaining copy)",
    ),
    ("platform_setup.upgrade.kept_none", "; {state}"),
    (
        "platform_setup.upgrade.could_not_restore",
        "could not restore {path}: {error}{kept}",
    ),
    (
        "platform_setup.upgrade.copy_suffix",
        "{first}; copy: {error}",
    ),
    // ui
    (
        "platform_setup.ui.window_title",
        "SQL Audit Platform Setup",
    ),
    ("platform_setup.ui.titlebar", "SQL Audit · platform setup"),
    (
        "platform_setup.ui.http_required",
        "HTTP address is required",
    ),
    (
        "platform_setup.ui.grpc_required",
        "gRPC address is required",
    ),
    (
        "platform_setup.ui.install_dir_required",
        "Install directory is required",
    ),
    (
        "platform_setup.ui.data_dir_required",
        "Data directory is required",
    ),
    (
        "platform_setup.ui.config_invalid",
        "configuration invalid: {error}",
    ),
    (
        "platform_setup.ui.cannot_launch_console",
        "cannot launch console: {error}",
    ),
    (
        "platform_setup.ui.payload_unavailable",
        "the installer payload is not available",
    ),
    (
        "platform_setup.ui.mode_wizard_install",
        "mode: wizard install",
    ),
    (
        "platform_setup.ui.mode_wizard_uninstall",
        "mode: wizard uninstall",
    ),
    (
        "platform_setup.ui.console_url_line",
        "[OK] console URL: {url}",
    ),
    (
        "platform_setup.ui.admin_token_line",
        "[OK] admin token: {path}",
    ),
    (
        "platform_setup.ui.result_success_line",
        "[OK] result: success",
    ),
    (
        "platform_setup.ui.result_failed_line",
        "[FAIL] result: failed",
    ),
    ("platform_setup.ui.fail_line", "[FAIL] {message}"),
    ("platform_setup.ui.welcome_heading", "Welcome"),
    (
        "platform_setup.ui.welcome_text",
        "Install the SQL Audit Platform host on this server: control plane service, desktop console and agent factory",
    ),
    ("platform_setup.ui.service", "Service"),
    ("platform_setup.ui.http_address", "HTTP address"),
    ("platform_setup.ui.grpc_address", "gRPC address"),
    (
        "platform_setup.ui.press_next_host",
        "Press Next to review the host configuration.",
    ),
    ("platform_setup.ui.config_heading", "Configuration"),
    ("platform_setup.ui.install_dir", "Install dir"),
    ("platform_setup.ui.data_dir", "Data dir"),
    ("platform_setup.ui.advertise_url", "Advertise URL"),
    (
        "platform_setup.ui.advertise_hint",
        "Advertise URL is optional — derived from the gRPC address when empty.",
    ),
    ("platform_setup.ui.console", "Console"),
    (
        "platform_setup.ui.open_console_when_finished",
        "Open the console when finished",
    ),
    ("platform_setup.ui.log_file", "Log file"),
    ("platform_setup.ui.open_log", "Open log"),
    ("platform_setup.ui.running", "Running…"),
    ("platform_setup.ui.install_title", "Install"),
    (
        "platform_setup.ui.install_ok",
        "Installation finished. Press Next.",
    ),
    (
        "platform_setup.ui.install_fail",
        "Installation failed. See the output above.",
    ),
    ("platform_setup.ui.uninstall_title", "Uninstall"),
    (
        "platform_setup.ui.uninstall_ok",
        "Uninstall finished. Press Next.",
    ),
    (
        "platform_setup.ui.uninstall_fail",
        "Uninstall failed. See the output above.",
    ),
    ("platform_setup.ui.done_heading", "Done"),
    (
        "platform_setup.ui.done_upgraded_text",
        "An existing SQL Audit Platform installation was upgraded; the control plane service is running.",
    ),
    (
        "platform_setup.ui.done_installed_text",
        "The SQL Audit Platform host is installed and the control plane service is running.",
    ),
    ("platform_setup.ui.upgrade", "Upgrade"),
    (
        "platform_setup.ui.existing_upgraded",
        "existing installation upgraded",
    ),
    ("platform_setup.ui.installed_to", "Installed to"),
    ("platform_setup.ui.console_url", "Console URL"),
    ("platform_setup.ui.admin_token", "Admin token"),
    ("platform_setup.ui.launch_console", "Launch console"),
    (
        "platform_setup.ui.uninstall_hint",
        "To uninstall, open Settings → Apps → Installed apps and remove \"SQL Audit Platform\".",
    ),
    (
        "platform_setup.ui.confirm_uninstall_heading",
        "Uninstall SQL Audit Platform",
    ),
    (
        "platform_setup.ui.confirm_uninstall_text",
        "This removes the control plane service, desktop console, Start Menu shortcut, admin token and Add/Remove Programs entry from this host.",
    ),
    (
        "platform_setup.ui.delete_data_option",
        "Also delete data (database, CA, keys)?",
    ),
    (
        "platform_setup.ui.delete_data_warning",
        "The database, CA and keys in the data directory will be permanently deleted.",
    ),
    (
        "platform_setup.ui.uninstalled_text",
        "The SQL Audit Platform host has been uninstalled.",
    ),
    ("platform_setup.ui.removed_suffix", "{path} (removed)"),
    ("platform_setup.ui.kept_suffix", "{path} (kept)"),
    (
        "platform_setup.ui.confirm_close_install",
        "Installation is running. Close anyway?",
    ),
    (
        "platform_setup.ui.confirm_close_uninstall",
        "Uninstall is running. Close anyway?",
    ),
    ("platform_setup.ui.keep_running", "Keep running"),
    ("platform_setup.ui.close_anyway", "Close anyway"),
    ("platform_setup.ui.setup_failed", "setup failed"),
    ("platform_setup.ui.fatal_title", "SQL Audit Platform Setup"),
    ("platform_setup.ui.cancel", "Cancel"),
    ("platform_setup.ui.back", "Back"),
    ("platform_setup.ui.close", "Close"),
    ("platform_setup.ui.next", "Next"),
    ("platform_setup.ui.uninstall", "Uninstall"),
    // roles / modular install
    (
        "platform_setup.role.transition_unsupported",
        "Cannot change this installation from {current} to {requested}; uninstall first or keep the same role",
    ),
    (
        "platform_setup.validate.server_url_required",
        "Server URL is required",
    ),
    (
        "platform_setup.validate.server_url_invalid",
        "Server URL must be a valid http:// or https:// URL",
    ),
    (
        "platform_setup.validate.server_url_remote_http",
        "Plain http is only allowed for loopback servers; use https:// for remote hosts",
    ),
    (
        "platform_setup.validate.public_url_invalid",
        "PUBLIC_URL must be a valid http:// or https:// URL",
    ),
    (
        "platform_setup.validate.public_url_tls_required",
        "PUBLIC_URL uses https; provide HTTP_TLS_CERT and HTTP_TLS_KEY",
    ),
    (
        "platform_setup.validate.public_url_required_remote",
        "PUBLIC_URL is required when HTTP_ADDR binds a non-loopback address",
    ),
    (
        "platform_setup.validate.public_url_https_required",
        "PUBLIC_URL must be https when HTTP_ADDR binds a non-loopback address",
    ),
    (
        "platform_setup.validate.http_bind_tls_required",
        "HTTP_ADDR {addr} is not loopback; provide HTTP_TLS_CERT and HTTP_TLS_KEY or bind 127.0.0.1",
    ),
    (
        "platform_setup.validate.http_hosts_invalid",
        "Invalid HTTP host: {value}",
    ),
    (
        "platform_setup.validate.ca_cert_unreadable",
        "CA certificate is not readable: {path}",
    ),
    (
        "platform_setup.validate.tls_pair_required",
        "HTTP TLS certificate and key must be provided together",
    ),
    (
        "platform_setup.validate.tls_cert_unreadable",
        "TLS certificate is not readable: {path}",
    ),
    (
        "platform_setup.validate.tls_key_unreadable",
        "TLS key is not readable: {path}",
    ),
    (
        "platform_setup.validate.tls_cert_invalid",
        "Invalid TLS certificate (use PEM or DER .cer/.crt): {path}",
    ),
    (
        "platform_setup.validate.tls_key_not_pem",
        "TLS key must be PEM: {path}",
    ),
    (
        "platform_setup.validate.tls_pkcs12_unsupported",
        "PKCS#12 bundles are not supported; export the certificate and key as PEM",
    ),
    (
        "platform_setup.validate.invalid_timezone",
        "Invalid IANA time zone: {value}",
    ),
    (
        "platform_setup.core.config_install_role",
        "role: role={role} SERVER_URL={server_url} CA_CERT={ca_cert} PUBLIC_URL={public_url} HTTP_TLS_CERT={tls_cert} HTTP_TLS_KEY={tls_key} HTTP_HOSTS={http_hosts} CLIENT_CA_CERT={client_ca} PLATFORM_TIMEZONE={timezone}",
    ),
    (
        "platform_setup.core.config_uninstall_role",
        "role: {role}",
    ),
    (
        "platform_setup.core.role_recorded",
        "[OK] recorded installation role {role} in {path}",
    ),
    (
        "platform_setup.core.role_write_failed",
        "cannot save installation role in {path}: {error}",
    ),
    (
        "platform_setup.core.client_config_written",
        "[OK] client configuration written to {path} for {url}",
    ),
    (
        "platform_setup.core.cannot_write_client_config",
        "cannot write client configuration {path}: {error}",
    ),
    (
        "platform_setup.core.client_ca_copied",
        "[OK] CA certificate copied {src} -> {dst}",
    ),
    (
        "platform_setup.core.client_ca_removed",
        "[OK] removed server CA certificate {path}",
    ),
    (
        "platform_setup.core.cannot_copy_client_ca",
        "cannot copy CA certificate {src} -> {dst}: {error}",
    ),
    (
        "platform_setup.core.copied_server_files",
        "[OK] copied controld.exe to {dir}",
    ),
    (
        "platform_setup.core.copied_client_files",
        "[OK] copied desktop and TUI executables to {dir}",
    ),
    (
        "platform_setup.core.tls_cert_converted",
        "[OK] converted DER TLS certificate to PEM at {dst} (source {src})",
    ),
    (
        "platform_setup.core.cannot_write_tls_cert",
        "cannot write managed TLS certificate {path}: {error}",
    ),
    (
        "platform_setup.core.cannot_write_tls_key",
        "cannot write managed TLS key {path}: {error}",
    ),
    (
        "platform_setup.core.tls_managed",
        "[OK] portal TLS certificate and key stored at managed paths ({cert}, {key}); replace these files or upload a new certificate in Settings to renew it without reinstalling",
    ),
    (
        "platform_setup.core.tls_rollback_failed",
        "could not restore previous TLS file: {error}",
    ),
    (
        "platform_setup.core.firewall_added",
        "[OK] created Windows Firewall rule for TCP port {port} ({name})",
    ),
    (
        "platform_setup.core.firewall_failed",
        "[WARN] could not create firewall rule for TCP port {port}: {error}",
    ),
    (
        "platform_setup.core.firewall_skipped_platform",
        "[INFO] firewall rule skipped on this platform",
    ),
    (
        "platform_setup.core.timezone_applied",
        "[OK] applied platform time zone: {timezone}",
    ),
    (
        "platform_setup.core.timezone_failed",
        "[WARN] could not apply time zone {timezone}: {error}",
    ),
    (
        "platform_setup.core.timezone_token_missing",
        "[WARN] could not apply time zone: admin token missing at {path}",
    ),
    (
        "platform_setup.core.client_config_removed",
        "[OK] removed client configuration {path}",
    ),
    (
        "platform_setup.core.server_leaves_appdata",
        "[INFO] server uninstall leaves user profile files untouched",
    ),
    (
        "platform_setup.core.client_data_untouched",
        "[INFO] desktop client uninstall leaves data directory untouched: {dir}",
    ),
    (
        "platform_setup.quiet.role",
        "role: {role}",
    ),
    (
        "platform_setup.quiet.server_url",
        "server URL: {url}",
    ),
    (
        "platform_setup.quiet.client_config",
        "server config: {path}",
    ),
    (
        "platform_setup.ui.role",
        "Installation role",
    ),
    (
        "platform_setup.ui.role_full",
        "Full (server + desktop client)",
    ),
    (
        "platform_setup.ui.role_server",
        "Server only",
    ),
    (
        "platform_setup.ui.role_client",
        "Desktop client only",
    ),
    (
        "platform_setup.ui.server_url",
        "Server URL",
    ),
    (
        "platform_setup.ui.ca_cert",
        "CA certificate (optional)",
    ),
    (
        "platform_setup.ui.http_tls_cert",
        "HTTP TLS certificate (optional)",
    ),
    (
        "platform_setup.ui.http_tls_key",
        "HTTP TLS key (optional)",
    ),
    (
        "platform_setup.ui.http_tls_hosts",
        "Allowed hosts (optional)",
    ),
    (
        "platform_setup.ui.public_url",
        "Public portal URL (optional)",
    ),
    (
        "platform_setup.ui.http_hosts",
        "Allowed HTTP hosts (optional)",
    ),
    (
        "platform_setup.ui.client_ca_cert",
        "Client trust CA certificate (optional)",
    ),
    (
        "platform_setup.ui.platform_timezone",
        "Platform time zone",
    ),
    (
        "platform_setup.ui.platform_timezone_hint",
        "Pick a zone from the list; \"Keep current\" preserves the existing setting.",
    ),
    (
        "platform_setup.ui.timezone_keep_current",
        "Keep current",
    ),
    (
        "platform_setup.ui.timezone_filter_placeholder",
        "Filter time zones…",
    ),
    (
        "platform_setup.ui.timezone_no_matches",
        "No matches",
    ),
    ("platform_setup.ui.browse", "Browse…"),
    (
        "platform_setup.ui.browse_dialog_title",
        "Select file",
    ),
    (
        "platform_setup.ui.browse_failed",
        "Could not open the file picker: {error}",
    ),
    (
        "platform_setup.ui.browse_unavailable",
        "File picker is only available on Windows",
    ),
    (
        "platform_setup.ui.server_url_info",
        "SQL Audit server URL, for example https://server (port 443 implied) or http://127.0.0.1:8080 for a local server.",
    ),
    (
        "platform_setup.ui.ca_cert_info",
        "PEM file of the server CA copied to the user profile as server-ca.pem; leave empty when the server uses a public CA.",
    ),
    (
        "platform_setup.ui.http_address_info",
        "Address and port the console listens on for HTTP/HTTPS, for example 127.0.0.1:8080 or 0.0.0.0:443.",
    ),
    (
        "platform_setup.ui.grpc_address_info",
        "Address and port of the gRPC service for agents, for example 0.0.0.0:9443.",
    ),
    (
        "platform_setup.ui.install_dir_info",
        "Folder where the platform binaries are installed.",
    ),
    (
        "platform_setup.ui.data_dir_info",
        "Platform data folder: database, CA, certificates and keys.",
    ),
    (
        "platform_setup.ui.advertise_info",
        "Address agents use to reach the control plane; when empty it is derived from the gRPC address.",
    ),
    (
        "platform_setup.ui.public_url_info",
        "Full external URL of the portal, for example https://sql-audit.example.com (port 443 implied). Required for network access.",
    ),
    (
        "platform_setup.ui.tls_cert_info",
        "Server TLS certificate as PEM (full chain) or DER .cer/.crt; must be provided with the key. It is copied to the data directory as portal-tls.crt.",
    ),
    (
        "platform_setup.ui.tls_key_info",
        "Server TLS private key in PEM format. It is copied to the data directory as portal-tls.key with a restricted ACL.",
    ),
    (
        "platform_setup.ui.tls_hosts_info",
        "Allowed Host names or IPs for the HTTP/HTTPS certificate, comma-separated (optional).",
    ),
    (
        "platform_setup.ui.client_ca_cert_info",
        "PEM trust CA bundle clients use to verify the server (optional with a public CA).",
    ),
    (
        "platform_setup.ui.timezone_info",
        "Platform IANA time zone; pick one from the list or \"Keep current\" to preserve the existing setting.",
    ),
    (
        "platform_setup.ui.server_url_hint",
        "https://server (port 443 implied) or http://127.0.0.1:8080 for a local server",
    ),
    (
        "platform_setup.ui.ca_cert_hint",
        "Optional PEM file copied to the user profile as server-ca.pem.",
    ),
    (
        "platform_setup.ui.role_line",
        "[OK] installation role: {role}",
    ),
    (
        "platform_setup.ui.server_url_line",
        "[OK] server URL: {url}",
    ),
    (
        "platform_setup.ui.client_config_line",
        "[OK] server config: {path}",
    ),
    (
        "platform_setup.ui.tls_hint",
        "Optional HTTPS for the server console; certificate and key go together.",
    ),
    (
        "platform_setup.ui.public_url_hint",
        "Public portal URL, for example https://sql-audit.example.com (port 443 implied). Required for network access.",
    ),
    (
        "platform_setup.ui.server_url_required",
        "Server URL is required",
    ),
    (
        "platform_setup.ui.tls_pair_required",
        "HTTP TLS certificate and key are required together",
    ),
    (
        "platform_setup.ui.done_installed_client_text",
        "The desktop client is installed and configured to connect to the server.",
    ),
    (
        "platform_setup.ui.done_installed_server_text",
        "The SQL Audit Platform server is installed and the control plane service is running.",
    ),
    (
        "platform_setup.ui.done_upgraded_client_text",
        "An existing desktop client installation was upgraded.",
    ),
    (
        "platform_setup.ui.done_upgraded_server_text",
        "An existing installation was upgraded; the control plane service is running.",
    ),
    (
        "platform_setup.ui.confirm_uninstall_text_server",
        "This removes the control plane service, installer-managed data and the uninstall entry from this server.",
    ),
    (
        "platform_setup.ui.confirm_uninstall_text_client",
        "This removes shortcuts, the desktop client, the server connection configuration and the uninstall entry from this client.",
    ),
    (
        "platform_setup.ui.client_data_untouched",
        "The client does not modify the data directory.",
    ),
];
