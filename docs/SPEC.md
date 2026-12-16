# Especificación funcional — flight_vis (es-CL)

Documento normativo en español de Chile. Los textos de interfaz usan tú.

Cada requisito tiene un identificador estable `R-<área>-<nnn>`.

## Inicio y biblioteca de cuenta (mapa primero)

### R-HOME-001 — Destino tras autenticación de cuenta

Tras iniciar sesión con cuenta (contraseña, enlace mágico o flujo equivalente), el destino post-auth se resuelve con `next` (`auth::account_login_landing_path`, `magic_web`/`form.next`). Si `next` normaliza a `/`, el sistema debe enviar al piloto a `/home.html` (mapa, modos Live y Biblioteca, estados vacíos). Si el cliente envía un `next` explícito y válido (por ejemplo `/vuelo-5` o `/club-screen.html`), ese destino prevalece y no se sustituye por `/home.html`.

### R-HOME-002 — Vuelo demo en biblioteca

El **Vuelo demo** es un vuelo de biblioteca por cuenta, equivalente a un GPX importado (renombrar, compartir y eliminar como cualquier otro vuelo), con las reglas de semilla y marcador de **R-BIB-DEMO-001** (una sola inserción por cuenta; si el usuario lo elimina, no se vuelve a semillar). No debe existir un slug global en disco `vuelo-5` ni un fallback de GPX embebido en el globo sin slug.

### R-GLOBE-001 — Globo sin vuelo cargado

En `GET /` (o vista globo sin slug de vuelo), cuando no hay vuelo seleccionado, el sistema debe mostrar el estado vacío o de vuelo inexistente; no debe cargar automáticamente el GPX de demostración global.

### R-BIB-DEMO-001 — Semilla del vuelo demo por cuenta

El backend debe crear el **Vuelo demo** de cada cuenta copiando un GPX sintético embebido en el binario del servidor en tiempo de compilación (`include_bytes!` desde `public/samples/vuelo5.gpx` en el repositorio). En producción no debe depender de rutas en disco bajo `server-rs/` ni `public/` en el contenedor de ejecución.

- La clave de idempotencia en `flight_gpx_imports` es `client_uuid = vuelo-demo-library-v1`.
- La columna `accounts.demo_seeded_at` se establece **solo** después de un import GPX exitoso. Si la semilla falla, el marcador permanece `NULL` y el siguiente arranque del API debe reintentar el backfill.
- Eliminar el vuelo demo de la biblioteca del usuario **no** borra `demo_seeded_at`; el sistema no vuelve a insertar el demo automáticamente.
- En alta de cuenta y en `backfill_account_demos` tras migraciones, los fallos por cuenta se registran en stderr (`eprintln!`) y no deben impedir semillar las demás cuentas pendientes.