pub static ES: &[(&str, &str)] = &[
    ("scripts_view.kind_text", "texto"),
    ("scripts_view.generate_first", "Genera un script primero"),
    ("scripts_view.copy_label", "script SQL"),
    ("scripts_view.title", "SCRIPTS SQL"),
    ("scripts_view.instance_subtitle", "instancia {instance}"),
    (
        "scripts_view.hints",
        "j/k script · Tab opciones · Enter generar · c copiar · s guardar · Esc cerrar",
    ),
    ("scripts_view.back_instances", "← Instancias (Esc)"),
    ("scripts_view.loading", "Cargando scripts…"),
    ("scripts_view.retry", "Reintentar (r)"),
    ("scripts_view.empty_title", "No hay scripts disponibles"),
    (
        "scripts_view.empty_body",
        "El plano de control devolvió un catálogo de scripts vacío.",
    ),
    ("scripts_view.no_options", "Este script no tiene opciones."),
    (
        "scripts_view.options_hint_active",
        "OPCIONES · escribe para editar · Tab/↑↓ campo · Enter generar · Esc vuelve a la lista",
    ),
    (
        "scripts_view.options_hint_idle",
        "OPCIONES · haz clic en un campo o pulsa Tab para editar · vacío usa el valor predeterminado del servidor",
    ),
    ("scripts_view.generating", "Generando…"),
    ("scripts_view.generate", "Generar (Enter)"),
    ("scripts_view.copy", "Copiar (c)"),
    ("scripts_view.save", "Guardar .sql (s)"),
    (
        "scripts_view.generate_hint",
        "Pulsa Generar para renderizar el T-SQL de esta instancia.",
    ),
];

pub static EN: &[(&str, &str)] = &[
    ("scripts_view.kind_text", "text"),
    ("scripts_view.generate_first", "Generate a script first"),
    ("scripts_view.copy_label", "SQL script"),
    ("scripts_view.title", "SQL SCRIPTS"),
    ("scripts_view.instance_subtitle", "instance {instance}"),
    (
        "scripts_view.hints",
        "j/k script · Tab options · Enter generate · c copy · s save · Esc close",
    ),
    ("scripts_view.back_instances", "← Instances (Esc)"),
    ("scripts_view.loading", "Loading scripts…"),
    ("scripts_view.retry", "Retry (r)"),
    ("scripts_view.empty_title", "No scripts available"),
    (
        "scripts_view.empty_body",
        "The control plane returned an empty script catalog.",
    ),
    ("scripts_view.no_options", "This script has no options."),
    (
        "scripts_view.options_hint_active",
        "OPTIONS · type to edit · Tab/↑↓ field · Enter generate · Esc back to the list",
    ),
    (
        "scripts_view.options_hint_idle",
        "OPTIONS · click a field or press Tab to edit · empty uses the server's default",
    ),
    ("scripts_view.generating", "Generating…"),
    ("scripts_view.generate", "Generate (Enter)"),
    ("scripts_view.copy", "Copy (c)"),
    ("scripts_view.save", "Save .sql (s)"),
    (
        "scripts_view.generate_hint",
        "Press Generate to render this instance's T-SQL.",
    ),
];
