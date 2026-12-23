# Novedades de SQL Audit

Cambios que notan quienes usan el producto, versión por versión. Cada versión
agrupa sus puntos en Novedades, Mejoras, Correcciones y Antes de actualizar.

## [Sin publicar]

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
