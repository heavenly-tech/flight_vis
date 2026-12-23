# Especificación funcional — flight_vis (es-CL)

Documento normativo en español de Chile. Los textos de interfaz usan tú. Cada requisito tiene un identificador estable `R-<área>-<nnn>`. El detalle operable vive en tests y checks; el mapa está en `docs/ARCHITECTURE.md`.

## R-HOME-001 — Destino tras autenticación de cuenta

`next` normalizado a `/` → `/home.html`. Un `next` explícito y válido prevalece.

## R-HOME-002 — Vuelo demo en biblioteca

**Vuelo demo** es un vuelo de biblioteca por cuenta (no un slug global en disco `vuelo-5`).

## R-GLOBE-001 — Globo sin vuelo cargado

Sin vuelo seleccionado, no cargar automáticamente un GPX de demostración global.

## R-BIB-DEMO-001 — Semilla del vuelo demo por cuenta

GPX sintético embebido en el binario; idempotencia `client_uuid = vuelo-demo-library-v1`; `demo_seeded_at` solo tras import exitoso; borrar el vuelo no re-siembra.
