pub static ES: &[(&str, &str)] = &[
    (
        "instance_help.named_instance_help",
        "Instancia con nombre: escribe HOST\\INSTANCIA en Host e indica siempre el puerto de esa instancia. Cada instancia lleva su propio agente.",
    ),
    (
        "instance_help.service_name_line",
        "Servicio del agente en Windows: SqlAuditAgent${suffix}",
    ),
    (
        "instance_help.service_name_line_none",
        "Servicio del agente en Windows: SqlAuditAgent$<sufijo del ID> (se muestra al indicar el ID)",
    ),
];

pub static EN: &[(&str, &str)] = &[
    (
        "instance_help.named_instance_help",
        "Named instance: type HOST\\INSTANCE in Host and always set that instance's port. Each instance has its own agent.",
    ),
    (
        "instance_help.service_name_line",
        "Agent service on Windows: SqlAuditAgent${suffix}",
    ),
    (
        "instance_help.service_name_line_none",
        "Agent service on Windows: SqlAuditAgent$<ID suffix> (shown once the ID is entered)",
    ),
];
