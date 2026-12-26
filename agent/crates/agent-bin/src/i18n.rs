//! Language selection and the ES/EN string tables used by the agent console.

use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Es,
    En,
}

impl Lang {
    /// Parses `es` or `en` (case-insensitive, trimmed); anything else is `None`.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "es" => Some(Self::Es),
            "en" => Some(Self::En),
            _ => None,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Es => "es",
            Self::En => "en",
        }
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

pub fn current() -> Lang {
    match CURRENT.load(Ordering::SeqCst) {
        1 => Lang::En,
        _ => Lang::Es,
    }
}

pub fn set(lang: Lang) {
    let code = match lang {
        Lang::Es => 0,
        Lang::En => 1,
    };
    CURRENT.store(code, Ordering::SeqCst);
}

/// Resolution order: flag > `SQLAUDIT_LANG` > config value > `es`. Invalid values are
/// ignored and fall through to the next source.
pub fn resolve(flag: Option<&str>, env: Option<&str>, config: Option<&str>) -> Lang {
    [flag, env, config]
        .into_iter()
        .flatten()
        .find_map(Lang::parse)
        .unwrap_or(Lang::Es)
}

fn table(lang: Lang) -> &'static [(&'static str, &'static str)] {
    match lang {
        Lang::Es => ES,
        Lang::En => EN,
    }
}

/// Looks up `key` in the active language; an unknown key is returned unchanged.
pub fn t(key: &'static str) -> &'static str {
    table(current())
        .iter()
        .find(|(k, _)| *k == key)
        .map_or(key, |(_, value)| *value)
}

/// Like [`t`], replacing `{name}` placeholders with the supplied values.
pub fn t_fmt(key: &'static str, args: &[(&str, &str)]) -> String {
    let mut out = t(key).to_string();
    for (name, value) in args {
        out = out.replace(&format!("{{{name}}}"), value);
    }
    out
}

const ES: &[(&str, &str)] = &[
    ("screen.status", "Estado"),
    ("screen.config", "Configuración"),
    ("screen.connection", "Conexión"),
    ("screen.paths", "Rutas de auditoría"),
    ("screen.service", "Instalar/Desinstalar"),
    ("screen.logs", "Logs"),
    ("action.install", "Instalar el servicio"),
    (
        "action.update",
        "Actualizar el servicio (con este ejecutable)",
    ),
    ("action.uninstall", "Desinstalar (borra los datos)"),
    (
        "action.uninstall_keep",
        "Desinstalar conservando el buffer y el cursor",
    ),
    (
        "confirm.install_installed",
        "Ya hay un servicio instalado: se detendrá y se reemplazará. ¿Continuar?",
    ),
    (
        "confirm.install",
        "Se instalará y arrancará el servicio. ¿Continuar?",
    ),
    (
        "confirm.update",
        "Se detendrá el servicio y se reemplazará su ejecutable. ¿Continuar?",
    ),
    (
        "confirm.uninstall",
        "Se desinstalará el servicio y se borrarán sus datos. ¿Continuar?",
    ),
    (
        "confirm.uninstall_keep",
        "Se desinstalará el servicio conservando el buffer y el cursor. ¿Continuar?",
    ),
    ("field.language", "Idioma"),
    ("field.controld_addr", "Servidor controld"),
    ("field.instance_id", "ID de instancia"),
    ("field.source", "Origen"),
    ("field.sql_host", "SQL Server (host)"),
    ("field.sql_port", "SQL Server (puerto)"),
    ("field.sql_auth", "Autenticación"),
    ("field.sql_user", "Usuario SQL"),
    ("field.sql_password", "Contraseña SQL"),
    ("field.sql_trust_cert", "Confiar en certificado"),
    ("field.audit_path", "Ruta de auditoría"),
    ("field.audit_exclude", "Excluir auditorías"),
    ("field.poll_seconds", "Intervalo (segundos)"),
    ("field.start_from", "Empezar desde"),
    ("field.categories", "Categorías"),
    ("field.tls_cert", "Certificado cliente"),
    ("field.tls_key", "Clave del cliente"),
    ("field.tls_ca", "Certificado CA"),
    ("field.tls_domain", "Dominio TLS"),
    ("field.buffer_path", "Ruta del buffer"),
    ("field.buffer_max_mb", "Buffer máximo (MB)"),
    ("secret.pending", "******** (nueva)"),
    ("secret.encrypted", "******** (cifrada)"),
    ("secret.unset", "(sin definir)"),
    (
        "notice.needs_privileges",
        "Se requieren privilegios de administrador/root para esta acción: abra la consola como administrador (Windows) o con sudo (Linux). Las pantallas de solo lectura funcionan sin ellos.",
    ),
    ("notice.saved_warning", "Configuración guardada. Aviso: {warning}"),
    ("notice.saved", "Configuración guardada."),
    ("notice.save_failed", "No se pudo guardar: {error}"),
    (
        "notice.instance_id_readonly",
        "El ID de instancia no se puede cambiar: nombra el servicio y cifra la contraseña.",
    ),
    ("notice.no_changes", "No hay cambios que guardar."),
    ("notice.invalid_value", "Valor no válido: {error}"),
    (
        "notice.select_path",
        "Seleccione al menos una ruta (Espacio) antes de guardar.",
    ),
    (
        "notice.update_not_installed",
        "El servicio no está instalado: use primero «Instalar».",
    ),
    ("notice.error_prefix", "No se pudo"),
    ("help.tail", "Tab/←→ pantalla  q salir"),
    ("help.confirm", "←→ elegir  Enter aceptar  s Sí  n/Esc No"),
    ("help.edit", "Escriba el valor  Enter aceptar  Esc cancelar"),
    ("help.filter", "Escriba el filtro  Enter aplicar  Esc borrar"),
    ("help.status", "r actualizar"),
    (
        "help.config",
        "↑↓ campo  Enter editar  s guardar  r recargar",
    ),
    ("help.connection", "Enter ejecutar  ↑↓ desplazar"),
    (
        "help.paths",
        "d descubrir  Espacio marcar  g guardar  ↑↓ mover",
    ),
    (
        "help.service",
        "↑↓ elegir  Enter ejecutar  PgUp/PgDn salida",
    ),
    (
        "help.logs",
        "/ filtrar  r recargar  ↑↓ PgUp/PgDn  End final",
    ),
    ("level.ok", "[OK]   "),
    ("level.warn", "[AVISO]"),
    ("level.fail", "[FALLO]"),
    ("status.loading", "Cargando el estado…"),
    ("status.load_failed", "No se pudo leer el estado del servicio:"),
    ("status.service_label", "Servicio:       "),
    ("status.state_label", "Estado:         "),
    ("status.version_label", "Versión:        "),
    ("status.heartbeat_label", "Último latido:  "),
    ("status.heartbeat_none", "ninguno registrado"),
    ("status.privileges_label", "Privilegios:    "),
    ("status.privileges_admin", "administrador/root"),
    (
        "status.privileges_readonly",
        "solo lectura (sin administrador/root)",
    ),
    ("status.health_title", "Salud (comprobaciones locales)"),
    ("config.load_failed", "No se pudo leer agent.conf:"),
    ("task.running", "Ejecutando…"),
    ("task.result_ok", "Resultado: CORRECTO"),
    ("task.result_failed", "Resultado: FALLÓ"),
    (
        "connection.intro",
        "Comprueba SQL Server, la ruta de auditoría y controld (mTLS).\nEnter para ejecutar la comprobación.",
    ),
    (
        "paths.discovering",
        "Descubriendo las auditorías de SQL Server…",
    ),
    ("paths.failed", "Falló el descubrimiento:"),
    ("paths.retry", "Pulse d para reintentar."),
    (
        "paths.empty",
        "Pulse d (o Enter) para descubrir las auditorías de SQL Server.\nLas rutas marcadas se guardan en AUDIT_PATH.",
    ),
    ("paths.disabled_suffix", "(deshabilitada)"),
    ("paths.not_file", "    {name} (no es de archivo)"),
    ("service.confirm_title", " Confirmar "),
    ("service.yes", " Sí "),
    ("service.no", " No "),
    ("logs.filter_none", "Filtro: (ninguno; / para filtrar)"),
    ("logs.filter_prefix", "Filtro: "),
    ("logs.read_failed", "No se pudo leer el log: {error}"),
    ("health.config_invalid", "agent.conf no es válido: {error}"),
    ("health.config_valid", "agent.conf válido"),
    ("health.client_cert", "certificado cliente"),
    ("health.client_key", "clave del cliente"),
    ("health.ca_cert", "certificado CA"),
    ("health.host_key", "clave de cifrado de la contraseña"),
    ("health.present", "{what}: presente"),
    ("health.missing", "{what}: falta {path}"),
    ("health.source_sql", "origen: SQL Server"),
    ("health.source_mock", "origen: mock (no audita SQL Server)"),
    ("health.service_running", "servicio en ejecución"),
    ("health.service_stopped", "servicio detenido o no instalado"),
    ("error.read_conf", "no se pudo leer {path}"),
    (
        "error.instance_id_missing",
        "{path} no define INSTANCE_ID (use --config <archivo>)",
    ),
    ("error.run_exe", "No se pudo ejecutar {exe}: {error}"),
    ("error.invalid_config", "configuración no válida"),
    (
        "error.missing_sql",
        "faltan los datos de conexión a SQL Server (SQL_HOST, SQL_AUTH, SQL_USER y contraseña)",
    ),
    ("error.runtime", "no se pudo iniciar el runtime"),
    (
        "error.instance_running",
        "Ya hay un agente en ejecución para el directorio de datos {dir}.",
    ),
    (
        "error.lock_failed",
        "No se pudo bloquear la instancia del agente ({error})",
    ),
    ("error.empty_instance_id", "INSTANCE_ID vacío"),
    (
        "error.no_log",
        "no hay log disponible (¿el servicio está instalado? en Linux se lee con journalctl)",
    ),
    (
        "command.shortcut_file",
        "SQL Audit - Consola del agente.lnk",
    ),
    (
        "command.needs_privileges_windows",
        "Este comando necesita una terminal de administrador: abra PowerShell o Símbolo del sistema con «Ejecutar como administrador» y repítalo.",
    ),
    (
        "command.needs_privileges_unix",
        "Este comando necesita privilegios de administrador: repítalo con sudo (por ejemplo: sudo sqlaudit-agent console).",
    ),
    ("command.listing", "  {id}  (servicio {service})"),
    (
        "command.no_agents",
        "No hay ningún agente instalado en este equipo.",
    ),
    (
        "command.unknown_instance",
        "No existe la instancia «{id}». Instancias instaladas:\n{listing}",
    ),
    (
        "command.several_instances",
        "Hay varias instancias instaladas; indique cuál con sqlaudit-agent --instance <id> <subcomando>:\n{listing}",
    ),
    (
        "command.missing_instance_id",
        "falta el id después de --instance",
    ),
    (
        "command.create_failed",
        "no se pudo crear el comando {name}: {error}",
    ),
    (
        "command.add_to_path_failed",
        "no se pudo añadir {dir} al PATH: {error}",
    ),
    (
        "command.create_shortcut_failed",
        "no se pudo crear el acceso directo: {error}",
    ),
    ("command.delete_failed", "no se pudo borrar {path}: {error}"),
    (
        "command.remove_from_path_failed",
        "no se pudo quitar {dir} del PATH: {error}",
    ),
    (
        "command.install_from_instance_dir",
        "el comando {name} no se crea desde la carpeta de una instancia (la cuenta de servicio puede modificarla): ejecute `command install` desde el paquete de la versión descargado y verificado",
    ),
    (
        "command.cleanup_check_failed",
        "no se pudo comprobar si quedan agentes: {error}",
    ),
    (
        "command.own_refused",
        "En Linux, {name} ejecuta console, status, check, discover, config, install y uninstall. El agente en sí lo ejecuta el servicio (systemctl status <unidad>).",
    ),
    (
        "command.downgrade_refused",
        "el agente instalado es la versión {found} y este ejecutable es la {this}: no se instala una versión anterior sobre una más nueva. Instale desde el paquete de la versión {found} o posterior.",
    ),
    (
        "command.installed_unknown",
        "anterior (sin marca de versión)",
    ),
    (
        "command.version_notice",
        "Aviso: el comando {name} es la versión {mine} y el agente de la instancia «{id}» es la {installed}. Para actualizar el comando, descargue el paquete de la versión del agente, compruébelo con sha256sum -c y ejecute desde él: sudo ./agent-bin command install",
    ),
    (
        "command.verified_copy",
        "Se usa una copia verificada de {path}",
    ),
    ("winacl.unreadable", "sin permisos que leer"),
    (
        "winacl.problem_unreadable",
        "\n  - permisos ilegibles: {path}",
    ),
    (
        "winacl.problem_owner",
        "\n  - {sid} es propietario de {path}",
    ),
    (
        "winacl.problem_writer",
        "\n  - {sid} puede modificar {path}",
    ),
    (
        "winacl.explain_footer",
        "la ubicación del agente no es segura: además de Administradores y SYSTEM, otros pueden cambiar lo que se ejecuta:{problems}\nPara arreglarlo, mueva el agente a una carpeta bajo %ProgramFiles% (guarde agent.conf y los certificados, desinstale con --keep-data e instale de nuevo) o ejecute como administrador:\n  {fixes}",
    ),
    (
        "winacl.update_warning",
        "{explanation}\nLa actualización continúa, pero mientras no lo arregle el comando sqlaudit-agent (administrador) no ejecutará nada desde ahí.",
    ),
    (
        "common.permissions_check_failed",
        "no se pudieron comprobar los permisos: {error}",
    ),
    (
        "common.permissions_check_failed_bare",
        "no se pudieron comprobar los permisos",
    ),
    (
        "install.nothing_installed",
        "{why}\nNo se instaló nada.",
    ),
];

const EN: &[(&str, &str)] = &[
    ("screen.status", "Status"),
    ("screen.config", "Configuration"),
    ("screen.connection", "Connection"),
    ("screen.paths", "Audit paths"),
    ("screen.service", "Install/Uninstall"),
    ("screen.logs", "Logs"),
    ("action.install", "Install the service"),
    (
        "action.update",
        "Update the service (with this executable)",
    ),
    ("action.uninstall", "Uninstall (deletes data)"),
    (
        "action.uninstall_keep",
        "Uninstall keeping the buffer and cursor",
    ),
    (
        "confirm.install_installed",
        "A service is already installed: it will be stopped and replaced. Continue?",
    ),
    (
        "confirm.install",
        "The service will be installed and started. Continue?",
    ),
    (
        "confirm.update",
        "The service will be stopped and its executable replaced. Continue?",
    ),
    (
        "confirm.uninstall",
        "The service will be uninstalled and its data deleted. Continue?",
    ),
    (
        "confirm.uninstall_keep",
        "The service will be uninstalled keeping the buffer and cursor. Continue?",
    ),
    ("field.language", "Language"),
    ("field.controld_addr", "controld server"),
    ("field.instance_id", "Instance ID"),
    ("field.source", "Source"),
    ("field.sql_host", "SQL Server (host)"),
    ("field.sql_port", "SQL Server (port)"),
    ("field.sql_auth", "Authentication"),
    ("field.sql_user", "SQL user"),
    ("field.sql_password", "SQL password"),
    ("field.sql_trust_cert", "Trust certificate"),
    ("field.audit_path", "Audit path"),
    ("field.audit_exclude", "Exclude audits"),
    ("field.poll_seconds", "Interval (seconds)"),
    ("field.start_from", "Start from"),
    ("field.categories", "Categories"),
    ("field.tls_cert", "Client certificate"),
    ("field.tls_key", "Client key"),
    ("field.tls_ca", "CA certificate"),
    ("field.tls_domain", "TLS domain"),
    ("field.buffer_path", "Buffer path"),
    ("field.buffer_max_mb", "Maximum buffer (MB)"),
    ("secret.pending", "******** (new)"),
    ("secret.encrypted", "******** (encrypted)"),
    ("secret.unset", "(not set)"),
    (
        "notice.needs_privileges",
        "Administrator/root privileges are required for this action: open the console as administrator (Windows) or with sudo (Linux). Read-only screens work without them.",
    ),
    (
        "notice.saved_warning",
        "Configuration saved. Warning: {warning}",
    ),
    ("notice.saved", "Configuration saved."),
    ("notice.save_failed", "Could not save: {error}"),
    (
        "notice.instance_id_readonly",
        "The instance ID cannot be changed: it names the service and keys the password encryption.",
    ),
    ("notice.no_changes", "There are no changes to save."),
    ("notice.invalid_value", "Invalid value: {error}"),
    (
        "notice.select_path",
        "Select at least one path (Space) before saving.",
    ),
    (
        "notice.update_not_installed",
        "The service is not installed: use \"Install\" first.",
    ),
    ("notice.error_prefix", "Could not"),
    ("help.tail", "Tab/←→ screen  q quit"),
    ("help.confirm", "←→ choose  Enter accept  s Yes  n/Esc No"),
    ("help.edit", "Type the value  Enter accept  Esc cancel"),
    ("help.filter", "Type the filter  Enter apply  Esc clear"),
    ("help.status", "r refresh"),
    ("help.config", "↑↓ field  Enter edit  s save  r reload"),
    ("help.connection", "Enter run  ↑↓ scroll"),
    ("help.paths", "d discover  Space tick  g save  ↑↓ move"),
    ("help.service", "↑↓ choose  Enter run  PgUp/PgDn output"),
    (
        "help.logs",
        "/ filter  r reload  ↑↓ PgUp/PgDn  End latest",
    ),
    ("level.ok", "[OK]   "),
    ("level.warn", "[WARN]"),
    ("level.fail", "[FAIL]"),
    ("status.loading", "Loading status…"),
    ("status.load_failed", "Could not read the service status:"),
    ("status.service_label", "Service:        "),
    ("status.state_label", "Status:         "),
    ("status.version_label", "Version:        "),
    ("status.heartbeat_label", "Last heartbeat: "),
    ("status.heartbeat_none", "none recorded"),
    ("status.privileges_label", "Privileges:     "),
    ("status.privileges_admin", "administrator/root"),
    (
        "status.privileges_readonly",
        "read-only (no administrator/root)",
    ),
    ("status.health_title", "Health (local checks)"),
    ("config.load_failed", "Could not read agent.conf:"),
    ("task.running", "Running…"),
    ("task.result_ok", "Result: PASSED"),
    ("task.result_failed", "Result: FAILED"),
    (
        "connection.intro",
        "Checks SQL Server, the audit path and controld (mTLS).\nEnter to run the check.",
    ),
    ("paths.discovering", "Discovering SQL Server audits…"),
    ("paths.failed", "Discovery failed:"),
    ("paths.retry", "Press d to retry."),
    (
        "paths.empty",
        "Press d (or Enter) to discover the SQL Server audits.\nTicked paths are saved to AUDIT_PATH.",
    ),
    ("paths.disabled_suffix", "(disabled)"),
    ("paths.not_file", "    {name} (not file-based)"),
    ("service.confirm_title", " Confirm "),
    ("service.yes", " Yes "),
    ("service.no", " No "),
    ("logs.filter_none", "Filter: (none; / to filter)"),
    ("logs.filter_prefix", "Filter: "),
    ("logs.read_failed", "Could not read the log: {error}"),
    ("health.config_invalid", "agent.conf is not valid: {error}"),
    ("health.config_valid", "agent.conf valid"),
    ("health.client_cert", "client certificate"),
    ("health.client_key", "client key"),
    ("health.ca_cert", "CA certificate"),
    ("health.host_key", "password encryption key"),
    ("health.present", "{what}: present"),
    ("health.missing", "{what}: missing {path}"),
    ("health.source_sql", "source: SQL Server"),
    (
        "health.source_mock",
        "source: mock (does not audit SQL Server)",
    ),
    ("health.service_running", "service running"),
    ("health.service_stopped", "service stopped or not installed"),
    ("error.read_conf", "could not read {path}"),
    (
        "error.instance_id_missing",
        "{path} does not define INSTANCE_ID (use --config <file>)",
    ),
    ("error.run_exe", "Could not run {exe}: {error}"),
    ("error.invalid_config", "invalid configuration"),
    (
        "error.missing_sql",
        "missing SQL Server connection settings (SQL_HOST, SQL_AUTH, SQL_USER and password)",
    ),
    ("error.runtime", "could not start the runtime"),
    (
        "error.instance_running",
        "An agent is already running for the data directory {dir}.",
    ),
    (
        "error.lock_failed",
        "Could not lock the agent instance ({error})",
    ),
    ("error.empty_instance_id", "INSTANCE_ID is empty"),
    (
        "error.no_log",
        "no log available (is the service installed? on Linux it is read with journalctl)",
    ),
    (
        "command.shortcut_file",
        "SQL Audit - Agent Console.lnk",
    ),
    (
        "command.needs_privileges_windows",
        "This command needs an administrator terminal: open PowerShell or Command Prompt with \"Run as administrator\" and repeat it.",
    ),
    (
        "command.needs_privileges_unix",
        "This command needs administrator privileges: repeat it with sudo (for example: sudo sqlaudit-agent console).",
    ),
    ("command.listing", "  {id}  (service {service})"),
    (
        "command.no_agents",
        "There is no agent installed on this computer.",
    ),
    (
        "command.unknown_instance",
        "Instance \"{id}\" does not exist. Installed instances:\n{listing}",
    ),
    (
        "command.several_instances",
        "Several instances are installed; choose one with sqlaudit-agent --instance <id> <subcommand>:\n{listing}",
    ),
    (
        "command.missing_instance_id",
        "missing id after --instance",
    ),
    (
        "command.create_failed",
        "could not create the {name} command: {error}",
    ),
    (
        "command.add_to_path_failed",
        "could not add {dir} to PATH: {error}",
    ),
    (
        "command.create_shortcut_failed",
        "could not create the shortcut: {error}",
    ),
    ("command.delete_failed", "could not delete {path}: {error}"),
    (
        "command.remove_from_path_failed",
        "could not remove {dir} from PATH: {error}",
    ),
    (
        "command.install_from_instance_dir",
        "the {name} command is not created from an instance folder (the service account can modify it): run `command install` from the downloaded, verified release package",
    ),
    (
        "command.cleanup_check_failed",
        "could not check whether any agents remain: {error}",
    ),
    (
        "command.own_refused",
        "On Linux, {name} runs console, status, check, discover, config, install and uninstall. The service itself runs the agent (systemctl status <unit>).",
    ),
    (
        "command.downgrade_refused",
        "the installed agent is version {found} and this executable is {this}: an older version is not installed over a newer one. Install from the {found} or later package.",
    ),
    (
        "command.installed_unknown",
        "older (no version marker)",
    ),
    (
        "command.version_notice",
        "Notice: the {name} command is version {mine} and the agent of instance \"{id}\" is {installed}. To update the command, download the agent version package, verify it with sha256sum -c and run from it: sudo ./agent-bin command install",
    ),
    (
        "command.verified_copy",
        "Using a verified copy of {path}",
    ),
    ("winacl.unreadable", "no readable permissions"),
    (
        "winacl.problem_unreadable",
        "\n  - unreadable permissions: {path}",
    ),
    (
        "winacl.problem_owner",
        "\n  - {sid} owns {path}",
    ),
    (
        "winacl.problem_writer",
        "\n  - {sid} can modify {path}",
    ),
    (
        "winacl.explain_footer",
        "The agent location is not secure: besides Administrators and SYSTEM, others can change what runs:{problems}\nTo fix it, move the agent to a folder under %ProgramFiles% (keep agent.conf and the certificates, uninstall with --keep-data and install again) or run as administrator:\n  {fixes}",
    ),
    (
        "winacl.update_warning",
        "{explanation}\nThe update continues, but until this is fixed the sqlaudit-agent command (administrator) will not run anything from there.",
    ),
    (
        "common.permissions_check_failed",
        "could not check permissions: {error}",
    ),
    (
        "common.permissions_check_failed_bare",
        "could not check permissions",
    ),
    (
        "install.nothing_installed",
        "{why}\nNothing was installed.",
    ),
];

#[cfg(test)]
pub(crate) static TEST_LOCALE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
pub(crate) struct TestLang {
    _lock: std::sync::MutexGuard<'static, ()>,
    prev: Lang,
}

#[cfg(test)]
impl Drop for TestLang {
    fn drop(&mut self) {
        set(self.prev);
    }
}

/// Serializes tests that depend on the process-global locale and sets it to `lang`,
/// restoring the previous locale on drop.
#[cfg(test)]
pub(crate) fn use_lang(lang: Lang) -> TestLang {
    let lock = TEST_LOCALE_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let prev = current();
    set(lang);
    TestLang { _lock: lock, prev }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn placeholders(text: &str) -> Vec<&str> {
        let mut out = Vec::new();
        let mut rest = text;
        while let Some(start) = rest.find('{') {
            let after = &rest[start + 1..];
            let Some(end) = after.find('}') else {
                break;
            };
            out.push(&after[..end]);
            rest = &after[end + 1..];
        }
        out
    }

    #[test]
    fn dictionaries_have_the_same_keys_placeholders_and_no_duplicates() {
        let es_keys: Vec<&str> = ES.iter().map(|(k, _)| *k).collect();
        let en_keys: Vec<&str> = EN.iter().map(|(k, _)| *k).collect();
        assert_eq!(es_keys.len(), en_keys.len());
        assert_eq!(
            es_keys.iter().collect::<BTreeSet<_>>().len(),
            es_keys.len(),
            "duplicate key in ES"
        );
        assert_eq!(
            en_keys.iter().collect::<BTreeSet<_>>().len(),
            en_keys.len(),
            "duplicate key in EN"
        );
        let es_set: BTreeSet<&str> = es_keys.iter().copied().collect();
        let en_set: BTreeSet<&str> = en_keys.iter().copied().collect();
        assert_eq!(es_set, en_set);
        for (key, es) in ES {
            let en = EN.iter().find(|(k, _)| k == key).map(|(_, v)| *v).unwrap();
            assert!(!key.is_empty() && !es.is_empty() && !en.is_empty(), "{key}");
            assert_eq!(
                placeholders(es),
                placeholders(en),
                "placeholders differ for {key}"
            );
        }
    }

    #[test]
    fn resolution_prefers_flag_then_env_then_config_and_ignores_invalid_values() {
        assert_eq!(resolve(Some("en"), Some("es"), Some("es")), Lang::En);
        assert_eq!(resolve(Some("es"), Some("en"), Some("en")), Lang::Es);
        assert_eq!(resolve(None, Some("en"), Some("es")), Lang::En);
        assert_eq!(resolve(None, None, Some("en")), Lang::En);
        assert_eq!(resolve(None, None, None), Lang::Es);
        assert_eq!(resolve(Some("fr"), Some("en"), Some("es")), Lang::En);
        assert_eq!(resolve(Some("fr"), None, Some("en")), Lang::En);
        assert_eq!(resolve(Some("fr"), Some("de"), Some("es")), Lang::Es);
        assert_eq!(resolve(Some("fr"), Some("de"), Some("it")), Lang::Es);
        assert_eq!(resolve(Some(" EN "), None, None), Lang::En);
    }

    #[test]
    fn t_and_t_fmt_use_the_active_language() {
        let _lang = use_lang(Lang::Es);
        assert_eq!(t("screen.status"), "Estado");
        assert_eq!(
            t_fmt("notice.invalid_value", &[("error", "bad port")]),
            "Valor no válido: bad port"
        );
        set(Lang::En);
        assert_eq!(t("screen.status"), "Status");
        assert_eq!(
            t_fmt("notice.invalid_value", &[("error", "bad port")]),
            "Invalid value: bad port"
        );
        assert_eq!(t("unknown.key"), "unknown.key");
    }

    #[test]
    fn operator_cli_strings_are_spanish_by_default_and_english_when_selected() {
        let _lang = use_lang(Lang::Es);
        assert_eq!(
            t("command.no_agents"),
            "No hay ningún agente instalado en este equipo."
        );
        assert_eq!(
            t_fmt("install.nothing_installed", &[("why", "denied")]),
            "denied\nNo se instaló nada."
        );
        set(Lang::En);
        assert_eq!(
            t("command.no_agents"),
            "There is no agent installed on this computer."
        );
        assert_eq!(
            t_fmt("install.nothing_installed", &[("why", "denied")]),
            "denied\nNothing was installed."
        );
        assert!(t("winacl.explain_footer").starts_with("The agent location"));
    }

    #[test]
    fn instance_lock_errors_are_localized() {
        {
            let _lang = use_lang(Lang::Es);
            assert_eq!(
                t_fmt("error.instance_running", &[("dir", "/data")]),
                "Ya hay un agente en ejecución para el directorio de datos /data."
            );
            assert_eq!(
                t_fmt("error.lock_failed", &[("error", "denied")]),
                "No se pudo bloquear la instancia del agente (denied)"
            );
        }
        {
            let _lang = use_lang(Lang::En);
            assert_eq!(
                t_fmt("error.instance_running", &[("dir", "/data")]),
                "An agent is already running for the data directory /data."
            );
            assert_eq!(
                t_fmt("error.lock_failed", &[("error", "denied")]),
                "Could not lock the agent instance (denied)"
            );
        }
    }
}
