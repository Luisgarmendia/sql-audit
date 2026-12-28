# Novedades de SQL Audit

Cambios que notan quienes usan el producto, versión por versión. Cada versión
agrupa sus puntos en Novedades, Mejoras, Correcciones y Antes de actualizar.

## [0.1.82] - 2026-12-27

### Antes de actualizar

- Haga una copia de seguridad antes de actualizar.
- Actualice el instalador y las consolas web y de escritorio juntos; la actualización no
  requiere migración de la base de datos.

### Novedades

- El instalador en modo IIS ofrece el botón «Crear certificado autofirmado»: crea en el
  servidor un certificado para el host público con nombre coincidente, uso de
  autenticación de servidor, clave privada, vigencia de un año y clave exportable; lo
  selecciona automáticamente y no muestra ninguna ventana de PowerShell.
- Al crear el certificado autofirmado, el instalador exporta su parte pública a un
  archivo PEM en la carpeta de datos y muestra la ruta para indicarla como CA de
  confianza en los escritorios o importarla en el almacén raíz de los clientes.
- Ajustes › Registros del escritorio ahora es un visor integrado del registro: muestra el
  final del log con desplazamiento, ajuste de líneas largas, actualización automática
  mientras la sección está visible, seguimiento del final, pausa, botón de actualizar y
  copia completa del registro; conserva los botones para abrir la carpeta o el archivo.

### Correcciones

- La creación del certificado autofirmado informa un error claro si falta la URL pública
  o si el instalador no se ejecuta como administrador, sin modificar IIS.

## [0.1.81] - 2026-12-27

### Antes de actualizar

- Haga una copia de seguridad antes de actualizar.
- Actualice el instalador y las consolas web y de escritorio juntos; la actualización no
  requiere migración de la base de datos.

### Mejoras

- El panel de salida del instalador ahora se puede desplazar con la rueda del mouse,
  el trackpad y las teclas de página, Inicio y Fin; las líneas largas se ajustan al ancho
  del panel para leer el error completo sin cortes.
- El panel sigue automáticamente la salida mientras instala y permite subir a leer sin
  perder la posición; el botón «Copiar registro» o Ctrl+C copian todo el registro al
  portapapeles con un aviso breve de confirmación.

### Correcciones

- El instalador en modo IIS guarda la configuración de autenticación anónima y de
  Windows del sitio en la configuración del servidor (`applicationHost.config`), como
  exige IIS; se corrige el error 33 que impedía completar el sitio y el enlace HTTPS
  después de crear el grupo y el sitio.
- El escritorio y la consola de texto envían el largo del contenido en las peticiones sin cuerpo; se
  corrige el error HTTP 411 al probar la conexión, buscar actualizaciones o ejecutar acciones a
  través de IIS.

## [0.1.80] - 2026-12-27

### Antes de actualizar

- Haga una copia de seguridad antes de actualizar.
- Actualice el instalador y las consolas web y de escritorio juntos; la actualización no
  requiere migración de la base de datos.

### Novedades

- En modo IIS, el asistente del instalador detecta los certificados del equipo y muestra
  una lista seleccionable de los que cumplen todos los requisitos para el host público:
  clave privada, vigencia, uso de autenticación de servidor y coincidencia del nombre.
- Si hay un único certificado válido, el instalador lo selecciona automáticamente y ya
  no es necesario escribir ni buscar la huella a mano.
- Los certificados que no cumplen aparecen como no seleccionables junto con el motivo
  (sin autenticación de servidor, vencido, sin clave privada o nombre que no coincide),
  para que pueda corregir el certificado antes de reinstalar.
- La lista se actualiza con el botón «Actualizar certificados» y al cambiar la URL
  pública; la detección no abre ventanas de consola ni muestra claves privadas.

### Mejoras

- El campo de huella manual sigue disponible como respaldo y para la instalación
  desatendida con `IIS_CERT_THUMBPRINT`.

## [0.1.79] - 2026-12-27

### Antes de actualizar

- Haga una copia de seguridad antes de actualizar.
- Actualice el instalador y las consolas web y de escritorio juntos; la actualización no
  requiere migración de la base de datos.

### Correcciones

- El instalador en modo IIS crea y marca correctamente el enlace HTTPS con SNI: se
  corrige el comando con el que se aplicaban las marcas SSL al enlace del sitio, que
  fallaba al configurar IIS después de crear el sitio y el grupo de aplicaciones.
- Si la configuración IIS falla, el instalador sigue revirtiendo los cambios IIS de ese
  intento y no deja el sitio a medio configurar.

## [0.1.78] - 2026-12-27

### Antes de actualizar

- Haga una copia de seguridad antes de actualizar.
- Actualice el instalador y las consolas web y de escritorio juntos; la actualización no
  requiere migración de la base de datos.

### Novedades

- Los campos de texto y ruta del instalador ahora se editan como un campo de texto
  normal: cursor con flechas, Inicio/Fin, Ctrl+flechas por palabra, selección con Shift,
  Ctrl+A, copiar/cortar/pegar, Suprimir/Retroceso, reemplazo de selección y
  deshacer/rehacer; también se puede colocar el cursor con el mouse y arrastrar para
  seleccionar.

### Mejoras

- Los campos de texto y ruta del instalador se editan de forma coherente con el teclado
  y el mouse, también después de usar Examinar.

### Correcciones

- Al pulsar Examinar en el instalador ya no aparece ninguna ventana de PowerShell; solo se
  muestra el diálogo nativo de archivos de Windows.
- Al volver del diálogo el foco regresa al instalador y el campo de ruta queda listo para
  escribir o pegar de inmediato; las rutas pueden editarse aunque se haya usado Examinar
  antes.

## [0.1.77] - 2026-12-27

### Antes de actualizar

- Haga una copia de seguridad antes de actualizar.
- Actualice el instalador y las consolas web y de escritorio juntos; la actualización no
  requiere migración de la base de datos.
- El modo IIS requiere que IIS, URL Rewrite y Application Request Routing (ARR) ya estén
  instalados en el servidor, y un certificado válido con clave privada en el almacén de
  certificados de Windows (`LocalMachine\My`) o un enlace HTTPS existente para el host
  público. El instalador no instala IIS, ARR ni URL Rewrite, y en modo IIS no importa
  claves privadas ni recibe certificados PEM.
- Los modos Solo local y Directo (controld HTTPS) no cambian. Los roles Cliente ignoran el
  modo de publicación.
- Las comprobaciones previas de IIS se ejecutan al iniciar la instalación y, si falta
  algún requisito, se informa el error antes de realizar cambios.
- El instalador nunca modifica sitios ni grupos de aplicaciones IIS ajenos; si el sitio o
  el grupo ya existen deben pertenecer a este instalador.
- Para pasar de una instalación con IIS a Solo local o Directo, desinstale primero o
  limpie manualmente el sitio, el grupo y el enlace HTTPS; reinstalar en otro modo no
  elimina los objetos IIS anteriores.

### Novedades

- El instalador ofrece el nuevo modo de publicación IIS (proxy inverso HTTPS) en el
  asistente y en modo desatendido con `PORTAL_MODE=iis` (además de `local` y `direct`).
- En modo IIS el certificado HTTPS lo gestiona IIS y el almacén de certificados de Windows;
  puede indicar la huella con `IIS_CERT_THUMBPRINT` o dejar que se reutilice el certificado
  del enlace HTTPS existente para el host público.
- Antes de instalar se comprueba `appcmd.exe`, el servicio W3SVC, URL Rewrite, ARR y el
  certificado (existencia, clave privada, vigencia, uso de autenticación de servidor y
  coincidencia de SAN/CN con el host).
- El instalador crea un grupo de aplicaciones y un sitio IIS dedicados (nombre configurable
  con `IIS_SITE_NAME`, por defecto `SQL Audit Platform`), con enlace HTTPS 443 con SNI,
  reescritura de todas las rutas hacia controld en loopback con `--http-hosts` y regla de
  firewall en el puerto público.
- En modo IIS, controld escucha solo en loopback HTTP y no recibe certificados ni claves
  TLS; la URL pública `https://` se usa para las consolas y la configuración local.
- La desinstalación elimina solo el sitio, el grupo, el enlace SSL y el directorio creados
  por el instalador, restaura la configuración previa de ARR y cierra la regla de firewall
  del portal.

### Mejoras

- La validación del certificado IIS comprueba clave privada, vencimiento, uso de
  autenticación de servidor (serverAuth) si está presente y nombres SAN/CN, con mensajes
  claros en español e inglés.
- La reinstalación y la actualización en modo IIS conservan el sitio, el enlace y el
  certificado, y son idempotentes gracias a la marca de propiedad del sitio.
- Si falla un paso de configuración de IIS, se revierten los objetos creados en ese intento
  y se restaura el estado previo de ARR.
- El instalador guarda el estado de propiedad de IIS y los valores previos de ARR para
  restaurarlos al desinstalar.
- El asistente muestra el selector de modo de publicación con campos específicos de IIS,
  oculta los campos de certificado y clave PEM en modo IIS y ofrece textos de ayuda en
  español e inglés.
- El proxy configura ARR con `preserveHostHeader`, sin reescritura de la cabecera `Host`
  en respuestas y con `responseBufferLimit=0` para no almacenar en búfer el flujo de
  eventos (SSE).

### Correcciones

- El portal puede publicarse en HTTPS mediante un IIS empresarial sin entregar la clave
  privada a controld ni configurar un proxy manualmente.
- Las comprobaciones previas de IIS evitan instalaciones parciales cuando faltan IIS, URL
  Rewrite, ARR o un certificado válido.
- El instalador deja intactos los sitios y grupos de aplicaciones IIS ajenos.
- El flujo de eventos en tiempo real (SSE) deja de almacenarse en búfer al publicarse a
  través de ARR.

## [0.1.76] - 2026-12-27

### Antes de actualizar

- Haga una copia de seguridad antes de actualizar.
- Actualice el servidor y las consolas web y de escritorio juntos; la actualización no
  requiere migración de la base de datos.
- En instalaciones HTTPS directas, reinstalar o actualizar con el instalador copia el
  certificado y la clave a rutas administradas en el directorio de datos (`portal-tls.crt`
  y `portal-tls.key`); los archivos externos configurados previamente siguen funcionando y
  se recargan al cambiar.
- El modo con IIS no forma parte de esta versión (planificado); en ese caso el certificado
  se renueva en IIS.
- Al actualizar el certificado desde la consola web o de escritorio, la clave privada se
  envía al servidor por la conexión HTTPS actual; no se muestra ni se guarda de nuevo en
  la consola.

### Novedades

- El certificado TLS del portal se recarga sin reiniciar el servicio cuando cambian los
  archivos configurados, por ejemplo tras renovaciones de win-acme, Let's Encrypt o
  certbot, o al subir un certificado nuevo.
- La consola web (Ajustes › General › Certificado TLS) y la consola de escritorio
  (Ajustes › Servidor › Certificado del portal) muestran sujeto, emisor, nombres
  alternativos, vencimiento, días restantes y huella SHA-256 del certificado activo.
- Ambas consolas permiten cargar una cadena de certificados y su clave privada en PEM para
  reemplazar el certificado del portal sin reinstalar ni reiniciar.
- La API de administración expone `GET /api/settings/tls` y `PUT /api/settings/tls` para
  consultar el certificado activo y actualizarlo.
- El instalador guarda el certificado y la clave del portal en el directorio de datos
  (`portal-tls.crt` y `portal-tls.key`) y configura el servicio para usarlos.
- Los errores de validación indican con claridad si el certificado es inválido, la clave
  no es válida, no coinciden, el certificado está vencido o aún no es válido, o no
  coincide con el host.

### Mejoras

- El reemplazo de los archivos de certificado y clave es atómico y se revierte si falla la
  escritura, de modo que un archivo incompleto o inválido nunca reemplaza al certificado
  que está funcionando; se registra el error sin exponer la clave.
- La clave privada se mantiene fuera de los registros y de las respuestas de la API; al
  actualizar desde las consolas se limpia de la memoria y de los campos al completar el
  envío.
- Los mensajes de error están traducidos en español e inglés en la consola web y en la
  consola de escritorio.
- En solicitudes locales, la comprobación del nombre del host se omite al actualizar y la
  API informa si el certificado coincide con el host solicitado para advertir desajustes.
- El instalador restringe los permisos de la clave administrada y revierte la copia si
  falla la escritura o la aplicación de permisos.
- La API rechaza cargas mayores de 256 KiB y contenido que no sea JSON antes de procesar
  el certificado.

### Correcciones

- Renovar el certificado de un portal HTTPS directo ya no exige reinstalar el servicio,
  reiniciarlo ni copiar archivos a mano.
- La consola muestra con anticipación los certificados vencidos o próximos a vencer, para
  renovarlos antes de que los clientes rechacen la conexión.
- Un certificado y una clave que no coinciden, o un certificado vencido o aún no válido,
  se detectan al actualizarlo en lugar de dejar el portal inaccesible.

## [0.1.75] - 2026-12-27

### Antes de actualizar

- Haga una copia de seguridad antes de actualizar.
- Actualice el instalador y las consolas web y de escritorio juntos; el servidor no cambia
  en esta versión y la actualización no requiere migración de la base de datos.
- Las instalaciones existentes conservan su configuración y sus puertos personalizados
  siguen admitidos; los ejemplos anteriores con `:8443` eran solo ejemplos.
- El puerto HTTPS predeterminado del asistente ahora es 443: si no se indica otro puerto,
  la URL pública `https://` lo usa de forma implícita; las direcciones ya configuradas no
  se cambian.
- Las opciones del modo desatendido (`/quiet`) no cambian, incluida `PLATFORM_TIMEZONE`.
- La zona horaria ahora se elige de una lista en el asistente (roles Completo y Servidor)
  y ya no se escribe a mano; en modo desatendido `PLATFORM_TIMEZONE` sigue funcionando
  igual.
- Los campos de archivo (certificado TLS, clave TLS, CA de clientes y CA del servidor)
  ahora ofrecen un botón Examinar y siguen aceptando una ruta escrita o pegada.

### Novedades

- La zona horaria del asistente se selecciona de una lista desplegable con 419 zonas
  IANA y la opción «Mantener la actual» para conservar la configuración existente.
- Los campos de certificado, clave y CA del asistente incluyen un botón Examinar que abre
  el selector de archivos de Windows con filtros para PEM, CRT, CER y KEY.
- Cada campo de texto o archivo editable y la zona horaria muestran un icono de
  información con una descripción de lo que se debe indicar, en español e inglés.
- El puerto HTTPS predeterminado del asistente pasa a 443: al indicar una URL pública
  `https://` o un certificado y clave TLS se propone `0.0.0.0:443`, la URL pública usa
  443 de forma implícita y la regla de firewall abre el puerto 443.

### Mejoras

- La lista de zonas horarias se puede filtrar al escribir, recorrer con el teclado
  (flechas, Enter, Escape y Tab), desplazar y seleccionar con el ratón.
- Cancelar el selector de archivos o un error al abrirlo deja intacto el valor del campo
  y muestra un mensaje claro; fuera de Windows se avisa de que no está disponible.
- Las direcciones y puertos personalizados se respetan: el cambio automático a 443 solo
  se aplica cuando la dirección conserva el valor predeterminado del asistente.
- La documentación y los ejemplos de despliegue remoto usan 443 por defecto y explican
  que los puertos personalizados siguen siendo válidos.

### Correcciones

- La zona horaria ya no se escribe como texto libre, lo que evita errores de tipeo en
  nombres que no existen.
- Se añade el botón Examinar para evitar errores al escribir a mano las rutas de
  certificados y claves, sin dejar de admitir una ruta escrita o pegada.
- `:8443` deja de ser el puerto predeterminado y el ejemplo de HTTPS del asistente y los
  ejemplos de la documentación usan 443.

## [0.1.74] - 2026-12-27

### Antes de actualizar

- Haga una copia de seguridad antes de actualizar.
- Actualice el servidor, el instalador y las consolas web y de escritorio juntos; la
  actualización no requiere migración de la base de datos.
- Las instalaciones existentes conservan el rol Completo y lo registran; para cambiar de
  rol después, desinstale primero y vuelva a instalar con el rol deseado.
- La instalación solo cliente requiere la URL del servidor por `https://` (o `http://`
  solo en loopback) y ya no necesita el token local de administrador.
- En despliegues remotos la consola de escritorio no envía el token local
  `admin.token`; use inicio de sesión LDAP/AD con MFA o un token de API con alcance.
- Para publicar el portal fuera de loopback, prepare la URL pública `https://`, el
  certificado con su cadena y la clave privada en PEM, y la CA de confianza si usa una
  CA privada. Los paquetes PKCS#12 (`.p12`/`.pfx`) deben exportarse a PEM.
- Revise las reglas de firewall del portal y del servicio: el instalador agrega la
  regla del portal cuando se ejecuta elevado y la dirección no es local.

### Novedades

- El instalador de Windows ofrece roles Completo (predeterminado), Servidor y Cliente,
  tanto en el asistente como en modo desatendido (`/role=full|server|client`,
  `/server`, `/client` o `ROLE=...`).
- El rol Cliente instala solo la consola de escritorio y la consola de terminal, sin
  servicio ni directorios de datos, y guarda la URL del servidor y la CA opcional para
  conectarse a un servidor remoto.
- El rol Servidor instala el servicio y la fábrica de agentes sin consolas de
  escritorio/TUI ni atajos; el token de administrador permanece en el directorio de
  datos.
- El instalador configura el portal HTTPS: URL pública, dirección de enlace, nombres
  de host permitidos, cadena de certificado y clave PEM (o certificado DER convertido a
  PEM), CA de clientes opcional, regla de firewall y zona horaria inicial opcional.
- La consola de escritorio permite editar la URL y la CA del servidor en Ajustes ›
  Servidor, con Probar conexión, Guardar y un aviso con botón Reiniciar consola.
- La consola de terminal (TUI) acepta `--ca-cert`, `SQLAUDIT_CA_CERT` y `ca=` en el
  perfil, y usa la URL guardada del servidor si no hay otro origen.

### Mejoras

- El token local `admin.token` solo se lee cuando la dirección del API resuelta es
  loopback; para hosts remotos hacen falta un token explícito o inicio de sesión
  LDAP/AD.
- Se rechaza `http://` sin cifrar hacia hosts remotos en la consola, la TUI y el
  instalador, con un mensaje claro; `http://` solo se acepta en loopback.
- La CA importada se copia a la carpeta de configuración del usuario como
  `server-ca.pem`; al quitarla desde Ajustes › Servidor se elimina la copia.
- La instalación, actualización y desinstalación se comportan según el rol: la
  actualización conserva el rol registrado, un cambio de rol se rechaza con un error
  claro y la desinstalación elimina solo los archivos del rol instalado.
- Se documenta el procedimiento completo de despliegue remoto en la guía de
  operaciones.

### Correcciones

- Los despliegues remotos ya no exigen repetir `--api` o `--ca-cert` en cada inicio ni
  editar archivos de configuración a mano.
- Se evita enviar el token local de administrador a servidores remotos.
- El instalador deja el portal configurado con certificado, CA y firewall en lugar de
  requerir pasos manuales después de instalar.

## [0.1.73] - 2026-12-27

### Antes de actualizar

- Haga una copia de seguridad antes de actualizar.
- Actualice el servidor y, aunque no es obligatorio, actualice también las consolas
  web y de escritorio junto con él.
- La actualización no requiere migración de la base de datos; la configuración
  guardada de LDAP/AD y SMTP se conserva sin cambios y vuelve a ser utilizable.
- La protección de webhooks, Slack, Teams y canales de notificación no cambia;
  tampoco hay cambios en TLS.

### Novedades

- El directorio LDAP/AD y los servidores SMTP configurados por el administrador
  pueden estar ahora en loopback o en redes privadas (RFC1918 o ULA de IPv6), por
  ejemplo un controlador de dominio en `172.16.0.1` o un relé interno en `10.x`,
  lo que cubre despliegues locales habituales.
- Las direcciones link-local (incluidas las de metadatos como `169.254.169.254` y
  `fe80::`), multicast y no especificadas siguen bloqueadas para LDAP/AD y SMTP.
- Los webhooks, Slack, Teams y canales de notificación mantienen la protección
  estricta que rechaza direcciones privadas, de loopback y link-local.

### Mejoras

- La política de destinos de servicios internos se aplica de forma uniforme en la
  validación, el guardado, la prueba, el inicio de sesión, la conexión saliente y
  la entrega de correo SMTP.
- Las direcciones comodín `0.0.0.0` y `::` se rechazan antes de intentar la
  conexión.
- Las pruebas cubren tanto los destinos de servicios internos (LDAP/AD y SMTP)
  como la protección estricta de webhooks y canales.

### Correcciones

- Se corrige la regresión de las versiones 0.1.70 a 0.1.72 que bloqueaba el inicio
  de sesión con AD/LDAP interno y los relés SMTP internos con los errores 502
  `directory unavailable` / `the directory server could not be reached`, aunque el
  controlador de dominio o el relé fueran accesibles.

## [0.1.72] - 2026-12-27

### Antes de actualizar

- Haga una copia de seguridad antes de actualizar.
- Actualice el servidor y las dos consolas (web y escritorio) juntos: las consolas
  nuevas usan el canal en tiempo real y el servidor nuevo publica los avisos que
  consumen; la actualización no requiere migración de la base de datos.
- El canal en tiempo real usa la misma conexión HTTPS o de loopback que el resto del
  API, con los tokens y sesiones existentes sin cambios.
- Si publica el API detrás de un proxy inverso, desactive el almacenamiento en búfer
  de respuestas para que los eventos lleguen al instante; el servidor envía
  `X-Accel-Buffering: no` y un latido cada 20 segundos.

### Novedades

- El servidor expone un canal en tiempo real `GET /api/stream` (SSE) con eventos de
  auditoría, incidentes, estado de agentes, copias de seguridad, informes, archivo,
  integridad, ajustes y seguridad: `audit.events`, `incident.opened`,
  `incident.updated`, `incident.acknowledged`, `incident.closed`, `agent.status`,
  `backup.started`, `backup.finished`, `backup.failed`, `report.generated`,
  `archive.updated`, `integrity.seal_created`, `integrity.seal_failed`,
  `settings.changed` y `security.changed`.
- Las consolas web y de escritorio muestran un indicador de estado en vivo y avisos
  emergentes para incidentes, copias de seguridad, agentes fuera de línea,
  integridad, archivo e informes, y actualizan las vistas afectadas sin esperar al
  siguiente sondeo.
- El motor de reglas se despierta al llegar eventos nuevos (con una breve
  agrupación), de modo que las alarmas se evalúan antes que en el periodo de
  evaluación programado.

### Mejoras

- Con el canal en vivo conectado, el sondeo periódico baja a un respaldo cada 60
  segundos (y cada 15 segundos si el canal se desconecta).
- Las consolas reconectan automáticamente con espera creciente y variación
  aleatoria, reanudan desde el último evento recibido y hacen una actualización
  completa cuando el servidor pide resincronizar.
- Los cambios de auditoría se agrupan en el servidor (cada ~500 ms) para evitar
  ráfagas de eventos; el búfer circular guarda los últimos 512 eventos para
  reanudación, cada suscriptor tiene una cola acotada de 64, se admiten hasta 64
  suscriptores y un cliente lento recibe una resincronización sin bloquear al
  servidor.
- Se añaden datos aditivos a los eventos: estado `running` al iniciar copias,
  `count` en los sellos de integridad y el estado o pedido del agente
  (`order_state`, `order_id`) o el motivo (`reason`) cuando corresponde.
- Los avisos emergentes están en español e inglés y se pueden descartar o usar para
  ir a la vista relacionada.

### Correcciones

- Las vistas quedaban desactualizadas tras incidentes, copias de seguridad, cambios
  de ajustes o llegada de eventos hasta el siguiente sondeo periódico; ahora se
  refrescan al recibir el aviso correspondiente.
- Las alarmas podían tardar hasta el siguiente ciclo de evaluación en dispararse
  tras la llegada de eventos; ahora la evaluación se adelanta al recibir datos.
- El refresco genérico del cliente se sustituye por actualizaciones dirigidas por
  eventos y una actualización completa al resincronizar.

## [0.1.71] - 2026-12-27

### Antes de actualizar

- Haga una copia de seguridad antes de actualizar.
- Actualice el instalador y la consola de escritorio juntos ejecutando el instalador de la
  plataforma, aunque el servidor no cambie, para que se escriba el archivo
  `%APPDATA%\SQL Audit Platform\api-base.txt` con la dirección del API definida en la
  instalación. Volver a ejecutar el instalador sobre una instalación existente conserva los
  datos.
- El servidor y la consola web no cambian en esta versión.
- Si no usa el instalador (por ejemplo, un equipo de desarrollo), indique la dirección del
  API al abrir la consola con `--api` o con la variable `SQLAUDIT_API`, por ejemplo
  `--api http://127.0.0.1:8080`.

### Novedades

- El instalador de la plataforma guarda la dirección del API definida por la instalación
  (la dirección HTTP configurada, por defecto `127.0.0.1:8080`) en
  `%APPDATA%\SQL Audit Platform\api-base.txt`.
- La consola de escritorio usa esa dirección cuando no se indica `--api` ni
  `SQLAUDIT_API`.
- La consola de terminal (TUI) propone esa dirección como URL cuando no hay `--url`,
  variable de entorno ni URL guardada en el perfil.
- Desinstalar la plataforma elimina `api-base.txt` antes de retirar la carpeta de datos del
  usuario.

### Mejoras

- La consola de escritorio resuelve la dirección del API con este orden: argumento
  `--api`, variable `SQLAUDIT_API`, archivo `api-base.txt` escrito por el instalador y, por
  último, `https://127.0.0.1:8080`.
- La dirección leída del archivo del instalador se recorta, debe comenzar por `http://` o
  `https://` y los valores vacíos, inválidos o ilegibles se ignoran y caen al valor por
  defecto; `--api` y `SQLAUDIT_API` nunca se reemplazan por el archivo.
- La dirección guardada por el instalador respeta el puerto local personalizado y convierte
  las direcciones de escucha generales en loopback (`0.0.0.0` a `127.0.0.1` y `[::]` a
  `[::1]`); si la dirección ya incluye esquema, se conserva tal cual.

### Correcciones

- Se corrige el error de la consola de escritorio de la versión 0.1.70 que mostraba
  «sin conexión» con `https://127.0.0.1:8080` y el detalle
  `tls connection init failed: received corrupt message of type InvalidContentType`
  cuando el servicio estaba activo en `http://127.0.0.1:8080`; ahora la consola usa
  automáticamente la dirección definida por la instalación.
- La consola de escritorio sigue rechazando enviar el token por `http://` a un host que no
  sea loopback.

## [0.1.70] - 2026-12-26

### Antes de actualizar

- Haga una copia de seguridad antes de actualizar.
- Actualice el servidor y las dos consolas (web y escritorio) juntos: el servidor ahora
  exige la contraseña de la cuenta para confirmar o desactivar MFA, cierra las sesiones
  tras cualquier cambio de MFA y aplica un máximo de 168 horas por sesión; la consola de
  escritorio usa `https://127.0.0.1:8080` por defecto y rechaza el token sobre `http://`
  a hosts que no sean loopback.
- Las actualizaciones del agente y el instalador solo se ofrecen cuando `latest.json`
  contiene las entradas firmadas en el momento de publicar; hasta que se republique con
  el paso de firma nuevo, el servidor responde sin actualizaciones disponibles.
- Para compilar el servidor desde fuentes se requiere Go 1.26.12.
- Si instala el agente con `--config` o `--answers`, la carpeta de configuración debe ser
  administrada solo por administradores (SYSTEM, Administradores, TrustedInstaller) y los
  archivos TLS deben quedar dentro de esa carpeta.
- `--token` en los argumentos de la consola de escritorio se sigue aceptando pero muestra
  un aviso de obsolescencia que señala `--token-file`.

### Novedades

- Las actualizaciones del agente y el instalador se firman al publicar: el agente y la
  consola de escritorio verifican la firma Ed25519 del publicador sobre versión, tamaño
  y sha256 antes de descargar u ofrecer la actualización, el agente vuelve a verificar los
  bytes descargados antes de ejecutar `--version` y la consola verifica además el SHA-256
  del instalador. `controld` solo sirve descriptores firmados y no ofrece actualizaciones
  hasta que `latest.json` contenga la entrada firmada.
- Todas las respuestas del servidor llevan `Content-Security-Policy`,
  `X-Content-Type-Options: nosniff` y `Referrer-Policy: no-referrer`; la consola web
  declara la misma política en su `index.html`.
- Confirmar o desactivar MFA vuelve a pedir la contraseña de la cuenta, comparte el
  bloqueo por usuario e IP (`429` con `Retry-After`) y cierra la sesión con un aviso
  localizado de re-inicio de sesión en la consola web y en la de escritorio.
- La consola de escritorio usa `https://127.0.0.1:8080` por defecto, rechaza enviar el
  token sobre texto plano a un host que no sea loopback y registra un aviso cuando se usa
  `http://` solo en loopback.

### Mejoras

- El servidor compila con Go 1.26.12 y las dependencias `x/net`, `x/crypto`, `x/sys`,
  `x/term` y `x/text` se actualizan a sus últimas versiones.
- El agente actualiza `tiberius` a 0.13 y `rustls` a 0.23, con `aws-lc-rs` como proveedor
  criptográfico; la consola de escritorio deja de usar `rustls-pemfile` y el riesgo de las
  dependencias sin mantenimiento se documenta en `docs/security/dependency-risk.md`.
- Las respuestas que llevan secretos (token de inicio de sesión, secreto y códigos de
  recuperación de MFA, secreto de token de API y CSV de incidentes) se marcan con
  `Cache-Control: no-store`.
- `latest.json` incorpora una caducidad firmada (30 días por defecto) y una `next_key`
  opcional para la rotación de la clave de publicación en dos fases: el servidor, el
  agente y la consola rechazan los descriptores vencidos, ignoran `next_key` si la firma
  no es válida y guardan la clave aceptada para verificar las publicaciones posteriores.

### Correcciones

- `--insecure` solo se acepta cuando todas las direcciones de escucha son loopback; en ese
  caso registra un aviso.
- Los códigos de recuperación de MFA pasan a 80 bits (20 caracteres hexadecimales) y se
  guardan como hash HMAC-SHA256 con la clave maestra; los códigos antiguos de 40 bits
  siguen sirviendo una vez y se actualizan al usarse.
- Las sesiones tienen un máximo absoluto de 168 horas y se invalidan al cambiar la
  inscripción MFA del usuario o al revocarlas un administrador.
- Las exportaciones de evidencias (`GET /api/evidence`) rechazan rangos de más de 366 días
  (`422`) y más de 10000 filas (`413`); el modo incidente aplica los mismos límites antes
  de cargar datos.
- Los destinos salientes que configura el administrador (canales de aviso, webhooks,
  Slack, Teams, SMTP y LDAP) resuelven DNS y rechazan direcciones loopback, privadas,
  link-local, multicast y no especificadas, y se revalidan tras cada redirección.
- Los errores del directorio durante el inicio de sesión cuentan para el bloqueo por IP y
  aplican el retraso de fallo; las pruebas de LDAP responden con un código estable y un
  mensaje curado, las respuestas de la clave de archivo usan un mensaje curado, y el
  detalle completo queda solo en el registro del servidor.
- Los directorios de archivo en frío se crean `0700` y sus archivos `0600`; la base
  SQLite, el WAL y el SHM quedan en `0600` al abrirla.
- El agente valida que la carpeta de configuración sea solo de administradores al instalar
  y copia los archivos TLS desde una instantánea verificada, con las rutas contenidas en
  esa carpeta.
- El agente escribe su estado con archivos temporales exclusivos de sufijo aleatorio (sin
  seguir enlaces, con fsync y renombrado atómico) y valida el dueño y los permisos del
  directorio de datos al iniciar.
- La renovación del certificado del agente verifica que la hoja y toda la cadena devuelta
  encadenen con la CA confiada antes de reemplazar `ca.crt`.
- El agente rechaza actualizaciones anunciadas de más de 256 MiB antes de descargar,
  redacta secretos en todos los destinos de registro (incluidos stdout y `agent.log`) y
  escapa `%` en el auto-borrado de Windows mediante `cmd.exe`.

## [0.1.69] - 2026-12-26

### Antes de actualizar

- Haga una copia de seguridad antes de actualizar.
- Actualice el servidor y las dos consolas (web y escritorio) juntos; el listado agrupado
  comparte el nuevo indicador de recorte de ventana con las consolas, mientras que la API
  plana (`GET /api/events` sin `grouped=1`) no cambia.
- La migración `0049` agrega dos índices de lectura sobre los eventos de auditoría al iniciar
  el servidor; en bases grandes puede demorar un momento y es automática, sin cambios en los
  datos ni en las columnas.
- El listado agrupado sigue acotado en tiempo de lectura: analiza una ventana reciente de
  eventos (hasta 20 000 por página) y puede omitir grupos antiguos fuera de esa ventana.

### Novedades

- El registro de auditoría agrupado analiza una ventana reciente acotada (hasta 20 000
  eventos por página) en lugar de recorrer toda la tabla; la respuesta agrupada incluye el
  indicador `scan_capped` y las consolas muestran un aviso cuando el resultado se recortó a
  los eventos más recientes.
- Cuando la ventana se recorta, el total refleja solo los grupos escaneados (sin páginas
  siguientes falsas); en bases normales el total sigue siendo exacto.
- La ventana usa un índice dedicado para el orden por fecha, secuencia e identificador
  descendentes, y otro índice acelera las búsquedas de sentencias divididas.
- La consola de escritorio amplía el tiempo de espera de lectura del registro de auditoría a
  20 segundos.
- Los errores de transporte de la consola de escritorio ahora distinguen un tiempo de espera
  agotado de un plano de control inaccesible, tanto en el mensaje al usuario como en el
  registro.

### Mejoras

- El listado agrupado ya no recorre la tabla completa ni arma en memoria todos los eventos en
  bases grandes, evitando picos de memoria y esperas largas.
- El contexto de lotes se carga acotado a la ventana analizada, con una mirada hacia adelante
  limitada a 24 horas y límites por instancia y base de datos; el catálogo de enlaces y el
  análisis del SQL se reutilizan para el listado y sus anotaciones.
- Las comprobaciones de sentencias divididas se omiten cuando ningún evento de la ventana es
  candidato, ahorrando consultas.
- La consola web y la de escritorio muestran un aviso no bloqueante cuando solo se agruparon
  los eventos más recientes.
- El error real de transporte de la consola de escritorio se registra redactado (incluido el
  motivo del tiempo de espera), en lugar de mostrarse siempre como servicio detenido.
- La vista plana conserva la paginación acotada por índice y sigue siendo rápida.

### Correcciones

- Se corrige la vista de auditoría de la consola de escritorio que mostraba el mensaje
  genérico «El plano de control no está accesible en ... — en este host inicia el servicio:
  sc start SqlAuditPlatformControl» aunque el servicio estuviera activo: en bases de más de
  1 GiB la consulta agrupada de eventos superaba el tiempo de espera de 3 segundos.
- Se corrige el error de tiempo de espera que se etiquetaba como servicio caído o sin
  conexión.
- Se corrige el escaneo desbordado del listado agrupado en tablas de eventos muy grandes.

## [0.1.68] - 2026-12-26

### Antes de actualizar

- Haga una copia de seguridad antes de actualizar.
- Actualice el servidor y las dos consolas (web y escritorio) juntos; esta versión solo
  corrige la presentación del detalle del evento, no cambia la API ni los datos, y los
  eventos, detalles y datos sin procesar existentes se conservan sin cambios.

### Novedades

- En el detalle de un evento de auditoría (consola web y consola de escritorio), la sentencia
  SQL se muestra una sola vez como bloque principal.
- Las partes de una sentencia dividida conservan su numeración, sus rangos y sus avisos, pero
  ya no repiten el texto SQL.
- La sentencia base de un grupo ya no se repite cuando coincide con la sentencia principal o
  corresponde al grupo padre; las sentencias de las filas hijas se muestran en un campo
  acotado.
- Los bloques de SQL ahora se desplazan dentro de un campo acotado, como "Datos sin procesar"
  (260 píxeles en la consola de escritorio), en lugar de hacer crecer el detalle sin límite.

### Mejoras

- Se conserva **Copiar SQL** para la sentencia, las partes y los grupos.
- El bloque de datos sin procesar sigue acotado y con desplazamiento.
- Las vistas previas de las sentencias hijas quedan acotadas y con desplazamiento.

### Correcciones

- Se corrige la sentencia SQL duplicada en el detalle de un evento de auditoría (partes y
  grupo repetían el texto completo) en la consola web y en la de escritorio.
- Se corrige el SQL largo que agrandaba sin límite el detalle en la consola de escritorio.
- Mejoran la lectura y el desplazamiento de las sentencias largas en ambas consolas.

## [0.1.67] - 2026-12-26

### Antes de actualizar

- Haga una copia de seguridad antes de actualizar.
- Actualice el servidor y las dos consolas juntos para ver el registro de auditoría agrupado y el
  SQL completo; la API sigue siendo compatible: `GET /api/events` sin `grouped=1` mantiene el
  listado plano y las consolas envían el modo agrupado.
- No hay migración de base de datos.
- El agrupado se calcula al leer: las consultas históricas muy grandes sin filtros pueden ser más
  pesadas, y el contexto de lote está acotado a 2000 filas de lote por instancia y base de datos.

### Novedades

- El registro de auditoría agrupa las filas de una misma consulta o lote en 1 fila padre
  ("Consulta/lote") con las sentencias y acciones auditadas hijas desplegables y su cantidad,
  además de un interruptor **Vista plana** para conservar el listado por evento.
- Las sentencias largas (más de 4000) divididas en varias filas se colapsan en 1 sola fila.
- El detalle muestra el SQL completo por defecto con **Copiar SQL**, partes numeradas (`Parte 1/N`)
  con su desplazamiento y dónde empieza cada parte, y avisos de partes faltantes o incompletas.
- La API agrupada `GET /api/events?grouped=1` y el detalle exponen `group`, `split_part` y los
  desplazamientos de cada parte.
- Lo mismo está disponible en la consola web y en la de escritorio (la de escritorio ya no marca
  `⋯` por error); la TUI mantiene el listado plano.

### Mejoras

- El SQL completo se puede copiar.
- Los enlaces dudosos (`ambiguous` y `missing`) se muestran sin fusionar filas.
- Las filas hijas se ordenan cronológicamente y están acotadas: se muestran 100 visibles con aviso
  del total y del truncado.
- Se conservan los conteos de filas de la consulta.
- La consulta del archivo en frío admite la misma paridad con `grouped=1`.
- Las filas de incidentes usan el indicador `split_part` de la API.

### Correcciones

- Se corrige `⋯` que se mostraba por error en filas de escritorio no relacionadas de la misma hora
  o sesión.
- Se corrigen las sentencias divididas que aparecían como 10 o 20 filas separadas.
- Se corrige el detalle que ocultaba el SQL unido detrás de un interruptor o que no mostraba dónde
  empieza cada parte.
- Se aclara que SQL Server emite filas por acción auditada o lote, no por subconsulta.

## [0.1.66] - 2026-12-26

### Antes de actualizar

- Haga una copia de seguridad antes de actualizar.
- Actualice el servidor y las consolas juntos; esta versión solo pule los iconos de las consolas,
  no cambia la API ni los datos, y la configuración y las copias existentes no se ven afectadas.

### Novedades

- Cada elemento de la navegación lateral de Ajustes muestra ahora su icono en la consola web y
  en la de escritorio.
- Los iconos cubren General (Apariencia, Servidor), Datos (Almacenamiento, Zona horaria, Archivo
  firmado, Registros), Copias (Copia manual, Copias programadas), Acceso y seguridad (Directorio,
  MFA, Tokens API, Sesiones, Auditoría), Avisos y canales (Correo, Canales, Entregas, Salud) y
  Sistema.
- En la consola web, el selector de pestañas de Ajustes en ventanas angostas muestra el icono
  de la pestaña activa.

### Mejoras

- El color de los iconos de Ajustes acompaña al texto en los estados normal, activo y de
  selección.
- Los iconos son decorativos y quedan ocultos para los lectores de pantalla.
- Los iconos de la consola de escritorio van incorporados en la aplicación y no se agregan
  dependencias nuevas.

### Correcciones

- Se agregan los iconos que faltaban en el submenú de Ajustes presentado en la versión 0.1.65.

## [0.1.65] - 2026-12-26

### Antes de actualizar

- Haga una copia de seguridad antes de actualizar.
- El nuevo formato de copia `.sqlbackup` (versión 2) **no se puede leer en las versiones 0.1.64
  y anteriores**; para restaurar en una versión anterior use una copia creada con esa versión.
- Actualice el servidor y la CLI juntos; las copias existentes en formato v1 y los archivos
  `.zip` heredados se siguen restaurando en 0.1.65.
- La configuración de las copias programadas no cambia.
- Restaurar copias muy grandes todavía requiere memoria proporcional al contenido extraído.

### Novedades

- Las copias de seguridad ya no están limitadas a 1 GiB ni se construyen en memoria: el
  archivo se genera en disco en un directorio temporal privado y se cifra en bloques
  autenticados de 1 MiB a un `.sqlbackup` temporal; aplica a "Crear copia ahora", a las copias
  programadas y a `POST /api/backup`.
- `controld restore-backup` lee copias en formato v1, v2 y `.zip` heredados, y verifica la
  frase de contraseña y la integridad antes de tocar los datos.
- Ajustes ahora tiene navegación lateral agrupada (General, Datos, Copias de seguridad, Acceso
  y seguridad, Avisos y canales, Sistema) y muestra una sola sección a la vez en web y
  escritorio, en lugar de una página larga con todas las secciones apiladas.

### Mejoras

- Se pueden crear copias de bases de datos mayores de 1 GiB.
- La descarga manual transmite el archivo en lugar de construirlo en memoria.
- Las copias programadas y "ejecutar ahora" escriben de forma atómica en la carpeta de destino
  (temporal + renombrado) y eliminan los archivos parciales si falla.
- Mejor protección contra el truncado, el reordenamiento o la corrupción de los bloques.
- Limpieza de archivos temporales en Windows, macOS y Linux.
- En la consola web, la sección activa de Ajustes queda en el enlace (`#settings/<seccion>`) y
  en ventanas angostas la navegación se vuelve una barra horizontal desplazable.
- En la consola de escritorio, la barra lateral de Ajustes se recorre con el teclado y los
  atajos `e`, `z`, `c`, `l`, `s`, `b`, `g`, `o`, `F2` y `r` cambian a la pestaña correspondiente
  antes de ejecutar su acción; el botón Atajos abre el diálogo con los atajos disponibles.
- Los campos de contraseña y secretos de Ajustes no cambian: se siguen mostrando enmascarados y
  nunca se rellenan con el valor guardado.

### Correcciones

- Se corrige el error HTTP 500 `failed to create backup` / `database too large for an
  in-memory backup` cuando la base de datos del plano de control superaba 1 GiB.
- El error ya no aparece en Ajustes › Copia de seguridad.

## [0.1.64] - 2026-12-26

### Antes de actualizar

- Haga una copia de seguridad.
- Actualice el servidor y las dos consolas; esta versión cambia el servidor (incluye la migración
  automática de base de datos 0048, que agrega la tabla de inscripciones de MFA) y las consolas
  web y de escritorio (agregan el paso de verificación MFA al iniciar sesión y la subsección
  MFA en Ajustes › Seguridad).
- Los inicios de sesión existentes sin MFA siguen funcionando sin cambios.
- El token de administrador `admin.token` sigue siendo el acceso de emergencia sin MFA.

### Novedades

- Autenticación en dos pasos (TOTP) opcional para los inicios de sesión de directorio (LDAP):
  inscríbala desde Ajustes › Seguridad (MFA) en la consola web o de escritorio, que muestra una
  sola vez el secreto, un URI `otpauth://` y diez códigos de recuperación de un solo uso.
- Confirme la inscripción con un código para activarla; después, el inicio de sesión pide un
  código de 6 dígitos o un código de recuperación.
- Desactive la MFA con un código vigente y, si pierde el dispositivo, restablezca la cuenta
  localmente con `controld mfa-reset -username <user>`.
- Compatible con aplicaciones de autenticación de Android y de escritorio (SHA1, 6 dígitos,
  30 s).

### Mejoras

- Se rechaza la repetición de un código ya usado, los códigos de recuperación se consumen al
  usarse y se guardan como hash, y el secreto TOTP se guarda cifrado con la clave maestra de la
  plataforma.
- El inicio de sesión muestra un paso claro de verificación y errores `mfa_required` o
  `mfa_invalid`.
- Las cuentas de directorio con perfil de solo lectura también pueden inscribir MFA.
- Las sesiones de token de administrador y de token de API no pueden gestionar MFA (el acceso
  de emergencia queda sin inscripción).

### Correcciones

- El acceso administrativo por directorio ya puede exigir un segundo factor; la consola muestra
  el paso de verificación cuando la cuenta lo tiene activo.

## [0.1.63] - 2026-12-26

### Antes de actualizar

- Haga una copia de seguridad.
- Actualice el servidor y las consolas; esta versión cambia el servidor (incluye la migración
  automática de base de datos 0047, que agrega las tablas nuevas de tokens de API y de
  auditoría de administración) y las dos consolas (agregan la sección `Seguridad` en Ajustes).
- El token de administrador `admin.token` y las sesiones de LDAP existentes siguen funcionando
  sin cambios.

### Novedades

- Tokens de API con ámbito: cree, liste, rote y revoque tokens con nombre, ámbito `read` o
  `admin` y caducidad opcional; el secreto `sqlaudit_pat_…` se muestra una sola vez y se guarda
  como hash.
- Gestión de sesiones activas: liste las sesiones de directorio activas con la marca de sesión
  actual y revoque las que no necesite.
- Los tokens, las sesiones y la auditoría están disponibles por API y en Ajustes › Seguridad de
  las consolas web y de escritorio.
- Registro de auditoría de administración: registra quién, cuándo, el método, la ruta y el
  estado de cada cambio administrativo, se consulta con paginación y se muestra en ambas
  consolas.
- El token `admin.token` sigue siendo el acceso de emergencia.

### Mejoras

- Prioridad de autenticación: token de administrador, luego token de API, luego sesión de LDAP.
- Los tokens de API aplican su ámbito de lectura o administración y su caducidad; la revocación
  es inmediata y se registra el último uso de cada token.
- Las sesiones caducadas se purgan y la auditoría de administración se poda en el bucle de 10
  minutos (90 días y 10 000 entradas como máximo).
- Un usuario de solo lectura ve los controles deshabilitados con el aviso de que requieren
  administrador.

### Correcciones

- La consola ya no depende solo del token de administrador único: los accesos quedan acotados
  por ámbito y auditados.

## [0.1.62] - 2026-12-26

### Antes de actualizar

- Haga una copia de seguridad.
- Actualice el servidor y los agentes; esta versión cambia el agente (agrega la marca de
  recuperación segura) y el servidor (incluye la migración automática de base de datos 0046,
  que agrega las columnas de recuperación y clave de origen a la tabla de eventos y rellena la
  clave de origen una sola vez, lo que puede tardar en bases de datos grandes); las consolas no
  cambian en esta versión.

### Novedades

- Recuperación segura de filas saltadas por versiones del agente anteriores a 0.1.43: cree un
  archivo marcador `<archivo de cursor>.recover` junto al cursor del agente (uno por cada ruta
  de cursor) y reinicie el agente; el agente vuelve a leer todos los archivos de auditoría que
  sobreviven y marca los eventos como recuperados.
- El servidor deduplica por posición de origen (archivo de auditoría, desplazamiento y número
  de secuencia, con respaldo por contenido) y guarda solo las filas faltantes marcadas como
  recuperadas, de modo que las filas ya almacenadas no se duplican y repetir la recuperación no
  agrega nada.
- Las filas recuperadas se ven en el registro de auditoría, los informes, la cobertura y las
  evidencias, pero quedan excluidas de la evaluación de alarmas, del conteo de fallos
  consecutivos y del aprendizaje de primera aparición, para que no se vuelvan a disparar
  alarmas antiguas.
- El marcador `.reread` existente sigue siendo una relectura destructiva explícita.

### Mejoras

- El pase de recuperación sobrevive a caídas y reinicios, omite la espera de reposo para
  revisar todos los archivos que sobreviven y termina automáticamente.
- La migración 0046 agrega las columnas `recovered` y `source_key` y un índice para una
  deduplicación rápida.
- Las filas repetidas legítimas idénticas se conservan por conteo.

### Correcciones

- Volver a leer archivos de auditoría antiguos ya no duplica eventos almacenados ni vuelve a
  disparar alarmas antiguas.
- Los archivos de auditoría eliminados o rotados y ya inexistentes no son recuperables, y los
  duplicados creados por ejecuciones anteriores de `.reread` no se limpian (límites
  documentados).

## [0.1.61] - 2026-12-25

### Antes de actualizar

- Haga una copia de seguridad.
- Actualice el servidor y las consolas; esta versión cambia el servidor (agrega las copias de
  seguridad programadas y su programador), la consola web integrada y la aplicación de
  escritorio; no incluye migración de base de datos.
- Defina la variable de entorno `CONTROLD_BACKUP_PASSPHRASE` del servidor antes de activar las
  copias programadas o de usar "Back up now"/"Crear copia ahora": la frase de contraseña no
  se guarda ni se muestra, consérvela para las restauraciones.
- Elija un directorio de destino en el servidor con permisos de escritura para el servicio.

### Novedades

- Copias de seguridad programadas y cifradas de la base de datos del plano de control y del
  directorio de datos: sección `Backups` en la consola web y "Copias de seguridad" en la de
  escritorio, con activación, frecuencia diaria o semanal, día de la semana, hora en la zona
  horaria de la plataforma, directorio de destino, retención de 1 a 50 copias, lista de copias
  con tamaños y fechas y ejecución manual.
- La API de administración expone `GET /api/backup-schedule`, `PUT /api/backup-schedule`,
  `GET /api/backups` y `POST /api/backups/run`.
- Un programador por minuto crea archivos `.sqlbackup` con el mismo formato cifrado que las
  descargas manuales y conserva las N copias más recientes creadas por la plataforma
  (retención por cantidad).
- La restauración usa la herramienta `restore-backup` existente con la misma frase de
  contraseña.

### Mejoras

- Ambas consolas muestran la última ejecución, su estado, el error y el archivo generado.
- Los fallos se registran sin detener el programador.
- Se muestra si la frase de contraseña está configurada, con una advertencia cuando falta.
- El directorio de destino se valida como escribible antes de guardar la configuración.
- Las escrituras de las copias son atómicas.

### Correcciones

- El estado y los errores de la copia programada se muestran en ambas consolas en lugar de
  quedar solo en el servidor.

## [0.1.60] - 2026-12-25

### Antes de actualizar

- Haga una copia de seguridad.
- Actualice el servidor, los agentes y las consolas; esta versión cambia el agente (decodifica
  los nombres de inventario y reporta los avisos en la salud), el servidor (agrega la migración
  automática de base de datos 0045 con la columna de avisos y actualiza los scripts generados)
  y las dos consolas (muestran el aviso y el motivo de las auditorías).
- Regenere y aplique los scripts `server-spec` y `row_counts` si recreó su auditoría del
  servidor, para limpiar especificaciones obsoletas.

### Novedades

- Los avisos informativos de lectura de auditoría (registros ilegibles, ruta no leída) se
  separan ahora de los errores reales de lectura en la salud de auditoría: nuevo campo `notice`
  y motivo de advertencia `audit_notice`, mostrados en las consolas web y de escritorio.
- El monitoreo de salud notifica ambos por separado, de modo que un error real de lectura dentro
  de los 10 minutos siguientes a un aviso ya no queda silenciado.
- Los incidentes de registros ilegibles listan sus eventos en la web, el escritorio y la API
  (consistente con la evaluación de alarmas).
- El inventario de SQL Server tolera nombres inválidos y aísla los fallos por base de datos, de
  modo que el pedido de inventario se completa.

### Mejoras

- Los nombres de inventario se leen como varbinary acotado con decodificación UTF-16 tolerante
  (los caracteres inválidos se convierten en U+FFFD; esa base de datos informa un error mientras
  el resto continúa).
- Los scripts `server-spec` y `row_counts` reemplazan una especificación de auditoría obsoleta
  ligada a una auditoría recreada en lugar de fallar con 50005.

### Correcciones

- El script `server-spec` ya no falla con 50005 tras eliminar y recrear la auditoría del
  servidor.
- Los incidentes de registros ilegibles ya no aparecen vacíos.
- Un aviso de registro ilegible ya no oculta un error real de lectura durante 10 minutos.
- Una base de datos con un nombre de inventario inválido ya no interrumpe todo el inventario ni
  el pedido.

## [0.1.59] - 2026-12-25

### Antes de actualizar

- Haga una copia de seguridad.
- Actualice el servidor y los agentes; esta versión cambia el servidor (incluye la migración
  automática de base de datos 0044 y conserva su avance de limpieza de cobertura tras
  reiniciar) y el agente (ajusta el sondeo en reposo), mientras que las consolas no cambian.

### Novedades

- La limpieza de cobertura de alarmas recuerda ahora su posición entre reinicios y drena hasta
  1000 filas por ciclo en pasos acotados.
- Una marca de agua monotónica de cobertura evita que un salto atrás del reloj repita alertas
  de eventos cuya cobertura ya se había limpiado.
- El agente deja de consultar en cada sondeo todos los archivos de auditoría con nombre o
  abiertos que no cambian, cuando el listado de la carpeta informa datos sin cambios, usando el
  retroceso acotado de archivos en calma (los datos nuevos se siguen detectando en el
  siguiente sondeo cuando cambian los datos del listado, y en como máximo 4 minutos con un
  listado obsoleto).

### Mejoras

- Nuevo índice de expresión (migración 0044) para la búsqueda de grupos de incidentes pasados
  sin distinguir mayúsculas, verificado en el plan de consulta.
- En un escenario simulado de 10 minutos con 16 archivos abiertos en reposo, las consultas del
  archivo más reciente por sondeo bajan de 1920 a 112 (unas 17 veces menos).
- Relojes muy adelantados al futuro elevan de forma conservadora la marca de agua persistida
  hasta que la hora real los alcanza.

### Correcciones

- Reiniciar el servidor ya no pierde el avance de la limpieza de cobertura.
- Un reloj atrasado cerca de la ventana de cobertura de 7 días ya no vuelve a alertar de
  eventos cuya cobertura ya se había limpiado.

## [0.1.58] - 2026-12-25

### Antes de actualizar

- Haga una copia de seguridad.
- Actualice el servidor, los agentes y las consolas; esta versión cambia el agente, la API del
  servidor y las dos consolas, e incluye la migración automática de base de datos 0043, que
  agrega el modo de lectura a la salud de las auditorías del agente.

### Novedades

- El agente informa ahora el modo de lectura de cada auditoría (por archivo, patrón completo o
  respaldo de análisis completo) en su salud de auditoría; las consolas web y de escritorio lo
  muestran en el detalle del agente y de salud, y avisan cuando la lectura está degradada
  (patrón completo o respaldo de análisis completo); la API expone `reading_mode`.
- Las órdenes de reinicio y actualización bloqueadas informan ahora un código de motivo
  estructurado (`not_a_service`, `recovery_not_configured`, `recovery_unverified`) en lugar de
  solo un texto en inglés, y ambas consolas lo traducen.

### Mejoras

- El respaldo de análisis completo se ve mientras está activo y desaparece tras un sondeo
  limpio.
- Los agentes y servidores antiguos siguen funcionando: si falta el campo, no se muestra, y si
  falta el código estructurado, se muestra el mensaje anterior como respaldo.

### Correcciones

- Las consolas ya no dependen del mensaje en inglés del servidor para explicar por qué se
  bloquea un reinicio cuando el código estructurado está disponible (los rechazos de la
  consola web conservan el respaldo anterior).

## [0.1.57] - 2026-12-25

### Antes de actualizar

- Haga una copia de seguridad.
- Actualice el servidor, los agentes y las consolas; esta versión cambia el agente y las
  plantillas de instalación (instalador de Windows y plantillas de PowerShell y systemd), y no
  trae migración de base de datos nueva (la última sigue siendo la 0042).
- En Linux, detenga cualquier agente antiguo iniciado a mano que use el mismo directorio de
  datos antes de actualizar; ahora solo se permite una instancia por directorio de datos.
- En Windows, si vació a propósito la lista de acciones de recuperación del servicio, vuelva a
  configurar la recuperación para permitir el reinicio remoto y las actualizaciones del agente.

### Novedades

- Actualización segura del agente: si una versión nueva no logra arrancar, el agente vuelve
  solo a la versión anterior en el siguiente arranque, tanto en primer plano como en el
  servicio de Windows.
- Bloqueo de instancia única en Linux: un segundo agente sobre el mismo directorio de datos
  falla de inmediato con un mensaje claro; los comandos de administración siguen disponibles.
- La reparación del servicio en Windows respeta una lista de acciones de recuperación vaciada a
  propósito: la deja vacía y rechaza el reinicio remoto y las actualizaciones con el aviso de
  recuperación no configurada hasta que se configure de nuevo.

### Mejoras

- Los instaladores del agente (instalación desde el paquete y plantillas de PowerShell y
  systemd) esperan a que el servicio permanezca en marcha unos 4 segundos antes de aceptar la
  instalación; si se detiene en ese tiempo, se aplica la reversión existente.
- La reversión de una actualización fallida deja constancia de la reversión comprobada en el
  registro del agente.

### Correcciones

- El instalador ya no informa de un servicio como instalado si se detiene a los pocos segundos
  de arrancar.
- La reversión tras una actualización fallida cubre ahora los fallos que ocurren durante la
  carga de la configuración y el inicio del registro, tanto en primer plano como en el servicio
  de Windows.

## [0.1.56] - 2026-12-25

### Antes de actualizar

- Haga una copia de seguridad.
- Actualice el servidor y la consola de escritorio; esta versión cambia la consola web
  integrada y la app de escritorio, el agente no cambia y no hay migración de base de datos
  nueva (la última sigue siendo la 0042).

### Novedades

- Gestión de ventanas de mantenimiento en el escritorio (Alarmas › Mantenimiento): lista de
  ventanas activas, próximas y pasadas, crear, editar y eliminar; solo administradores.
- Gestión de informes programados en el escritorio (Informes › Programados): crear, editar y
  eliminar, interruptor para activar, descargar el último archivo; solo administradores.
- Descarga de evidencia firmada desde el registro de auditoría del escritorio (tecla `v`) y
  desde el detalle de un incidente.
- Descarga manual del paquete del agente (`.zip`) junto al instalador.
- Paleta de comandos en el escritorio con Ctrl/Cmd+K: vistas, agregar servidor, editar
  instancia, scripts, nueva regla, búsqueda, rangos (incluido 30d), filtros, actualización
  automática, actualizar, idioma, tema, cerrar sesión y navegación de auditoría.
- Vista dedicada de Integridad en la web: entrada en el menú, selector de instancia, horas
  sin sello, resumen de sellos, actualizar y atajos `i`, `s`, `v` y `r`.
- Exportación de sellos en JSON desde la vista Integridad del escritorio (tecla `e`).

### Mejoras

- El interruptor de actualización automática también pausa la actualización automática de la
  vista Registros, con un aviso de pausa.
- El formulario de informes programados recorre sus campos con Tab y Shift+Tab.
- La etiqueta «Correo» en español para los canales de correo en el selector de informes
  programados.
- El detalle de evento del escritorio muestra el aviso de sentencia incompleta.

### Correcciones

- Los avisos de integridad del panel y de Agentes abren ahora la vista Integridad con la
  instancia ya seleccionada.
- Se actualizaron las ayudas de las acciones nuevas.

## [0.1.55] - 2026-12-25

### Antes de actualizar

- Haga una copia de seguridad.
- Actualice el servidor, el agente y las consolas; esta versión cambia los textos del agente, de las consolas y del servidor, y no trae migración de base de datos nueva (la última sigue siendo la 0042).
- Cada consola elige su propio idioma; el servidor usa `SQLAUDIT_LANG` o el encabezado `Accept-Language` del cliente, con español por defecto.

### Novedades

- Versión en inglés (ES/EN) de la app de escritorio, de las consolas de terminal (`sqlaudit-tui`
  y la consola del agente) y de los asistentes de configuración, con español por defecto e
  inglés seleccionable desde la propia aplicación (Ajustes › Idioma en el escritorio,
  Configuración en la consola del agente y `L` en `sqlaudit-tui`), que queda recordado.
- Los textos generados por el servidor (salud, informes PDF/CSV, correos, prueba de SMTP,
  plantillas y avisos de informes programados) siguen `SQLAUDIT_LANG` o el encabezado
  `Accept-Language` del cliente, con español por defecto.
- El idioma también se puede elegir con `--lang es|en`, `SQLAUDIT_LANG`, `LANGUAGE` (en
  `agent.conf`) o `lang` (en `tui.conf`).

### Mejoras

- Las razones de riesgo de los informes del escritorio siguen el idioma de la interfaz;
  también se tradujeron los tooltips de las ventanas y los registros de inicio.
- Los mensajes del CLI y del servicio del agente (lanzadores, explicaciones de ACL y mensajes
  del instalador y de la actualización) están disponibles en inglés.
- La consola web envía `Accept-Language` con su idioma activo.
- Nombres de ejemplo neutrales en la documentación y en las pruebas.

### Correcciones

- Los avisos de sesión no autorizada se reconocen en ambos idiomas en todas las vistas del
  escritorio (la interfaz en inglés ya no interpreta mal los 401).
- El aviso de los informes programados, los nombres predeterminados de las plantillas y los
  marcadores de cambio de configuración respetan el idioma en lugar de quedar siempre en
  español.
- Una prueba ya no compite por el idioma global.

## [0.1.54] - 2026-12-25

### Antes de actualizar

- Haga una copia de seguridad.
- Actualice el servidor y las consolas; esta versión no cambia el agente ni trae migración de base de datos nueva (la última sigue siendo la 0042).
- La reapertura automática del escritorio aplica solo a actualizaciones iniciadas desde la app en Windows; si inicia la actualización desde la web o la línea de comandos, cierre y vuelva a abrir el escritorio a mano.
- Para sellar desde el escritorio se necesita rol de administrador; ver sellos, reconciliación y verificar están disponibles para todos los usuarios.
- Si venía viendo horas cerradas sin sello de una instancia con mucho historial, puede sellarlas desde Escritorio › Integridad › Sellar ahora (o esperar al sellado automático).

### Novedades

- Pantalla «Integridad» en el escritorio: selección de instancia, lista de sellos, reconciliación, verificación de la cadena y «Sellar ahora» para las horas cerradas pendientes (requiere administrador). Los avisos de integridad de «Requiere atención» abren esta pantalla con la instancia ya seleccionada.
- El escritorio se vuelve a abrir solo al terminar una actualización del host iniciada desde la propia app en Windows, mediante un ayudante oculto que espera al instalador y relanza la consola en la sesión del usuario.

### Correcciones

- El dashboard ya no marca «Horas sin sello de integridad» por la hora UTC en curso (que está abierta y no se puede sellar): solo cuentan las horas cerradas sin sello.
- La API y la guía de actualización precisan el avance del sellado y cuándo se reabre la consola.

### Mejoras

- La vista Integridad del escritorio replica el panel web (sellos, reconciliación, verificar y sellar); la exportación JSON de sellos sigue disponible en la web y la API.
- **Limitación:** la reapertura automática tras actualizar solo ocurre si la actualización se inició desde la app de escritorio en Windows; si se inicia desde la web o la línea de comandos, el instalador cierra la consola y no la vuelve a abrir.
- **Limitación:** la reapertura no se probó de punta a punta con un instalador real en la sesión del usuario (se cubrió con pruebas de política, comandos y compilación); el ayudante usa `sqlaudit-tui.exe` oculto y espera como máximo 10 minutos al instalador antes de abrir igualmente.
- **Limitación:** «Sellar ahora» sella todas las horas cerradas pendientes de la instancia seleccionada; con mucho historial puede tardar. Para rangos puntuales use la API con `from`/`to`.
- **Limitación:** la vista Integridad del escritorio no exporta sellos en JSON.

## [0.1.53] - 2026-12-25

### Antes de actualizar

- Haga una copia de seguridad.
- Actualice el servidor y las consolas; esta versión no cambia el agente ni trae migración de base de datos nueva (la última sigue siendo la 0042).
- La banda «Requiere atención» del dashboard aparece con el servidor y las consolas actualizados; una consola anterior con un servidor nuevo ignora el campo nuevo sin romperse.

### Novedades

- Panel de atención en el dashboard (web y escritorio): banda «Requiere atención» con agentes sin conexión o degradados (cobertura en riesgo o excedida, reglas de exclusión degradadas, error de lectura o auditoría detenida), integridad de sellos, entregas de avisos fallidas y cambios de línea base; muestra «todo en orden» cuando no hay hallazgos.
- Widgets de integridad (último sello, horas faltantes e instancias inválidas), entregas fallidas, cambios de línea base y aviso de ventanas de mantenimiento activas (de la instancia indicada o globales).
- El filtro de instancia del dashboard ahora acota también la flota, los incidentes, el inventario faltante y las versiones de agentes; la API del dashboard suma el objeto `attention` de forma compatible.

### Mejoras

- Navegación por teclado en los ítems accionables de atención del escritorio (J/K o flechas, Tab, Enter/Espacio) y en la web, con accesos a Agentes, Integridad, Configuración (canales y entregas) y Alarmas › Ventanas de mantenimiento según la vista existente.
- **Limitación:** el escritorio no tiene vistas propias de integridad ni de ventanas de mantenimiento; esos hallazgos se muestran como información sin enlace desde el Panel.
- **Limitación:** las entregas fallidas se cuentan de forma global aunque haya filtro de instancia, porque la entrega no guarda la instancia.
- **Limitación:** los hallazgos de agentes y las ventanas de mantenimiento activas reflejan el estado actual (no el rango elegido); integridad, entregas y línea base usan el rango del dashboard.

## [0.1.52] - 2026-12-25

### Antes de actualizar

- Haga una copia de seguridad.
- Actualice el servidor, las consolas y los agentes; el agente no cambia en esta versión.
- El primer arranque migra la base de datos para esta versión (migración 0042). **No lo
  interrumpa.** La migración reconstruye la tabla de entregas de notificaciones y conserva
  el historial.
- Guarde la clave pública del archivo para verificar evidencias.
- Conserve los paquetes de evidencia fuera del servidor.

### Novedades

- Paquete de evidencia firmado: desde un incidente («Descargar evidencia firmada») o desde el
  registro con filtros y rango, se descarga un ZIP con los eventos, el manifiesto (SHA-256) y
  la firma Ed25519 con la clave del archivo; se verifica sin la plataforma con
  `controld verify-evidence <zip> --public-key <clave.pem>` (la clave pública está en
  Ajustes de archivo).
- Informes programados: diarios o semanales a una hora en la zona horaria de la plataforma,
  en CSV o PDF, enviados a los canales; se conservan los últimos 5 archivos y se descargan
  desde Informes.
- Ventanas de mantenimiento: por instancia o todas, entre fechas; durante la ventana no se
  envían avisos de alertas (los incidentes se registran igual); la salud no se silencia.

### Mejoras

- Nuevas pantallas web (evidencia, informes programados, ventanas); API y CLI disponibles;
  el escritorio no cambia en esta versión (las pantallas administrativas nuevas quedan en
  la web).
- **Limitación:** los informes programados avisan por los canales con el nombre del archivo y
  se descargan de la consola (el correo no lleva adjuntos).
- **Limitación:** una ventana por instancia aplica a reglas con esa instancia en el filtro o
  en el agrupamiento.
- **Limitación:** los informes «por cuenta»/riesgo requieren los campos opcionales
  cuenta/preset.
- **Limitación:** los informes con rango «todo» se limitan a 366 días.

## [0.1.51] - 2026-12-25

### Antes de actualizar

- Haga una copia de seguridad.
- Actualice el servidor, las consolas y los agentes; esta versión no tiene cambios de agente
  ni scripts nuevos.
- El primer arranque migra la base de datos para esta versión (migración 0041). **No lo
  interrumpa.**
- La nueva alerta de datos clasificados y la condición «clasificado» requieren el inventario
  del agente y la categoría dml; si faltan, la regla no coincide y la cobertura lo indica.
- La línea de tiempo lee eventos guardados, con los mismos filtros y permisos que el resto
  de la plataforma.
- Revise que las reglas recomendadas editadas sigan activas.

### Novedades

- Acceso a datos clasificados: nueva alerta recomendada «Acceso a datos clasificados» y
  condición «clasificado» para reglas propias; tiene en cuenta tablas con clasificación de
  sensibilidad nativa de SQL Server o etiqueta propia, y el incidente muestra filas y duración
  si la base registra filas reales.
- Línea de tiempo por cuenta o IP entre instancias, en la vista web y en la del escritorio:
  cronológica por día, con filtros de instancia y rango.
- Editar alertas recomendadas ya activas con el botón Editar y sus condiciones especiales
  (fallos previos, fuera de horario, equipo nuevo, filas, clasificado) sin borrarlas; editar
  «Equipo nuevo» conserva los equipos aprendidos.
- Nuevo diseño de Exclusiones: tarjetas de resumen (reglas activas, eventos ocultos, alarmas que
  perderían eventos), pestañas Sugerencias/Reglas y campos a la izquierda con valores a la
  derecha; en el escritorio, dos paneles con teclado.

### Mejoras

- Nuevos endpoints `GET /api/timeline` y `GET /api/exclusions/overview` (el estimado incluye
  «desde» si no alcanzó el rango).
- `classified` en reglas y plantilla recomendada 23.
- La elección de campo y valores en Exclusiones acelera encontrar el ruido.

## [0.1.50] - 2026-12-25

### Antes de actualizar

- Haga una copia de seguridad.
- Actualice el servidor, los agentes y las consolas; esta versión cambia el agente.
- El primer arranque migra la base de datos para esta versión (migración 0040). **No lo
  interrumpa.**
- La reconciliación cuenta desde el arranque del agente y hasta 200 archivos, y puede mostrar
  diferencias por eventos en búfer.
- Los sellos son solo de horas UTC cerradas y no rellenan horas faltantes anteriores al último
  sello.
- Exporte los sellos fuera del servidor para que sirvan como prueba.
- En Linux la cobertura es estimada.

### Novedades

- Aviso anticipado de riesgo de pérdida: el agente informa cuántos archivos de auditoría hay, el
  más viejo, el tamaño total y los límites; la salud muestra cobertura y atraso (advertencia al
  50 % y crítico al 100 %; también con el agente caído con lo último sabido).
- Reconciliación por archivo entre filas entregadas y guardadas (panel Integridad en la web).
- Sellos de integridad por hora UTC con cadena SHA-256, botón/API para sellar horas cerradas,
  verificar (detecta eventos modificados o quitados) y exportar los sellos en JSON.

### Mejoras

- Las reglas de exclusión reducidas por un problema temporal de SQL Server reintentan el conjunto
  completo a los 10 minutos (duplicando hasta 60) y se reportan como advertencia con cuántas
  aplican y cuándo reintentan, no como error crítico de lectura.

### Correcciones

- En Linux el tiempo del archivo más viejo se estima por su última escritura (fecha de creación
  1601), conservador para avisar antes.

## [0.1.49] - 2026-12-25

### Antes de actualizar

- Haga una copia de seguridad.
- Actualice el servidor, los agentes y las consolas; esta versión cambia el agente.
- El primer arranque migra la base de datos para esta versión (migración 0039). **No lo interrumpa.**
- Vuelva a generar y ejecutar el script server-spec en cada SQL Server para auditar permisos sobre
  tablas (GRANT/REVOKE/DENY); mientras tanto la salud lo marca como «script de auditoría
  desactualizado».
- El primer reporte de línea base no alerta: solo sirve de línea base.
- La configuración y los permisos se leen solo: la plataforma no cambia nada en SQL Server.
- La línea base guarda hasta 5,000 cambios por instancia y los conserva 90 días.

### Novedades

- Línea base de configuración y permisos: el agente lee la configuración del servidor, los permisos
  y roles del servidor, los logins, las opciones de las bases y los permisos y roles de cada base;
  al arrancar y cada 6 horas.
- Cuando algo cambia, la alerta dice qué cambió, cómo estaba antes y cómo estaba después, y sugiere
  el comando para volver atrás cuando se puede derivar.
- Nueva alerta recomendada «Cambios de configuración y permisos del servidor»: el primer snapshot
  solo sirve de línea base y no avisa.
- Alertas recomendadas nuevas: TRUSTWORTHY, ensamblados CLR con permisos peligrosos, cambios de
  dueño (ALTER AUTHORIZATION) y cambios de miembros de los roles del servidor. Con las 17
  existentes y la de línea base son 22.

### Mejoras

- El script server-spec agrega `SCHEMA_OBJECT_PERMISSION_CHANGE_GROUP` para auditar
  GRANT/REVOKE/DENY sobre tablas.
- Las instancias con el script anterior muestran «script de auditoría desactualizado»
  (informativo) hasta que se vuelva a ejecutar.

### Correcciones

- En el incidente se muestra el bloque «Cambios detectados» con antes → después y el botón Copiar
  rollback.
- Las plantillas nuevas explican que un intento fallido puede figurar como exitoso (la auditoría
  registra el permiso, no el resultado).

## [0.1.48] - 2026-12-25

### Antes de actualizar

- Haga una copia de seguridad.
- El primer arranque migra la base de datos para esta versión (migración 0038: agrega la tabla de filas
  por base). **No lo interrumpa.** Los lotes ya guardados no se pierden.
- Para activar el interruptor, las categorías de la instancia deben incluir `dml` (la vista lo avisa;
  no se activa sola). Al activarlo se agrega `admin` automáticamente.
- El script por base lo ejecuta un administrador de SQL Server en la base elegida; el login del
  agente no tiene permiso.
- **Costo:** se genera un evento de lote por cada lote SQL de las sesiones cuya base actual es la
  elegida, con la sentencia completa y los valores literales (incluye los `SET` de conexión y otras
  aplicaciones). Borrar el interruptor no quita el grupo de auditoría del servidor hasta que el DBA
  lo haga.
- **Limitaciones medidas:** una sentencia que falla antes de ejecutarse no genera evento; un fallo
  dentro del procedimiento llega como exitoso (el indicador es el permiso concedido); un lote largo
  llega partido en varias filas que repiten el mismo conteo (se cuenta una vez).

### Novedades

- Filas reales y duración de cada consulta ligadas a la consulta: interruptor por base de datos
  «Registrar filas y duración» (apagado por defecto) que genera un script para el DBA (se ejecuta
  como administrador en esa base; idempotente).
- En el detalle del SELECT/INSERT/UPDATE/DELETE/EXECUTE (y en la fila) se ve el bloque «Resultado de
  la consulta»: filas devueltas/afectadas, duración y tablas tocadas en orden; si no se puede ligar
  con seguridad dice «No se pudo determinar a qué lote corresponde» y nunca muestra números de otra
  sesión.
- Los lotes BATCH_COMPLETED/RPC_COMPLETED se guardan pero no se muestran como filas: hay un filtro
  avanzado «incluir lotes (BATCH_COMPLETED)» apagado por defecto.

### Mejoras

- La alerta de lectura masiva cuenta cada lote una sola vez (aunque venga partido) y su incidente
  muestra los accesos de la consulta, no el lote.
- Las alertas de configuración y servidor ligado ya no saltan por el texto de un lote.

### Correcciones

- Tras la prueba en SQL Server 2022: el script por base se ejecuta en un solo lote; las consultas
  SELECT se ligan a su propio lote (el más cercano por ventana de tiempo; empate = no determinado,
  nunca otro lote).

## [0.1.47] - 2026-12-25

### Antes de actualizar

- Haga una copia de seguridad.
- El primer arranque prepara la base de datos para esta versión. **No lo interrumpa.** La migración
  0037 agrega el tipo de objeto (tabla o procedimiento) a los seguimientos; los seguimientos
  anteriores quedan como tablas.
- Las categorías de la instancia deben incluir `dml` para ver DML y ejecuciones de procedimientos,
  y `ddl` para cambios de estructura. Si faltan, la vista lo avisa.
- El filtro de la auditoría sigue siendo del operador: la plataforma no lo toca.
- **Limitaciones medidas:** una sentencia que falla antes de ejecutarse no genera evento; un fallo
  dentro del procedimiento llega como exitoso (el indicador es el permiso concedido); `TRUNCATE`
  llega como `ALTER_TABLE` más `DELETE`; `sp_rename` deja ruido de catálogo.

### Novedades

- Bases de datos agrupa las bases por instancia: las instancias se pliegan y muestran sus bases, y
  al entrar a una base se ven sus tablas y procedimientos.
- Seguir una tabla ya es solo una marca en la plataforma que muestra sus eventos de la auditoría
  general (SELECT, INSERT, UPDATE, DELETE, ALTER, DROP, TRUNCATE y demás), sin generar ni ejecutar
  scripts por base.
- Se pueden seguir procedimientos almacenados (`esquema.nombre`) y ver sus ejecuciones (EXECUTE),
  últimas ejecuciones y cuentas.

### Mejoras

- El seguimiento se aplica en cerca de 60 s sin tocar SQL Server; el estado de cobertura y la salud
  salen de los eventos guardados. Ya no hay que ejecutar nada en el servidor.

### Correcciones

- Se quitó el botón y la ruta del script de tablas, que antes se generaba por base.
- Los índices y las estadísticas llegan sobre la tabla.

## [0.1.46] - 2026-12-25

### Antes de actualizar

- Actualice el servidor, las consolas y los agentes, como de costumbre.
- Los incidentes resueltos antes de esta versión no guardan los eventos que contaron, así que pueden
  abrir un incidente una vez más al actualizar. Una vez resueltos con la versión 0.1.46, esos
  eventos ya no se cuentan.
- Las reglas creadas en versiones anteriores con una ventana de más de 7 días siguen funcionando,
  pero para editarlas debe bajar la ventana a 7 días o menos (mientras tanto, la vista previa
  responde un error).
- Si en la versión 0.1.45 ejecutó el script `server-audit` y este escribió cláusulas de exclusión
  en el filtro de la auditoría, el nuevo script deja ese filtro tal como está: vuelva a poner su
  propio filtro con `ALTER SERVER AUDIT [SqlAuditPlatform] WHERE <su filtro>` o quítelo con
  `REMOVE WHERE` (apagando y encendiendo la auditoría con `STATE OFF`/`STATE ON`).

### Mejoras

- Las exclusiones ahora las aplica solo el agente. El script server-audit ya no escribe reglas en el filtro de la auditoría de SQL Server: borrar o cambiar una regla deja de ocultar eventos en menos de un minuto, sin volver a ejecutar ningún script. Los eventos excluidos siguen quedando en los archivos de auditoría.
- La ventana de una regla tiene un máximo de 7 días; se comprueba al guardar y en la vista previa.

### Correcciones

- Al resolver un incidente de alarma, manualmente o por sí mismo, sus eventos ya no vuelven a
  contarse en ninguna alarma: un solo evento nuevo no lo reabre; solo un nuevo lote de eventos que
  alcance el umbral abre un incidente nuevo. Ahora se aplica a todas las reglas, no solo a las que
  tienen una condición especial.
- En un incidente resuelto ya no aparece «sigue ocurriendo».

## [0.1.45] - 2026-12-24

### Antes de actualizar

- Actualice el servidor, los agentes y las consolas.
- **Actualice todos los agentes:** un agente sin actualizar ignora las reglas con varios criterios
  y no oculta nada con ellas.
- El primer arranque prepara la base de datos. **No lo interrumpa.**
- Si en versiones anteriores usó «Excluir del grupo» desde un incidente, revise la lista de reglas
  en Ruido / Exclusiones: podía ocultar todos los inicios de sesión fallidos sin avisar.
- Si ya creó reglas con varios criterios, no vuelva a la versión 0.1.44 sin revisarlas antes.
- El nombre de la máquina lo envía el programa cliente y se puede falsificar: téngalo en cuenta al
  usarlo en una regla.
- Los eventos ocultados no se guardan y no se pueden recuperar.

### Novedades

- Las exclusiones admiten cualquier número de criterios: un evento se oculta solo cuando cumple
  **todos** (por ejemplo, usuario, base y máquina).
- Los criterios posibles son usuario, base, acción, objeto, dirección IP, aplicación y máquina.
- Puede elegir «Excluir…» desde cualquier evento o incidente: sus datos aparecen listos para
  marcar.
- Puede editar una regla guardada y ver quién la creó o la cambió.

### Mejoras

- Antes de guardar una regla, se muestra cuántos eventos ocultaría cada criterio por separado y
  todos juntos, con ejemplos.
- También avisa si la regla ocultaría inicios de sesión fallidos, cambios de permisos o de la
  auditoría, o actividad de cuentas de administrador, y muestra las alarmas que perderían eventos.
- En bases de datos grandes, el cálculo revisa los eventos más recientes durante unos 5 segundos
  e indica desde cuándo. Para guardar, debe aceptarlo expresamente.

### Correcciones

- Excluir desde un incidente o volver a activar una regla guardaba sin vista previa ni avisos.
- La vista previa podía mostrar 0 para una regla que sí ocultaba eventos (con los códigos internos
  de las acciones de SQL Server o con mayúsculas y minúsculas en letras acentuadas).
- Una cuenta normal que solo ejecuta consultas ya no se presenta como administrador.
- En la consola de escritorio, el botón «filtrar por» tapaba un título.
- Las reglas de exclusión nunca detienen la auditoría: si SQL Server no puede aplicarlas (por
  ejemplo, por haber demasiadas), el agente deja de aplicarlas y entrega todos los eventos, y la
  salud de esa ruta lo indica como error hasta que las reglas vuelvan a aplicarse.

## [0.1.44] - 2026-12-24

### Antes de actualizar

- **Actualice los agentes:** las mejoras y correcciones de esta versión están en ellos.
- Es mejor actualizar cuando el agente está al día. Si dos auditorías ya comparten una carpeta,
  actualizar mientras quedan eventos atrasados puede repetir algunos.
- No vuelva a la versión 0.1.43 en un agente que tenga eventos pendientes.
- **Limitación conocida:** con SQL Server 2016 o anterior, con Azure SQL o si el agente no tiene el
  permiso `VIEW SERVER STATE`, se sigue leyendo como antes: use una sola auditoría por carpeta.
- **Limitación conocida:** el diseño admite que dos instancias de SQL Server compartan una carpeta,
  pero no se ha probado en servidores reales: use una carpeta por instancia.
- **Limitación conocida:** leer varias carpetas de auditoría con un mismo agente y mover la
  auditoría de carpeta se comprobaron con simulaciones, no en un servidor real: después de mover la
  auditoría, compruebe que siguen llegando eventos.

### Mejoras

- El agente guarda su posición en cada archivo de auditoría y compara la carpeta con lo que ya ha
  leído. Así, dos auditorías pueden compartir una carpeta sin perder eventos.
- Ponerse al día después de una interrupción usa, en nuestra prueba, cerca de una cuarta parte de la
  CPU del SQL Server que usaba la versión 0.1.43.
- Las carpetas de auditoría se buscan cada 5 minutos en lugar de cada 6 horas: si mueve la
  auditoría, no hace falta reiniciar.
- La salud de la auditoría muestra las carpetas que nunca se han leído y los archivos borrados antes
  de leerse.

### Correcciones

- Un agente que se detenía de golpe mientras enviaba podía perder eventos si, entre tanto, cambiaban
  las exclusiones o las categorías, o se borraba el archivo.
- Con varias carpetas de auditoría, una sin actividad detenía la lectura de las demás.

## [0.1.43] - 2026-12-23

### Antes de actualizar

- Haga una copia de seguridad.
- Actualice primero el servidor y después los agentes y la consola de escritorio.
- **Actualice también los agentes, no solo el servidor:** la pérdida de eventos y la detención de la
  auditoría descritas en Correcciones se corrigen en el agente. Conserve los archivos `.sqlaudit`.
- El primer arranque puede tardar más mientras se prepara la base de datos. **No lo interrumpa.**
- En cada SQL Server, vuelva a generar y ejecutar el script de especificación del servidor
  (`server-spec`) para auditar los cambios de contraseña. **No lo cancele:** la auditoría del
  servidor podría quedar apagada. Después compruébela con el script de verificación.
- En cada SQL Server, vuelva a generar y ejecutar el script de permisos del agente. En SQL Server
  2022 o posterior hacen falta dos permisos nuevos para listar todas las bases. Permiten ver las
  definiciones (por ejemplo, el código de vistas y procedimientos), pero no leer los datos de las
  tablas.
- Un agente de Windows instalado con `install-windows.ps1` puede quedar detenido al actualizarse.
  Con el servidor ya actualizado, genere un paquete nuevo y ejecute su `install-windows.ps1` en
  ese equipo en lugar de actualizarlo desde la consola.
- Un agente solo admite el reinicio desde la consola después de actualizarlo. Haga el primer
  reinicio remoto en un servidor al que pueda acceder.
- **Limitación conocida:** dos auditorías activas que escriben en la misma carpeta pierden eventos,
  también en versiones anteriores. Use una carpeta por auditoría y por instancia de SQL Server.
- **Limitación conocida:** después de una interrupción larga, ponerse al día tarda más y usa más
  CPU del SQL Server que antes (en nuestra prueba, cerca del doble de tiempo y 2,6 veces la CPU).
  En el uso normal no cambia.
- **Limitación conocida:** una base de datos o una tabla cuyo nombre tiene un carácter no válido
  puede dejar la lista de bases de datos sin actualizar.

### Novedades

- **Alertas recomendadas:** en Alarmas hay 17 alertas ya preparadas para situaciones comunes, como
  intentos fallidos repetidos, cambios de permisos o borrado de tablas. Puede ver una vista previa
  antes de activarlas; ninguna se activa sola. Si un servidor envía el número de filas, aparece
  además una para lecturas o cambios masivos.
- Nuevas condiciones de alerta: **éxito después de varios fallos**, **fuera de horario** y
  **equipo nuevo** (una cuenta que entra desde un equipo donde no se la había visto).
- En Ajustes puede elegir la **zona horaria de la plataforma**, que se usa para mostrar las horas en
  la web, el escritorio y las notificaciones.
- Desde la consola puede **reiniciar un agente** y **leer las bases ahora**, sin entrar al servidor.
  El agente debe estar conectado y, para reiniciarse, funcionar como servicio.
- **Ver novedades** muestra los cambios de cada versión nueva antes de actualizar y los de la versión
  instalada.
- La consola del agente se abre con `sqlaudit-agent console` desde cualquier terminal, como
  administrador. En Windows, `sqlaudit-tui` también. En un agente de Linux ya instalado, el comando
  no se agrega al actualizarlo desde la consola: descargue el paquete nuevo y ejecute en él
  `sudo ./agent-bin command install`.
- Se auditan los cambios de contraseña y los desbloqueos de los inicios de sesión de SQL Server,
  nunca la contraseña. Requiere el script indicado en Antes de actualizar.

### Mejoras

- Se muestran todas las bases de datos de cada servidor, con su estado y, si no se pudieron leer,
  qué hacer.
- Los días del panel empiezan a la medianoche de la zona horaria de la plataforma.
- En las alertas con las nuevas condiciones, lo que ya pertenece a un incidente resuelto no vuelve a
  contar: hacen falta hechos nuevos para abrir otro. Las demás alertas se comportan como antes.

### Correcciones

- **Sentencia completa** podía unir accesos distintos como si fueran una sola sentencia. No se fíe de
  lo que mostraban las versiones anteriores en ese apartado.
- El detalle de un evento ya no muestra ceros en filas y duración cuando SQL Server no informa esos
  datos.
- El `install-windows.ps1` generado creaba un servicio que no podía arrancar.
- Antes de salir para reiniciarse o actualizarse, el agente comprueba que su servicio volverá a
  arrancarlo; si no, sigue en marcha e indica el motivo.
- La consulta de fuerza bruta de Informes ya no cuenta los cierres de sesión.
- El agente perdía eventos cuando se habían acumulado más de 1.000, por ejemplo después de estar
  apagado o durante un pico de actividad. Ahora los entrega todos. **Actualizar no recupera** los
  eventos que las versiones anteriores se saltaron: conserve los archivos `.sqlaudit`.
- Una sentencia larga con un emoji justo en el punto donde se corta podía detener la auditoría de
  una instancia.
- Una sentencia larga ahora se muestra con su texto exacto, y la web avisa cuando falta una parte o
  puede faltar el final.
- Un problema nuevo de salud de la auditoría se notifica aunque el agente ya estuviera en estado
  crítico.

## [0.1.42] - 2026-12-23

### Antes de actualizar

- Haga una copia de seguridad.
- El primer arranque puede tardar más mientras se construye un índice de la base de datos. **No lo interrumpa.**
- Actualice primero el servidor y después la consola de escritorio.

### Novedades

- Buscador en los registros de los agentes, en la web y en el escritorio, con las coincidencias resaltadas.
- Los informes aceptan los periodos Hoy, 7 días y 30 días calculados en hora local (Tegucigalpa por defecto), y puede cambiar la zona horaria.

### Mejoras

- El PDF de los informes está en español, pensado para gerencia, con fechas en hora local.
- Los informes en la web usan una sola zona horaria en pantalla, en las fechas personalizadas y en las gráficas.
- La consola de escritorio se iguala a la web en Informes: mismos periodos, filtro y páginas en Decisiones, y exportación de Tendencias igual a lo que se ve.
- Se avisa cuando una lista de resultados está recortada y las listas principales se identifican como «Top 10».
- El informe de un usuario es mucho más rápido cuando hay muchos eventos.

### Correcciones

- Un acceso correcto ya no se vuelve a contar junto a los mismos intentos fallidos anteriores en la consulta de fuerza bruta.
- Los archivos CSV ya no pueden ejecutar fórmulas al abrirlos en una hoja de cálculo.
- En el escritorio se ven bien los campos de Informes, los motivos de riesgo salen en español y cada consulta muestra su número de resultados.
- El instalador ya no da por fallido un primer arranque largo: espera mientras el servicio siga en marcha e informa del avance.

## [0.1.41] - 2026-12-23

### Correcciones

- En la web ya no se pierden las descargas de informes que tardan en generarse.
- Al exportar se confirma el nombre del archivo y, si el botón está desactivado, se explica por qué.

## [0.1.40] - 2026-12-23

### Mejoras

- El PDF de los informes es más fácil de leer: columnas alineadas, tablas claras y muchas menos páginas.
- En el informe de usuario hay un campo **Usuario** visible, con ejemplo y ayuda para usar comodines, en la web y en el escritorio.

## [0.1.39] - 2026-12-23

### Novedades

- Nueva sección **Informes** en la web y en el escritorio.
- Actividad por usuario o por instancia, con gráficas por día y por hora y comparación con el periodo anterior.
- Consultas de riesgo preparadas: intentos fallidos seguidos de un acceso correcto, cambios de permisos fuera de horario, cambios de estructura por quien no es DBA, primer acceso a tablas sensibles y uso de `xp_cmdshell`.
- Puede guardar decisiones sobre lo revisado: revisado, justificado o requiere acción, con un comentario.
- Exportación de los informes a CSV y PDF.
