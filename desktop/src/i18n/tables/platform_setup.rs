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
        "Uso: sqlaudit-platform-setup [/quiet | --quiet | -quiet] [/installdir=<dir>] [/datadir=<dir>] [/extract=<dir>] [/uninstall] [/keepdata] [CLAVE=VALOR ...] [--lang es|en]\n\n  /quiet, /q, /silent   instala o desinstala sin ventana (modo desatendido)\n  /installdir=<dir>     directorio de instalación\n  /datadir=<dir>        directorio de datos\n  /extract=<dir>        extrae el paquete en <dir> y sale\n  /uninstall            desinstala la plataforma\n  /keepdata             con /uninstall: conserva el directorio de datos\n  --help                muestra esta ayuda y sale\n  --lang es|en          idioma de la interfaz (por defecto es)\n  SQLAUDIT_LANG         variable de entorno; --lang tiene prioridad\n",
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
        "Usage: sqlaudit-platform-setup [/quiet | --quiet | -quiet] [/installdir=<dir>] [/datadir=<dir>] [/extract=<dir>] [/uninstall] [/keepdata] [KEY=VALUE ...] [--lang es|en]\n\n  /quiet, /q, /silent   install or uninstall without a window (unattended mode)\n  /installdir=<dir>     installation directory\n  /datadir=<dir>        data directory\n  /extract=<dir>        extract the payload into <dir> and exit\n  /uninstall            uninstall the platform\n  /keepdata             with /uninstall: keep the data directory\n  --help                show this help and exit\n  --lang es|en          interface language (default es)\n  SQLAUDIT_LANG         environment variable; --lang takes priority\n",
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
];
