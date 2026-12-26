pub static ES: &[(&str, &str)] = &[
    ("remote_view.action_restart", "Reiniciar agente"),
    ("remote_view.action_read_inventory", "Leer bases ahora"),
    (
        "remote_view.explain_restart",
        "El agente se detendrá y el gestor de servicios del servidor lo volverá a arrancar; no se pierden eventos. Recoge la orden en su próxima señal (hasta 30 s, más si está leyendo el inventario) y suele volver en menos de 1 minuto (unos 90 s en Windows con una instalación antigua).",
    ),
    (
        "remote_view.explain_read_inventory",
        "El agente enviará ahora la lista de bases y su inventario, sin reiniciarse. Recoge la orden en su próxima señal (hasta 30 s) y suele terminar en pocos minutos, según el tamaño de la instancia.",
    ),
    (
        "remote_view.block_agent_offline",
        "El agente está desconectado y no puede recibir órdenes.",
    ),
    (
        "remote_view.block_agent_unsupported",
        "Este agente es demasiado antiguo para las acciones remotas: actualízalo primero.",
    ),
    (
        "remote_view.block_restart_not_supported",
        "Nadie volvería a arrancar el agente si se detiene. Motivo del servidor: {reason}",
    ),
    (
        "remote_view.block_not_a_service",
        "El agente no se ejecuta como servicio, así que no puede reiniciarse solo.",
    ),
    (
        "remote_view.block_recovery_not_configured",
        "El gestor de servicios no volvería a arrancar el agente (recuperación sin configurar o incompleta). Corrígela o reinícialo en el servidor.",
    ),
    (
        "remote_view.block_recovery_unverified",
        "El agente no pudo comprobar que su gestor de servicios lo arrancaría de nuevo. Reinícialo en el servidor.",
    ),
    (
        "remote_view.block_inventory_not_supported",
        "Este agente no lee el inventario de bases.",
    ),
    (
        "remote_view.block_order_pending",
        "Ya hay una orden en curso para este agente.",
    ),
    (
        "remote_view.block_restart_too_soon",
        "Ya se pidió un reinicio hace menos de 5 minutos.",
    ),
    (
        "remote_view.block_agent_revoked",
        "La instancia del agente está revocada.",
    ),
    (
        "remote_view.progress_requested",
        "Pedido: el agente aún no lo ha recogido (lo hace en su próxima señal).",
    ),
    (
        "remote_view.progress_received",
        "Recibido por el agente ({at}): {detail}",
    ),
    ("remote_view.wait_restart", "esperando a que vuelva."),
    ("remote_view.wait_read", "esperando la lista de bases."),
    (
        "remote_view.progress_done_restart",
        "Listo: el agente volvió; arrancó {at}.",
    ),
    (
        "remote_view.progress_done_read",
        "Listo: la lista de bases llegó {at}.",
    ),
    (
        "remote_view.progress_expired_received",
        "Vencido: el agente lo recibió pero no confirmó que terminara en 10 minutos.",
    ),
    (
        "remote_view.progress_expired",
        "Vencido: el agente no lo recogió en 10 minutos; ya no se ejecutará.",
    ),
    (
        "remote_view.progress_not_possible",
        "No fue posible: el agente siguió en marcha porque nada lo volvería a arrancar.",
    ),
    (
        "remote_view.progress_cancelled",
        "Cancelado: un reinicio reemplazó esta lectura; el agente lee las bases al arrancar.",
    ),
    (
        "remote_view.progress_unknown",
        "Estado que esta consola no reconoce: {state}",
    ),
    (
        "remote_view.requested_line",
        "{action} · pedido por {user} · {time}",
    ),
    (
        "remote_view.restart_replaces_read",
        " El reinicio reemplaza la lectura de bases pendiente, que queda cancelada; el agente las lee al arrancar.",
    ),
    (
        "remote_view.wait_not_a_service",
        "el agente no se ejecuta como servicio y nadie lo volvería a arrancar. Actualízalo en su servidor o instálalo como servicio.",
    ),
    (
        "remote_view.wait_recovery_not_configured",
        "la recuperación del servicio no lo volvería a arrancar. En su servidor: en Windows, sc.exe failureflag y sc.exe failure para SqlAuditAgent$<sufijo>; en Linux, Restart=always en la unidad; o ejecuta el instalador de un paquete nuevo. Después se aplica sola.",
    ),
    (
        "remote_view.wait_recovery_unverified",
        "el agente no pudo leer la recuperación de su servicio. Mira la causa en Registros de agentes y corrige sus permisos; se aplica sola cuando pueda comprobarla.",
    ),
    (
        "remote_view.wait_other",
        "motivo «{other}». Mira la causa en Registros de agentes.",
    ),
    (
        "remote_view.update_wait_target",
        "La actualización a {version} espera: {why}",
    ),
    ("remote_view.update_wait", "La actualización espera: {why}"),
    ("remote_view.select_agent", "Selecciona un agente"),
    ("remote_view.no_agent", "La instancia no tiene agente"),
    (
        "remote_view.not_supported",
        "Este plano de control no admite acciones remotas",
    ),
    ("remote_view.manual_command_label", "comando manual"),
    ("remote_view.title", "ACCIONES DEL AGENTE"),
    (
        "remote_view.subtitle",
        "{agent} · instancia {instance} · horas en {zone}",
    ),
    ("remote_view.hints", "r actualiza · Esc vuelve"),
    ("remote_view.back", "← Volver (Esc)"),
    ("remote_view.refresh", "Actualizar (r)"),
    ("remote_view.asking_server", "Consultando al servidor…"),
    ("remote_view.sending", "Enviando…"),
    (
        "remote_view.confirm_action",
        "Confirmar: {action} (Enter)",
    ),
    ("remote_view.cancel", "Cancelar (Esc)"),
    (
        "remote_view.manual_restart_hint",
        "Para reiniciar el agente a mano, ejecuta en su servidor:",
    ),
    ("remote_view.copy_key", "Copiar ({key})"),
    ("remote_view.history", "HISTORIAL"),
    (
        "remote_view.no_orders",
        "Aún no se ha pedido nada a este agente.",
    ),
];

pub static EN: &[(&str, &str)] = &[
    ("remote_view.action_restart", "Restart agent"),
    ("remote_view.action_read_inventory", "Read databases now"),
    (
        "remote_view.explain_restart",
        "The agent will stop and the server's service manager will start it again; no events are lost. It picks up the order on its next heartbeat (up to 30 s, longer if it is reading the inventory) and usually comes back in under 1 minute (about 90 s on Windows with an old installation).",
    ),
    (
        "remote_view.explain_read_inventory",
        "The agent will now send the database list and its inventory, without restarting. It picks up the order on its next heartbeat (up to 30 s) and usually finishes within a few minutes, depending on the instance size.",
    ),
    (
        "remote_view.block_agent_offline",
        "The agent is offline and cannot receive orders.",
    ),
    (
        "remote_view.block_agent_unsupported",
        "This agent is too old for remote actions: update it first.",
    ),
    (
        "remote_view.block_restart_not_supported",
        "Nothing would start the agent again if it stopped. Server reason: {reason}",
    ),
    (
        "remote_view.block_not_a_service",
        "The agent is not running as a service, so it cannot restart itself.",
    ),
    (
        "remote_view.block_recovery_not_configured",
        "The service manager would not start the agent again (recovery settings missing or incomplete). Fix them, or restart it on the server.",
    ),
    (
        "remote_view.block_recovery_unverified",
        "The agent could not verify that its service manager would start it again. Restart it on the server.",
    ),
    (
        "remote_view.block_inventory_not_supported",
        "This agent does not read the database inventory.",
    ),
    (
        "remote_view.block_order_pending",
        "There is already an order in progress for this agent.",
    ),
    (
        "remote_view.block_restart_too_soon",
        "A restart was already requested less than 5 minutes ago.",
    ),
    (
        "remote_view.block_agent_revoked",
        "The agent's instance is revoked.",
    ),
    (
        "remote_view.progress_requested",
        "Requested: the agent has not picked it up yet (it does on its next heartbeat).",
    ),
    (
        "remote_view.progress_received",
        "Received by the agent ({at}): {detail}",
    ),
    ("remote_view.wait_restart", "waiting for it to come back."),
    ("remote_view.wait_read", "waiting for the database list."),
    (
        "remote_view.progress_done_restart",
        "Done: the agent came back; it started at {at}.",
    ),
    (
        "remote_view.progress_done_read",
        "Done: the database list arrived at {at}.",
    ),
    (
        "remote_view.progress_expired_received",
        "Expired: the agent received it but did not confirm completion within 10 minutes.",
    ),
    (
        "remote_view.progress_expired",
        "Expired: the agent did not pick it up within 10 minutes; it will not run.",
    ),
    (
        "remote_view.progress_not_possible",
        "Not possible: the agent kept running because nothing would start it again.",
    ),
    (
        "remote_view.progress_cancelled",
        "Cancelled: a restart replaced this read; the agent reads the databases on startup.",
    ),
    (
        "remote_view.progress_unknown",
        "State this console does not recognize: {state}",
    ),
    (
        "remote_view.requested_line",
        "{action} · requested by {user} · {time}",
    ),
    (
        "remote_view.restart_replaces_read",
        " The restart replaces the pending database read, which is cancelled; the agent reads the databases on startup.",
    ),
    (
        "remote_view.wait_not_a_service",
        "the agent does not run as a service and nothing would start it again. Update it on its server or install it as a service.",
    ),
    (
        "remote_view.wait_recovery_not_configured",
        "the service recovery would not start it again. On its server: on Windows, sc.exe failureflag and sc.exe failure for SqlAuditAgent$<suffix>; on Linux, Restart=always in the unit; or run the installer of a new package. Then it applies by itself.",
    ),
    (
        "remote_view.wait_recovery_unverified",
        "the agent could not read its service recovery. Check the cause in Agent logs and fix its permissions; it applies by itself once it can verify it.",
    ),
    (
        "remote_view.wait_other",
        "reason “{other}”. Check the cause in Agent logs.",
    ),
    (
        "remote_view.update_wait_target",
        "The update to {version} is waiting: {why}",
    ),
    ("remote_view.update_wait", "The update is waiting: {why}"),
    ("remote_view.select_agent", "Select an agent"),
    ("remote_view.no_agent", "The instance has no agent"),
    (
        "remote_view.not_supported",
        "This control plane does not support remote actions",
    ),
    ("remote_view.manual_command_label", "manual command"),
    ("remote_view.title", "AGENT ACTIONS"),
    (
        "remote_view.subtitle",
        "{agent} · instance {instance} · times in {zone}",
    ),
    ("remote_view.hints", "r refresh · Esc back"),
    ("remote_view.back", "← Back (Esc)"),
    ("remote_view.refresh", "Refresh (r)"),
    ("remote_view.asking_server", "Asking the server…"),
    ("remote_view.sending", "Sending…"),
    ("remote_view.confirm_action", "Confirm: {action} (Enter)"),
    ("remote_view.cancel", "Cancel (Esc)"),
    (
        "remote_view.manual_restart_hint",
        "To restart the agent manually, run on its server:",
    ),
    ("remote_view.copy_key", "Copy ({key})"),
    ("remote_view.history", "HISTORY"),
    ("remote_view.no_orders", "Nothing has been requested for this agent yet."),
];
