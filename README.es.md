<p align="center">
  <img src="brand/png/mark-128.png" width="112" height="112" alt="Logotipo de SQL Audit">
</p>

<h1 align="center">SQL Audit</h1>

<p align="center"><strong>Auditoría centralizada de SQL Server, autoalojada.</strong><br>
Un agente liviano en Rust en cada servidor de base de datos envía los eventos de auditoría por gRPC con mTLS a un plano de control en Go con SQLite embebido, consolas web, de escritorio nativa y de terminal, alertas, evidencia firmada y copias de seguridad cifradas. Inicio de sesión contra directorio AD/LDAP con MFA TOTP opcional — sin requerir SSO.</p>

<p align="center">
  <a href="https://github.com/Luisgarmendia/sql-audit/actions/workflows/ci-linux.yml"><img src="https://github.com/Luisgarmendia/sql-audit/actions/workflows/ci-linux.yml/badge.svg" alt="CI"></a>
  <a href="https://github.com/Luisgarmendia/sql-audit/releases/latest"><img src="https://img.shields.io/github/v/release/Luisgarmendia/sql-audit" alt="Última versión"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="Licencia: MIT"></a>
  <img src="https://img.shields.io/badge/platform-Windows%20%7C%20Linux-informational" alt="Plataformas: Windows y Linux">
</p>

<p align="center">
  <a href="README.md">English</a> ·
  <a href="https://luisgarmendia.github.io/sql-audit/">Sitio web</a> ·
  <a href="https://github.com/Luisgarmendia/sql-audit/releases/latest">Descargar</a> ·
  <a href="docs/README.md">Documentación</a>
</p>

---

SQL Audit reúne en un solo lugar, bajo su propio control, la trazabilidad de auditoría de SQL Server de toda una flota. Cada servidor de base de datos recibe un agente pequeño en Rust que lee los archivos de auditoría de SQL Server (`.sqlaudit`) y los catálogos del sistema, mantiene un búfer local en disco y reporta los eventos por gRPC con TLS mutuo. Un único demonio en Go (`controld`) guarda todo en SQLite embebido, sirve la API y la consola web, ejecuta las reglas de alarma, administra los certificados de los agentes mediante una autoridad certificadora interna y verifica la integridad.

Pensado para DBA y equipos de seguridad y cumplimiento de SQL Server que necesitan auditoría centralizada sin enviar los datos de auditoría a la nube. Windows y Linux. Licencia MIT. La versión 1 apunta a Microsoft SQL Server.

## Capturas de pantalla

Capturas reales del producto (interfaz en español). Las capturas web son de una instancia de demostración que todavía no tiene eventos ni agentes en línea, por lo que se ven algunos estados vacíos y los controles disponibles; las capturas de escritorio de abajo usan datos sintéticos de demostración.

<p align="center">
  <img src="docs/images/screenshots/dashboard.png" width="860" alt="Panel de SQL Audit con la banda de atención, salud de integridad y entregas, widgets de inicios de sesión fallidos y flota">
</p>
<p align="center"><em>Panel: banda de atención, salud de integridad y entregas, inicios de sesión fallidos y flota.</em></p>

<p align="center">
  <img src="docs/images/screenshots/alarms.png" width="860" alt="Vista de alarmas de SQL Audit con incidentes, reglas configuradas, ventanas de mantenimiento y el catálogo de alarmas recomendadas">
</p>
<p align="center"><em>Alarmas: incidentes, reglas configuradas, ventanas de mantenimiento y catálogo de alarmas recomendadas.</em></p>

<p align="center">
  <img src="docs/images/screenshots/agents.png" width="860" alt="Vista de agentes de SQL Audit con la tabla de agentes registrados en su estado vacío">
</p>
<p align="center"><em>Agentes: servicios de agente registrados y columnas de salud de la auditoría (estado vacío antes del primer reporte).</em></p>

<p align="center">
  <img src="docs/images/screenshots/integrity.png" width="860" alt="Vista de integridad de SQL Audit para una instancia con reconciliación, sellos de integridad y acciones de sellar, exportar y verificar">
</p>
<p align="center"><em>Integridad: reconciliación por instancia, sellos de integridad y acciones para sellar, exportar y verificar.</em></p>

### Consola de escritorio

Capturas reales de la consola de escritorio nativa GPUI (`sql-audit-desktop`, interfaz en español, tema oscuro) con datos sintéticos de demostración en `SQL-DEV-01` y `SQL-PROD-01`. Está pensada para teclado y usa la misma API HTTP que la consola web.

<table>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/images/screenshots/desktop-panel.png" alt="Vista Panel de la consola de escritorio nativa de SQL Audit en tema oscuro con salud de auditoría, tarjetas de integridad y entregas, gráfica de actividad y eventos de demostración en SQL-DEV-01 y SQL-PROD-01">
      <br><em>Panel de escritorio: resumen de 24 h, salud de auditoría y eventos sintéticos de demostración.</em>
    </td>
    <td width="50%" valign="top">
      <img src="docs/images/screenshots/desktop-audit.png" alt="Vista Registro de auditoría de la consola de escritorio nativa de SQL Audit con búsqueda, filtros, pestañas de categoría y eventos de demostración agrupados">
      <br><em>Registro de auditoría de escritorio: tabla agrupada, búsqueda, filtros y vista plana.</em>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/images/screenshots/desktop-alarms.png" alt="Vista Alarmas de la consola de escritorio nativa de SQL Audit sin incidentes abiertos y con una regla activa de inicios de sesión fallidos repetidos">
      <br><em>Alarmas de escritorio: una regla de plantilla activa y catálogo de recomendadas.</em>
    </td>
    <td width="50%" valign="top">
      <img src="docs/images/screenshots/desktop-settings.png" alt="Vista Ajustes de la consola de escritorio nativa de SQL Audit con barra agrupada de apariencia, almacenamiento, copias, seguridad y canales de notificación">
      <br><em>Ajustes de escritorio: barra agrupada de apariencia, almacenamiento, copias, seguridad y canales.</em>
    </td>
  </tr>
</table>

## Inicio rápido

Descargue la última versión desde [GitHub Releases](https://github.com/Luisgarmendia/sql-audit/releases/latest) y verifique los archivos `.sha256` antes de ejecutar cualquier artefacto.

| Plataforma | Artefacto de la versión | Qué es |
|---|---|---|
| Windows | `sqlaudit-platform-setup-<version>.exe` | Instalador modular de la plataforma con roles **Completo** (predeterminado), **Servidor** y **Cliente** (asistente o `/role=full\|server\|client`). Completo instala `controld` como servicio de Windows junto con la fábrica de agentes, la consola de escritorio, `sqlaudit-tui`, accesos directos y una configuración local de cliente lista; Servidor instala solo el servicio y la fábrica de agentes para un host sin consolas; Cliente instala solo la consola de escritorio y la TUI para una estación remota (`SERVER_URL`, `CA_CERT` opcional; sin servicio, directorio de datos ni requisito de token de administrador). Completo y Servidor eligen un modo de publicación del portal: **Solo local** (HTTP en loopback), **Directo** (`controld` con HTTPS, 443 por defecto) o **IIS** como proxy inverso HTTPS. Incluye `.sha256` y `.manifest.json`. |
| Linux amd64 | `sqlaudit-controld-<version>-linux-amd64.tar.gz` | Demonio `controld` estático con la consola web embebida. Desde el directorio extraído, se instala como servicio systemd reforzado con `sudo ./controld install-service`. |
| Linux amd64 | `sqlaudit-agent-<version>-linux-amd64.tar.gz` | `agent-bin` estático para los servidores de base de datos. Desde el directorio extraído (junto a su paquete de configuración generado), se instala como servicio systemd reforzado con `sudo ./agent-bin install --config ./agent.conf`. |

La versión también publica `latest.json` y `latest.json.sig`, el descriptor de actualización firmado que usa el plano de control.

Después de instalar, consulte la [guía de despliegue](docs/operations/deploy-and-rollback.md) para registrar una instancia de SQL Server, generar el paquete o instalador de su agente y aplicar los scripts de auditoría generados. Para un servidor Windows del plano de control con estaciones de trabajo remotas, HTTPS directo o publicación por IIS, siga el [runbook de despliegue remoto](docs/operations/remote-deployment.md).

- [Configuración local](docs/operations/local-setup.md) — desde un clon nuevo hasta un plano de control, consola web, consola de escritorio y agente funcionando en una sola máquina.
- [Desplegar y revertir](docs/operations/deploy-and-rollback.md) — instalador, ciclo de vida de los servicios, aprovisionamiento de agentes, actualización y reversión.
- [Despliegue remoto](docs/operations/remote-deployment.md) — roles del instalador, modos de publicación del portal (Solo local/Directo/IIS), renovación del certificado TLS del portal y configuración de clientes remotos.
- [`controld` en Linux](docs/operations/controld-on-linux.md) y [agente en Linux](docs/operations/agent-on-linux.md) — instalación con systemd, HTTPS, firewall y refuerzo del servicio.

Inicio rápido de desarrollo local: siga [Configuración local](docs/operations/local-setup.md) (`make web-install`, `make build`, `make test` y luego ejecute `controld`), o vaya directamente a [Compilación y desarrollo](#compilación-y-desarrollo).

## Qué incluye

### Recolección de auditoría de SQL Server

- El agente en Rust lee en modo solo lectura los archivos de auditoría de SQL Server y los catálogos del sistema, normaliza los eventos al contrato compartido `audit/v1`, mantiene un cursor y guarda un búfer en disco local cuando el plano de control no está disponible.
- El tráfico del agente es siempre gRPC sobre TLS mutuo. El plano de control ejecuta una autoridad certificadora interna, registra una identidad y un certificado de cliente por agente, renueva los certificados y verifica la revocación en cada RPC y en cada lote.
- Cada latido reporta la salud de la auditoría (auditoría activada o detenida, errores de lectura, cobertura de archivos, avisos del modo de lectura y espacio libre en disco), para que una instancia que dejó de auditar en silencio aparezca en la consola.
- Las instantáneas de inventario conservan por instancia el catálogo de bases de datos, tablas y columnas de SQL Server, con las clasificaciones de sensibilidad cuando existen, y permiten seguir tablas y procedimientos.

### Registro de auditoría agrupado y exclusiones de ruido

- El registro de auditoría agrupa una consulta o un lote en una fila padre de tipo **Consulta/lote** con sentencias hijas desplegables y sus conteos, en lugar de mostrar decenas de filas de acciones separadas.
- Las sentencias largas que SQL Server divide se colapsan en partes numeradas con sus desplazamientos y avisos cuando faltan partes o están incompletas. El detalle del evento muestra el SQL completo por defecto, permite **Copiar SQL** y conserva un interruptor de **Vista plana** para el listado por evento.
- La API agrupada es `GET /api/events?grouped=1`; el listado plano `GET /api/events` sigue disponible. Las lecturas agrupadas analizan una ventana reciente acotada y muestran un aviso no bloqueante cuando el resultado se recortó (`scan_capped`).
- Filtros, búsqueda, paginación, vistas por instancia y por base de datos, detalle del evento, línea de tiempo y navegación desde incidentes funcionan sobre los mismos eventos almacenados.
- Las **exclusiones de ruido** son reglas glob (`principal`, `database`, `action`, `object`, `client_host`, `host_name`, `application`) que el agente evalúa dentro de su consulta SQL. Los eventos excluidos siguen en los archivos `.sqlaudit` de SQL Server; cambiar o borrar una regla deja de ocultar eventos en el siguiente refresco de configuración sin volver a ejecutar ningún script de SQL Server.

### Alarmas, incidentes y notificaciones

- Las reglas de alarma combinan un filtro, agrupación, umbral, ventana deslizante y acción de notificación. Cuando se supera el umbral se abren incidentes por regla y grupo; los incidentes registran reconocimiento y resolución, actividad, notas del equipo, eventos relacionados, desglose y exportación CSV.
- El **catálogo de alarmas recomendadas** ofrece plantillas listas (patrones de inicios de sesión fallidos, cambios de privilegios, cambios fuera de horario, cambios de línea base, acceso a datos clasificados y más) que se previsualizan y activan de forma explícita; nada se activa automáticamente.
- Las **ventanas de mantenimiento** suprimen las notificaciones de alarmas mientras están activas, sin detener la creación de incidentes ni la cobertura de eventos; los avisos de salud de la auditoría no se ven afectados.
- Los canales de notificación reutilizables admiten **correo (SMTP), webhook, Slack y Teams**, con reintentos para errores transitorios, historial de entregas y categorías de resultado. Las reglas de alarma, los avisos de salud de la auditoría y los informes programados se enrutan por estos canales.

### Integridad, evidencia firmada y archivo

- La **reconciliación** compara los eventos entregados por archivo de auditoría con los eventos almacenados desde que se inició el agente, y expone problemas de búfer, duplicados o reintentos.
- Los **sellos de integridad** cubren horas UTC cerradas con una cadena de hashes SHA-256 por instancia. La verificación detecta eventos modificados, agregados o eliminados y una cadena rota. Los sellos se pueden exportar como JSON para anclarlos fuera del servidor; la consola muestra horas faltantes y salud de cobertura.
- Los **paquetes de evidencia firmados** exportan un incidente o un rango filtrado de eventos como un ZIP con `events.jsonl`, `manifest.json` y una firma Ed25519 sobre el manifiesto. La clave pública se puede exportar desde Ajustes, y `controld` verifica el paquete sin conexión, sin la base de datos ni el directorio de datos:

  ```sh
  controld verify-evidence evidence.zip --public-key archive-public.pem
  ```

- El **archivo en frío** escribe los días antiguos en archivos JSONL comprimidos con gzip y manifiestos firmados, que se verifican sin conexión con `controld verify-archive`. Los eventos archivados se pueden consultar desde la API con los mismos filtros y contrato agrupado.

### Informes, línea de tiempo y panel

- **Panel**: banda de atención (`Requiere atención`), totales de eventos, fallos, DDL y permisos comparados con la ventana anterior, gráfico de actividad, desglose por base de datos, objeto y aplicación, inicios de sesión fallidos, cambios recientes, conteo de alarmas, estado de la flota y de los agentes y salud de la flota.
- **Informes de gestión**: informes por principal, por instancia, de riesgo y de tendencias comparados con el período anterior; decisiones guardadas (`revisado`, `justificado`, `requiere_accion`); exportación a CSV y PDF; **informes programados** diarios o semanales que notifican a los canales y conservan los últimos archivos generados.
- **Línea de tiempo**: vista cronológica de un principal o una IP de cliente (o ambos) entre instancias y bases de datos, agrupada por día en la zona horaria de la plataforma.

### Actualizaciones en tiempo real

- El plano de control expone `GET /api/stream` (Server-Sent Events) sobre el mismo listener HTTP, autenticación bearer y política de rutas (cualquier administrador o viewer). Las consolas web y de escritorio muestran estado en vivo o de reconexión y avisos emergentes descartables, y actualizan las vistas afectadas al recibir eventos de auditoría, incidentes, estado de agentes, copias de seguridad, informes, archivo, integridad, ajustes y seguridad. La reconexión reanuda desde el último identificador de evento con actualización completa ante un resync, y el sondeo de respaldo corre cada 60 s mientras el canal está en vivo (cada 15 s si está desconectado). Los eventos nuevos de ingesta también despiertan antes al evaluador de alarmas. Consulte [Actualizaciones reactivas en tiempo real](docs/features/realtime/README.md).

### Copias de seguridad y retención

- La retención elimina los eventos anteriores a la ventana configurada (90 días por defecto; `0` conserva los eventos indefinidamente) y mantiene la base SQLite en modo WAL.
- Las **copias de seguridad cifradas** generan un archivo `.sqlbackup` con la instantánea consistente de la base, la autoridad certificadora interna y la clave maestra, cifrado con argon2id y AES-256-GCM en bloques autenticados de 1 MiB (formato versión 2, sin límite de tamaño artificial más allá del disco y el sistema de archivos).
- Las copias se pueden descargar a demanda (`POST /api/backup`) o configurar como **copias programadas diarias o semanales** hacia una carpeta de destino con retención por cantidad (`retention_count`, 1–50, 7 por defecto). La frase de contraseña nunca se almacena.
- La restauración se hace con `controld restore-backup`, que acepta copias `.sqlbackup` v1 y v2 y `.zip` heredadas y las verifica antes de tocar el directorio de datos.

### Control de acceso y seguridad

- Dos roles (`admin`, `viewer`) con una tabla de políticas por ruta.
- **Inicio de sesión contra directorio AD/LDAP** con asignación de rol, **MFA TOTP** opcional (inscripción con URI `otpauth://` para autenticador, códigos de recuperación de un solo uso y restablecimiento administrativo con `controld mfa-reset`) y limitación de intentos de inicio de sesión. No requiere SSO ni un proveedor de identidad externo.
- **Token de administrador de emergencia** permanente, **tokens de API con alcance** (`read`/`admin`, vencimiento opcional, rotación y revocación) y **sesiones** de directorio que los administradores pueden listar y revocar. La consola de escritorio lee los archivos locales `admin.token` solo cuando la dirección del API resuelta es loopback; para hosts remotos hace falta un token explícito (`--token`, `SQLAUDIT_TOKEN`, `--token-file` o `SQLAUDIT_TOKEN_FILE`) o inicio de sesión contra directorio.
- La **trazabilidad de acciones administrativas** registra las mutaciones hechas con rol administrador (actor, método, ruta y estado final; sin cadenas de consulta, cuerpos ni secretos).
- Los secretos que guarda el plano de control —contraseñas SQL, clave de la CA, contraseñas de SMTP/LDAP, secretos TOTP, URL de canales y la clave de firma del archivo— se sellan con AES-256-GCM bajo la clave maestra. En Windows la clave maestra puede protegerse con DPAPI; en otros sistemas es un archivo `0600` (o se suministra con `CONTROLD_MASTER_KEY`).
- Notas de seguridad para evaluadores: el archivo de base de datos SQLite no está cifrado en su totalidad (proteja el directorio de datos con permisos del sistema operativo y cifrado de disco), la MFA es opcional y aplica solo a inicios de sesión de directorio, y el token de administrador de emergencia y los tokens de API no pueden usar MFA por diseño. Consulte [Clasificación de datos](docs/security/data-classification.md) y el [Modelo de amenazas](docs/security/threat-model.md).
- Política de destinos salientes: los **directorios LDAP/AD y relés SMTP** configurados por el administrador pueden estar en loopback o redes privadas (RFC1918/ULA de IPv6), mientras que las direcciones link-local (incluidos metadatos de nube), multicast y no especificadas siguen bloqueadas; los **webhooks, Slack, Teams y canales de notificación** mantienen la política estricta que además rechaza loopback y direcciones privadas, reevaluada al guardar, al resolver DNS y en cada redirección.
- Sin telemetría del producto. El plano de control consulta GitHub Releases al iniciar y cada hora para obtener el descriptor de actualización firmado (`latest.json`) y descarga el instalador desde GitHub solo cuando un administrador aplica una actualización; las demás conexiones salientes van solo a los servidores SMTP, LDAP y webhooks que usted configure. Los agentes se conectan a SQL Server y al plano de control.

### Despliegue, roles del instalador y TLS del portal

- **Roles del instalador**: un mismo instalador de Windows ofrece **Completo** (servicio, fábrica de agentes, consola de escritorio, TUI, accesos directos y configuración local de cliente), **Servidor** (solo servicio y fábrica de agentes; el token de administrador permanece en el directorio de datos) y **Cliente** (solo consola de escritorio y TUI para estaciones de operadores, configuradas con `SERVER_URL` y `CA_CERT` opcional, sin servicio, directorio de datos ni token local de administrador), elegido en el asistente o con `/role=full|server|client`. El rol queda registrado y se conserva al actualizar; cambiar de rol exige desinstalar primero.
- **Modos de publicación del portal**: Completo y Servidor eligen **Solo local** (solo HTTP en loopback), **Directo** (`controld` termina HTTPS con cadena de certificado y clave PEM; 443 por defecto) o **IIS** (IIS termina HTTPS y hace proxy inverso hacia `controld` en loopback). El modo IIS requiere IIS, URL Rewrite y ARR instalados, más un certificado válido con clave privada en `LocalMachine\My` o un enlace HTTPS existente; las comprobaciones previas se ejecutan antes de cualquier cambio, el certificado lo administra IIS/Windows y el instalador crea el sitio dedicado, el grupo de aplicaciones, el enlace HTTPS con SNI, la regla de reescritura, la configuración de ARR y la regla de firewall; ante fallos o al desinstalar revierte o elimina solo esos objetos de IIS propios del instalador. En modo Directo el certificado y la clave se guardan como archivos administrados en el directorio de datos (`portal-tls.crt`/`portal-tls.key`).
- **Ayudas del asistente**: lista desplegable de zona horaria (419 zonas IANA más mantener la actual), botones **Examinar…** para los campos de certificado, clave y CA (las rutas escritas o pegadas siguen valiendo), iconos **i** de información por campo, zona horaria opcional de la plataforma aplicada tras iniciar con el mejor esfuerzo, y apertura de puertos de Windows Firewall para el portal cuando se ejecuta con elevación (mejor esfuerzo).
- **Renovación TLS del portal**: en modo Directo `controld` recarga en caliente el par de certificado y clave configurado (consulta cada 15 s y comprobación limitada en el handshake) sin reiniciar el servicio, por lo que herramientas ACME externas pueden escribir los archivos administrados. Los administradores pueden consultar y reemplazar el par activo en la consola web **Ajustes › General › Certificado TLS** o en la consola de escritorio **Ajustes › Servidor › Certificado del portal**, o mediante `GET`/`PUT /api/settings/tls` (solo administradores, cuerpo JSON de hasta 256 KiB); el reemplazo se valida (certificado, clave, correspondencia, vigencia y host) y es atómico con reversión. En modo IIS `/api/settings/tls` informa `managed:false`; renueve en IIS/Windows. Consulte [Despliegue remoto](docs/operations/remote-deployment.md#renew-the-portal-tls-certificate-direct-mode).

### Plataformas y consolas

- **Consola web**: aplicación SPA en Svelte 5 + Vite embebida en el binario `controld`; sin CDN ni fuentes externas y funciona sin conexión.
- **Consola de escritorio nativa**: Rust + GPUI (`sql-audit-desktop`) sobre la misma API HTTP, instalada por el instalador de Windows.
- **Interfaces de terminal**: `sqlaudit-tui` es un panel de triaje solo lectura, manejado por teclado, para SSH y Windows Server Core (Panel, Registro de auditoría, Alarmas, Agentes); `sqlaudit-agent console` administra el agente en Linux y Windows.
- **Servidores**: instalador de Windows y despliegue con systemd en Linux para el plano de control; agentes en Windows y Linux (incluido SQL Server sobre Linux). El instalador de Windows también aprovisiona agentes.

## Arquitectura

<p align="center">
  <img src="docs/images/c4-containers.svg" alt="Diagrama de contenedores C4: archivos de auditoría de SQL Server, agente Rust, plano de control Go controld con SQLite embebido, SPA web y consola de escritorio" width="860">
</p>

`controld` es un único demonio en Go con SQLite embebido (`modernc.org/sqlite`, Go puro, sin cgo), ingesta gRPC, API HTTP, interfaz web embebida, motor de alarmas, fábrica de agentes y CA interna. El agente es el único componente que habla con SQL Server. Los front ends (web, escritorio, TUI) usan la misma API HTTP.

- [Notas de arquitectura](docs/architecture.md) — notas originales de arquitectura, autenticación, copias de seguridad, certificados y comportamiento del plano de control.
- [Contenedores C4](docs/architecture/c4-containers.md) — vista actual de contenedores y responsabilidades.
- [Contexto del sistema C4](docs/architecture/c4-context.md) y [Despliegue](docs/architecture/deployment.md) — personas, sistemas externos, hosts, puertos y rutas por defecto.
- [Mapa de documentación](docs/README.md) — punto de entrada a arquitectura, ADR, seguridad, operaciones, API y documentos de funcionalidades.

## Seguridad y autenticación

Reporte vulnerabilidades en privado siguiendo [SECURITY.md](SECURITY.md); no abra issues públicos para ellos.

- [Autenticación y autorización](docs/security/auth.md) — identidad mTLS del agente, token de administrador, tokens de API con alcance, sesiones de directorio, MFA TOTP, roles y políticas por ruta.
- [Control de acceso](docs/features/access-control/README.md) — cómo funcionan el inicio de sesión de directorio, la MFA, los tokens, las sesiones y la trazabilidad administrativa.
- [Clasificación de datos](docs/security/data-classification.md) — qué almacena la plataforma, por dónde viaja el texto de las sentencias y cómo se protegen los secretos.
- [Modelo de amenazas](docs/security/threat-model.md) — límites de confianza, análisis STRIDE, controles presentes y brechas residuales.
- [Paquetes de evidencia firmados](docs/operations/evidence-package.md) y [Integridad de la auditoría](docs/operations/audit-integrity.md) — sellos, reconciliación, exportación y verificación sin conexión.
- [Copiar y restaurar](docs/operations/runbooks/backup-and-restore.md) — copias cifradas, manejo de la frase de contraseña y restauración.

## Documentación

La documentación técnica está en [docs/README.md](docs/README.md) (en inglés).

| Área | Punto de partida |
|---|---|
| Ejecutarlo localmente | [Configuración local](docs/operations/local-setup.md) |
| Desplegar, actualizar, revertir | [Desplegar y revertir](docs/operations/deploy-and-rollback.md), [Despliegue remoto](docs/operations/remote-deployment.md) |
| Plano de control / agentes en Linux | [`controld` en Linux](docs/operations/controld-on-linux.md), [agente en Linux](docs/operations/agent-on-linux.md), [SQL Server en Linux](docs/operations/sql-server-on-linux.md) |
| API HTTP y gRPC | [API HTTP](docs/api/http.md), [API gRPC de auditoría](docs/api/grpc-audit.md) |
| Funcionalidades | [Ingesta de auditoría](docs/features/audit-ingestion/README.md), [Registro de auditoría](docs/features/audit-log/README.md), [Exclusiones de ruido](docs/features/noise-exclusions/README.md), [Alarmas](docs/features/alarms/README.md), [Catálogo de alarmas](docs/features/alert-catalog/README.md), [Canales de notificación](docs/features/notification-channels/README.md), [Salud de la auditoría del agente](docs/features/agents/README.md), [Informes](docs/features/reports/README.md), [Panel y atención](docs/features/dashboard-attention/README.md), [Actualizaciones en tiempo real](docs/features/realtime/README.md), [Instancias y certificados](docs/features/instances-and-certificates/README.md), [Control de acceso](docs/features/access-control/README.md), [Inventario](docs/features/inventory-tracking/README.md), [Almacenamiento y retención](docs/features/storage-and-retention/README.md) |
| Operaciones | [Configuración](docs/operations/config.md), [Errores](docs/operations/errors.md), [Panel TUI](docs/operations/tui-panel.md), [Consola del agente](docs/operations/agent-console.md), [Procedimiento de versión](docs/operations/release.md), [Runbook del archivo](docs/operations/runbooks/archive.md), [Revocar un agente](docs/operations/runbooks/revoke-an-agent.md), [Reinstalar o actualizar un agente](docs/operations/runbooks/reinstall-an-agent.md) |

## Compilación y desarrollo

### Estructura

```
agent/            espacio de trabajo Cargo en Rust (librería agent-core, binario agent-bin)
control-plane/    módulo Go github.com/sqlaudit/control-plane
  cmd/controld/   punto de entrada del demonio
  internal/       ingest, store, rules, factory, api
proto/            módulo buf; contrato gRPC/eventos (audit/v1)
web/              código fuente de la interfaz web Svelte 5 + Vite
  src/            vistas, componentes y constantes compartidas
desktop/          consola de escritorio nativa GPUI (crate Rust sql-audit-desktop)
docs/             arquitectura y estándares de ingeniería
odd/              documentos de tareas y especificaciones
Makefile
```

### Marca

Los recursos del logotipo de la aplicación y los íconos generados (SVG, PNG, ICO) están en `brand/`; regenérelos con `node brand/build-assets.mjs`.

### Requisitos

El Makefile invoca directamente estas herramientas: Go (versión fijada en `control-plane/go.mod`), Rust con Cargo, Node.js con npm y `buf` para `make lint` / `make fmt`. Consulte [CONTRIBUTING.md](CONTRIBUTING.md) y [Configuración local](docs/operations/local-setup.md).

### Objetivos de Make

| Objetivo | Acción |
|---|---|
| `make web-install` | instala las dependencias de la interfaz web (`cd web && npm install`) |
| `make web-build` | compila la interfaz web en `control-plane/internal/api/static` |
| `make build` | `web-build` + `go build` + `cargo build` |
| `make lint` | `buf lint`, `go vet`, `cargo clippy` |
| `make fmt` | `gofmt`, `cargo fmt`, `buf format` |
| `make test` | `go test` + `cargo test` |
| `make desktop-build` | compila la consola de escritorio (`cd desktop && cargo build`) |
| `make desktop-run` | ejecuta la consola de escritorio |
| `make host-installer` | compila el instalador del host para Windows en `dist/` |
| `make release` | instalador del host + `latest.json` (requiere `VERSION=X.Y.Z`) |

### Consola web

La interfaz web es una aplicación SPA en Svelte 5 + Vite dentro de `web/`. Su paquete de producción se genera en `control-plane/internal/api/static/` y se embebe en el binario Go con `go:embed`, por lo que `go build ./...` funciona sin Node ni npm instalados. Los archivos compilados se conservan en el repositorio; vuelva a ejecutar la compilación web después de cambiar algo en `web/`.

```sh
cd web
npm install
npm run dev    # servidor de desarrollo, proxy /api a http://127.0.0.1:8080
npm run build  # escribe index.html + assets/ en control-plane/internal/api/static/
```

O use `make web-install` y `make web-build`. La interfaz no tiene dependencias externas de CDN ni fuentes y funciona sin conexión.

### Aplicación de escritorio

La consola nativa GPUI vive en `desktop/` (binario `sql-audit-desktop`). Lee la API del plano de control por loopback (por defecto `http://127.0.0.1:8080`; se sobrescribe con `--api <url>` o `SQLAUDIT_API`).

```sh
cd desktop
cargo build
cargo run                              # contra http://127.0.0.1:8080
cargo run -- --api http://127.0.0.1:9000
```

O use `make desktop-build` / `make desktop-run`. Teclas: `1`-`9` cambian a las primeras nueve vistas en el orden de la barra lateral (Panel, Registro de auditoría, Instancias, Bases de datos, Agentes, Registros del agente, Alarmas, Ruido / Exclusiones y Ajustes); Informes, Línea de tiempo e Integridad no tienen tecla numérica y se abren desde la barra lateral. `j`/`k` o las flechas mueven la selección, `Enter` alterna los detalles del evento o navega al registro de auditoría desde Instancias/Bases de datos, `Esc` limpia los filtros, `r` actualiza y `q` sale.

### Interfaces de terminal

`sqlaudit-tui` es el panel de terminal manejado por teclado para la API de la consola; en Windows lo instala el instalador del host y también se puede compilar desde el código fuente (`cd desktop && cargo build --release --bin sqlaudit-tui`). Sus teclas, opciones de conexión y archivo de perfil están documentados en [docs/operations/tui-panel.md](docs/operations/tui-panel.md). `sqlaudit-agent console` es la consola de pantalla completa para administrar el agente en Linux y Windows; consulte [docs/operations/agent-console.md](docs/operations/agent-console.md).

### Compilar el instalador del host

El instalador del host es un único `sqlaudit-platform-setup-<version>.exe`: el stub de instalación de la plataforma con una carga ZIP determinista agregada, seguido de un trailer de 16 bytes (longitud de la carga como u64 little-endian + `SQLAUPT1`). El mismo ejecutable sirve los roles Completo, Servidor y Cliente y los modos de portal Solo local/Directo/IIS descritos en [Despliegue remoto](docs/operations/remote-deployment.md); las opciones del asistente y de `/quiet` están en [Desplegar y revertir](docs/operations/deploy-and-rollback.md). La versión sale de `VERSION` en el `Makefile` (`VERSION ?= 0.1.77`).

```sh
make host-installer
```

Esto compila `controld.exe`, la consola de escritorio, el panel TUI, el stub de instalación de la plataforma, el stub de instalación del agente y el binario de versión del agente; después ejecuta `packhost` para escribir:

- `dist/sqlaudit-platform-setup-<version>.exe` — el instalador
- `dist/sqlaudit-platform-setup-<version>.exe.sha256` — suma de verificación compatible con `sha256sum`
- `dist/sqlaudit-platform-setup-<version>.manifest.json` — nombre, versión, hashes de las entradas de la carga y SHA-256 del instalador

La carga ZIP contiene `controld.exe`, `sql-audit-desktop.exe`, `sqlaudit-tui.exe`, `agent-bin/agent-bin.exe` y `agent-bin/sqlaudit-agent-setup.exe`; cada rol instala su subconjunto (Completo todos los componentes del host, Servidor servicio y fábrica de agentes, Cliente solo escritorio y TUI). `sqlaudit-tui.exe` es el panel de triaje de terminal para la API de la consola ([docs/operations/tui-panel.md](docs/operations/tui-panel.md)). Se instala en el directorio de instalación junto a `sql-audit-desktop.exe`, por lo que un `sqlaudit-tui.exe` en ejecución puede bloquear la desinstalación de ese directorio: ciérrelo primero. `packhost` también se puede ejecutar directamente desde `control-plane/`:

```sh
cd control-plane
go run ./cmd/packhost -setup <stub.exe> -out <out.exe> [-version <v>] \
  [-controld <exe>] [-desktop <exe>] [-tui <exe>] [-agent <exe>] [-agent-setup <exe>] \
  [-manifest <file>]
```

Para verificar un instalador compilado sin instalar nada, extraiga su carga (la variable `SQLAUDIT_SETUP_NO_ELEVATE` también omite el reinicio con elevación):

```sh
SQLAUDIT_SETUP_NO_ELEVATE=1 ./dist/sqlaudit-platform-setup-0.1.77.exe /extract=<dir>
```

Consulte [docs/engineering-standards.md](docs/engineering-standards.md) y [docs/architecture.md](docs/architecture.md), y el [procedimiento de versión](docs/operations/release.md) para etiquetas, artefactos y firma.

### Verificaciones

Tres flujos de GitHub Actions cubren el repositorio; los detalles están en [docs/operations/release.md](docs/operations/release.md#continuous-integration).

- `ci-linux` se ejecuta en cada push a `main` y en cada pull request, y cancela la ejecución anterior del mismo flujo y rama.
- `agent-service` y la prueba en seco de versión (`Release`) son opcionales en pull requests: un push de pull request solo ejecuta `ci-linux`; para ejecutar los otros dos, agregue la etiqueta `ci-completo` al pull request (cualquier otra etiqueta se ignora) o ejecútelos manualmente en la rama (`gh workflow run agent-service.yml --ref <branch>`, `gh workflow run release.yml --ref <branch> -f dry_run=true`). Las ejecuciones por etiqueta corresponden al commit sobre el que se agregó la etiqueta: después de un push nuevo, quite y vuelva a agregar la etiqueta, o ejecute manualmente.

No publique una etiqueta `v*` hasta que las verificaciones estén en verde en el commit que se va a publicar.

## Contribuir

Las contribuciones son bienvenidas. Consulte [CONTRIBUTING.md](CONTRIBUTING.md) para las convenciones de compilación, pruebas, lint y commits, y siga el [Código de conducta](CODE_OF_CONDUCT.md).

## Seguridad

Reporte los problemas de seguridad en privado y no en issues públicos; consulte [SECURITY.md](SECURITY.md) para las versiones soportadas y cómo reportar una vulnerabilidad.

## Licencia

SQL Audit Platform se distribuye bajo la [Licencia MIT](LICENSE).
