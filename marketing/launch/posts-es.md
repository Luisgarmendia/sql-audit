# Copias listas para publicar — Español

**Antes de publicar**

- Publique solo cuando v0.1.69 esté disponible y el sitio + READMEs estén fusionados.
- No agregue métricas, clientes, citas ni benchmarks inventados: no existen. Mantenga
  el alcance real (v1 apunta a SQL Server; autoalojado; Windows/Linux; MIT; MFA
  opcional solo para inicios de sesión de directorio; el archivo SQLite no está
  cifrado en su totalidad; la comprobación de actualizaciones consulta GitHub
  Releases).
- Indique que es el autor/mantenedor. Respete las reglas de cada comunidad.
- Enlaces canónicos:
  - Sitio (ES): https://luisgarmendia.github.io/sql-audit/es/
  - Sitio (EN): https://luisgarmendia.github.io/sql-audit/
  - Última versión: https://github.com/Luisgarmendia/sql-audit/releases/latest
  - README en español: https://github.com/Luisgarmendia/sql-audit/blob/main/README.es.md
  - README en inglés: https://github.com/Luisgarmendia/sql-audit/blob/main/README.md
  - Documentación: https://github.com/Luisgarmendia/sql-audit/blob/main/docs/README.md
  - Seguridad: https://github.com/Luisgarmendia/sql-audit/blob/main/SECURITY.md
  - Capturas reales: `docs/images/screenshots/` (o la galería del sitio)

---

## LinkedIn — Español

Estuve construyendo **SQL Audit**, una plataforma autoalojada y con licencia MIT
para centralizar la auditoría de SQL Server. Ya está disponible la versión v0.1.69.

El problema que quería resolver: la trazabilidad de auditoría de SQL Server vive en
cada instancia, y centralizarla suele implicar un servicio en la nube o levantar
infraestructura adicional. SQL Audit corre en su propia infraestructura:

• Un agente en Rust en cada servidor con SQL Server lee los archivos de auditoría
  (`.sqlaudit`) y los catálogos del sistema, y reporta por gRPC con mTLS; el plano
  de control nunca se conecta a SQL Server.
• Un único demonio en Go con SQLite embebido sirve la API, la consola web en
  Svelte, el motor de alarmas y la CA interna: sin base de datos externa.
• Registro de auditoría agrupado (consulta/lote padre + sentencias hijas
  desplegables, SQL completo, reconstrucción de sentencias divididas en partes,
  copiar SQL y vista plana), exclusiones de ruido, alarmas e incidentes, canales de
  notificación, informes y línea de tiempo.
• Sellos de integridad, paquetes de evidencia firmados que se verifican sin
  conexión, copias de seguridad programadas y cifradas con retención.
• Inicio de sesión AD/LDAP con MFA TOTP opcional, tokens de API con alcance,
  sesiones y trazabilidad de acciones administrativas.
• Instalador para Windows, paquetes con systemd para Linux, consola de escritorio
  nativa y panel TUI.

Alcance actual: Microsoft SQL Server; plano de control de un solo nodo; la MFA es
opcional y solo aplica a inicios de sesión de directorio; sin telemetría (la
comprobación de actualizaciones consulta GitHub Releases para obtener el descriptor
firmado).

Me interesa la devolución de DBA y de equipos de seguridad/cumplimiento de SQL
Server: ¿qué necesitarían ver para usar algo así en un flujo de auditoría?

Repositorio y documentación: https://github.com/Luisgarmendia/sql-audit
Última versión: https://github.com/Luisgarmendia/sql-audit/releases/latest
Sitio y capturas: https://luisgarmendia.github.io/sql-audit/es/

#SQLServer #SeguridadDeDatos #Cumplimiento #Autoalojado #OpenSource #Rust #Go

---

## X/Twitter — Hilo en español

1/ Construí SQL Audit: auditoría centralizada de SQL Server, autoalojada. Agente
Rust, plano de control Go con SQLite embebido, consolas web/escritorio/TUI. MIT,
v0.1.69. https://luisgarmendia.github.io/sql-audit/es/

2/ Cómo funciona: el agente lee solo archivos de auditoría (.sqlaudit) y catálogos
del sistema, guarda búfer en disco y reporta por gRPC con mTLS. El plano de control
tiene su CA: un certificado por agente y revocación. Nunca se conecta a SQL Server.

3/ Registro de auditoría: una consulta/lote se agrupa en una fila padre con
sentencias hijas desplegables. Las sentencias divididas se reconstruyen en partes
numeradas. SQL completo, Copiar SQL y Vista plana. Las exclusiones de ruido son
reglas glob del agente.

4/ Las alarmas abren incidentes con notas, eventos relacionados y CSV; las
notificaciones van a SMTP, webhook, Slack o Teams con reintentos e historial. Las
plantillas recomendadas son opcionales y las ventanas de mantenimiento silencian
avisos sin detener incidentes.

5/ Integridad: sellos SHA-256 por hora e instancia, reconciliación, evidencia
firmada verificable sin conexión (`controld verify-evidence`) y copias cifradas
programadas. Login AD/LDAP, MFA TOTP opcional, tokens de API con alcance, sesiones
y auditoría administrativa.

6/ La v1 apunta a SQL Server. Instalador Windows y paquetes systemd Linux. MIT.
Plano de control de un solo nodo; MFA opcional y solo para directorio; sin
telemetría (consulta GitHub Releases para el descriptor firmado). ¡Feedback de DBA
es bienvenido!

Repo: https://github.com/Luisgarmendia/sql-audit
Última versión: https://github.com/Luisgarmendia/sql-audit/releases/latest
Sitio: https://luisgarmendia.github.io/sql-audit/es/

---

## Mensaje para comunidades DBA / SQL Server en español

> **Dónde usarlo:** Slack, Discord, Telegram, foros o grupos de LinkedIn donde el
> mantenedor ya participe y las reglas permitan compartir proyectos propios. Si no
> corresponde publicar enlaces, pida permiso a un moderador primero. No enviar por
> mensaje directo a desconocidos ni publicar el mismo texto en varios grupos el
> mismo día.

**Mensaje corto (para chat o foro):**

Hola a todos. Soy el mantenedor de **SQL Audit**, un proyecto open source (MIT)
para centralizar la auditoría de SQL Server en infraestructura propia. Está en
v0.1.69 y me gustaría recibir feedback técnico de DBA.

Qué hace hoy:

- Agente en Rust por servidor SQL Server: lee archivos de auditoría (`.sqlaudit`)
  y catálogos del sistema, guarda búfer local y reporta por gRPC con mTLS.
- Plano de control en Go con SQLite embebido (sin base externa), consola web,
  consola de escritorio y panel TUI.
- Registro de auditoría agrupado (consulta/lote + sentencias hijas, SQL completo,
  partes reconstruidas de sentencias divididas, copiar SQL, vista plana),
  exclusiones de ruido evaluadas por el agente, alarmas/incidentes, canales
  SMTP/webhook/Slack/Teams, informes y línea de tiempo.
- Sellos de integridad y reconciliación, paquetes de evidencia firmados
  verificables sin conexión, copias de seguridad cifradas programadas con
  retención, login AD/LDAP con MFA TOTP opcional, tokens de API con alcance,
  sesiones y trazabilidad administrativa.

Límites actuales, para ser claro: v1 apunta a SQL Server; plano de control de un
solo nodo; MFA opcional solo para inicios de sesión de directorio; el archivo SQLite
no está cifrado en su totalidad; sin telemetría (la comprobación de
actualizaciones consulta GitHub Releases).

Me sirve mucho saber: ¿qué categorías de auditoría o flujo de instalación les
resultan imprescindibles?, ¿cómo manejan hoy las sentencias divididas y los lotes?,
¿qué necesitarían para usar los sellos y la evidencia en una revisión real?

Repo: https://github.com/Luisgarmendia/sql-audit
Última versión: https://github.com/Luisgarmendia/sql-audit/releases/latest
Sitio en español y capturas: https://luisgarmendia.github.io/sql-audit/es/
README en español: https://github.com/Luisgarmendia/sql-audit/blob/main/README.es.md

---

## Blog corto — Español

**Título:** Auditoría centralizada de SQL Server sin la nube: qué construí y por qué

**Introducción (borrador):**

SQL Server ya trae auditoría, pero la trazabilidad queda en cada instancia. Con
varios servidores, obtener una vista central suele implicar un servicio alojado,
una base de datos adicional o scripts difíciles de mantener. Quería una tercera
opción: un plano de control autoalojado que reciba los eventos de auditoría de
varias instancias, mantenga los datos en infraestructura propia y le dé al operador
el detalle que necesita, incluido el SQL completo detrás de un grupo.

Eso es **SQL Audit**, un proyecto con licencia MIT que está en v0.1.69. En este
texto explico el diseño, lo que ya funciona y los límites reales.

**1. El problema**

- Los archivos `.sqlaudit` viven por instancia; investigar un incidente entre
  servidores obliga a saltar entre máquinas o mover archivos.
- Las filas de auditoría representan acciones auditadas, no siempre la consulta que
  el operador imagina: lotes, sentencias divididas y acciones repetidas generan
  ruido.
- Las revisiones de seguridad y cumplimiento piden trazabilidad y evidencia de que
  no fue alterada.
- En entornos regulados o aislados, un servicio en la nube no siempre es opción.

**2. Principios de diseño**

- **El agente recolecta, el plano de control decide:** el agente solo lee SQL
  Server, guarda búfer y reporta; la correlación, las reglas, las alarmas y el
  almacenamiento viven en el plano de control.
- **mTLS por defecto:** el agente se autentica con un certificado emitido por la CA
  interna del plano de control; la identidad es el certificado y la revocación se
  verifica en RPC y lotes.
- **Un binario, sin base externa:** `controld` embebe SQLite (Go puro), la API
  HTTP, la SPA en Svelte, el motor de alarmas y la CA.
- **Autoalojado y MIT:** instalador Windows y paquetes Linux con systemd; la
  consola está en español/inglés y la documentación técnica en inglés.

**3. Arquitectura**

- Agente en Rust por servidor: lectura solo de archivos de auditoría y catálogos
  del sistema, filtros de categoría y exclusiones dentro de su consulta SQL, cursor
  y búfer en disco, reporte por gRPC con mTLS, renovación de certificado, latidos
  con salud de auditoría e inventario.
- Plano de control en Go (`controld`): ingesta gRPC, almacenamiento SQLite, API
  HTTP, interfaz web embebida, motor de alarmas, fábrica de agentes y CA interna.
- Consolas: web (Svelte 5), escritorio nativa (Rust + GPUI), panel TUI
  (`sqlaudit-tui`) y consola del agente (`sqlaudit-agent console`).
- Insertar el diagrama de contenedores C4 del repositorio/sitio
  (`docs/images/c4-containers.svg`) y enlazar `docs/architecture/c4-containers.md`.

**4. Qué hace el registro de auditoría**

- Vista agrupada padre/hijo: una consulta o lote como fila padre y sentencias hijas
  desplegables, con conteos y orden cronológico.
- Sentencias divididas: el detalle reconstruye las partes con desplazamientos y
  avisos de partes faltantes o incompletas; el SQL completo se muestra por defecto
  con Copiar SQL. El interruptor de Vista plana conserva el listado evento por
  evento y `GET /api/events` sin `grouped=1` sigue disponible.
- Lecturas agrupadas acotadas: ventana reciente con aviso visible cuando el
  resultado se recorta (`scan_capped`).
- Exclusiones de ruido: reglas glob evaluadas por el agente en su consulta; lo
  excluido no se envía a la plataforma pero permanece en los archivos de auditoría
  de SQL Server; no hay que volver a ejecutar scripts al cambiarlas.

**5. Alarmas, notificaciones e informes**

- Reglas, ventanas, umbrales, incidentes con reconocimiento, notas y eventos
  relacionados, exportación CSV.
- Catálogo de alarmas recomendadas opcional y ventanas de mantenimiento que
  suprimen notificaciones sin detener incidentes.
- Canales: correo SMTP, webhook, Slack y Teams, con reintentos para errores
  transitorios e historial de entregas.
- Panel con banda de atención, informes (principal, instancia, riesgo, tendencias,
  CSV/PDF, decisiones guardadas, informes programados) y línea de tiempo por
  principal/IP de cliente.

**6. Integridad y evidencia**

- Reconciliación de eventos entregados contra almacenados por archivo de auditoría.
- Sellos de integridad: horas UTC cerradas encadenadas con SHA-256 por instancia;
  la verificación detecta eventos cambiados, agregados o quitados y cadenas rotas;
  los sellos se exportan como JSON para anclarlos fuera del servidor.
- Paquetes de evidencia firmados: ZIP de un incidente o rango filtrado con
  `events.jsonl`, `manifest.json` y firma Ed25519; verificación sin conexión con
  `controld verify-evidence evidence.zip --public-key archive-public.pem`.
- Archivo en frío con manifiestos firmados, verificado con `controld verify-archive`.

**7. Copias, acceso y operación**

- `.sqlbackup` cifrado (argon2id + AES-256-GCM, bloques autenticados de 1 MiB) a
  demanda o programado diario/semanal con retención por cantidad; restauración con
  `controld restore-backup`.
- Login AD/LDAP con MFA TOTP opcional, token de administrador de emergencia, tokens
  de API con alcance y vencimiento/rotación/revocación, listado y revocación de
  sesiones, trazabilidad administrativa.
- Instalador Windows y despliegue Linux con systemd; documentación de instalación
  local, despliegue y reversión, proxy inverso/TLS, firewall y runbooks.

**8. Lo que la v1 no hace (todavía)**

- Apunta a Microsoft SQL Server.
- El plano de control es un demonio de un solo nodo con SQLite embebido (sin HA ni
  clustering integrado); las copias y la restauración son la vía de recuperación.
- La MFA es opcional y solo aplica a inicios de sesión de directorio; el token de
  administrador de emergencia y los tokens de API no usan MFA por diseño.
- El archivo SQLite no está cifrado en su totalidad; los secretos se sellan con la
  clave maestra, así que proteja el directorio de datos con permisos del sistema
  operativo.
- Sin telemetría del producto; la comprobación de actualizaciones descarga el
  descriptor firmado de GitHub Releases al iniciar y cada hora.
- Todavía no hay imagen de contenedor; la instalación es nativa (instalador Windows
  o paquetes Linux).

**9. Probarlo y dar feedback**

- Descarga: https://github.com/Luisgarmendia/sql-audit/releases/latest
- Sitio y capturas: https://luisgarmendia.github.io/sql-audit/es/
- README en español: https://github.com/Luisgarmendia/sql-audit/blob/main/README.es.md
- Documentación (inglés): https://github.com/Luisgarmendia/sql-audit/blob/main/docs/README.md
- Seguridad: https://github.com/Luisgarmendia/sql-audit/blob/main/SECURITY.md
- Pregunta para la comunidad: ¿qué categorías de auditoría, flujo de instalación o
  requisitos de evidencia necesitarían antes de usarlo en su entorno?

**Cierre (borrador):**

SQL Audit es un proyecto temprano, con licencia MIT y desarrollado abiertamente. Si
trabaja con auditoría de SQL Server y ve un hueco —en la recolección, la vista
agrupada, las alarmas o la verificación de evidencia—, me gustaría escucharlo. La
versión incluye el instalador para Windows y los paquetes para Linux, y el README
explica la instalación local y la arquitectura con más detalle.

---

## Product Hunt y otros — adaptación al español

**Nota:** Product Hunt es principalmente en inglés. Para el lanzamiento allí use la
ficha en inglés de `posts-en.md` (tagline, descripción, primer comentario y
galería). El texto en español sirve para directorios, newsletters, GitHub
Discussions, grupos de LinkedIn o comunidades en español.

**Nombre:** SQL Audit

**Tagline (ES):**
Auditoría de SQL Server autoalojada con evidencia firmada

**Descripción corta (ES):**

Auditoría centralizada de SQL Server, autoalojada y con licencia MIT: un agente en
Rust envía eventos por gRPC con mTLS a un plano de control en Go con SQLite
embebido, consolas web, de escritorio y TUI, alarmas, sellos de integridad,
evidencia firmada y copias cifradas. La v1 apunta a SQL Server; Windows y Linux.

**Primer comentario / anuncio (ES):**

Hola. Soy el mantenedor de SQL Audit. Lo construí para centralizar la auditoría de
SQL Server sin un servicio alojado y sin levantar una base de datos externa.

Qué hay en v0.1.69:

- Agente en Rust que lee archivos de auditoría de SQL Server (`.sqlaudit`) y
  catálogos del sistema, guarda búfer en disco y reporta por gRPC con mTLS; CA
  interna con certificados por agente y revocación.
- `controld` en Go con SQLite embebido, consola web en Svelte, consola de escritorio
  nativa y panel TUI.
- Registro agrupado (consulta/lote padre + sentencias hijas, SQL completo,
  reconstrucción de sentencias divididas, Copiar SQL, Vista plana) y exclusiones de
  ruido evaluadas por el agente.
- Alarmas/incidentes, ventanas de mantenimiento, catálogo recomendado, canales
  SMTP/webhook/Slack/Teams con reintentos e historial de entregas.
- Sellos de integridad y reconciliación, paquetes de evidencia firmados verificables
  sin conexión, copias programadas cifradas con retención, login AD/LDAP + MFA TOTP
  opcional, tokens de API con alcance, sesiones y trazabilidad administrativa.

Límites honestos: v1 apunta a Microsoft SQL Server; el plano de control es un
demonio de un solo nodo con SQLite embebido; la MFA es opcional y solo para
directorio; el archivo SQLite no está cifrado en su totalidad; sin telemetría del
producto (consulta GitHub Releases cada hora para el descriptor firmado de
actualización). Licencia MIT; instalador Windows y paquetes Linux con systemd.

Me encantaría recibir feedback de DBA y de equipos de seguridad/cumplimiento de SQL
Server: ¿qué haría que esto les resultara útil en su flujo de auditoría?

Repo: https://github.com/Luisgarmendia/sql-audit
Última versión: https://github.com/Luisgarmendia/sql-audit/releases/latest
Sitio: https://luisgarmendia.github.io/sql-audit/es/
README: https://github.com/Luisgarmendia/sql-audit/blob/main/README.es.md

**Galería sugerida para directorios/boletines en español:**

1. `docs/images/screenshots/dashboard.png` — Panel con banda de atención, integridad, entregas y flota
2. `docs/images/screenshots/alarms.png` — Alarmas, reglas, ventanas de mantenimiento y catálogo recomendado
3. `docs/images/screenshots/integrity.png` — Reconciliación, sellos de integridad y acciones
4. `docs/images/screenshots/agents.png` — Agentes (estado vacío en la captura de demo)

Aclarar en el texto de la galería que las capturas son de una instancia de
demostración sin eventos todavía, por lo que se ven estados vacíos. Textos
alternativos en `screenshots.md`.
