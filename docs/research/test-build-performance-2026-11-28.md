# Rendimiento de tests y build — medición independiente (T10)

- Fecha: 2026-11-28
- Revisor: Fable (arnés fable), /improve centrado en rendimiento de build y tests
- Rama: `feat/epic-order` (worktree `lql-epic-order`), commit `9925d7d`
- Regla aplicada: medir antes de opinar. Todas las cifras de este informe son
  mediciones propias de hoy; las del implementador (scratchpad `measure.txt`)
  se repitieron y se comparan al final.

## Máquina y condiciones

| Dato         | Valor                                                                                 |
| ------------ | ------------------------------------------------------------------------------------- |
| CPU          | Apple M3 (MacBook Air, sin ventilador), 8 núcleos: 4 rendimiento + 4 eficiencia       |
| Alimentación | Corriente (AC), batería 100 %, **modo bajo consumo desactivado**                      |
| Toolchain    | rustc 1.93.1, cargo 1.93.1                                                            |
| sccache      | 0.19.0, wrapper global en `~/.cargo/config.toml` con `incremental = false` (ADR 0002) |
| Perfiles     | `dev`/`test` con `debug = "line-tables-only"` (ADR 0001)                              |

Al ir con corriente y sin bajo consumo, no hizo falta el envoltorio
`full-power.sh`; las medidas son a potencia plena.

## Medidas

Todas con `/usr/bin/time -p` (tiempo `real`). «Caché caliente» = sccache con
los artefactos de esta rama ya cacheados (99 % de aciertos verificado con
`--show-stats`). El escenario «sin sccache» se midió en un
`CARGO_TARGET_DIR` aparte en `/tmp` para no contaminar el `target/` del repo.

### Build en frío

| Escenario                                                        | real   | user   |
| ---------------------------------------------------------------- | -----: | -----: |
| `cargo clean` + `cargo build` (sccache caliente)                 | 5,8 s  | 8,4 s  |
| … + `cargo test --no-run` a continuación                         | +4,0 s | +8,5 s |
| `cargo clean` + `cargo test --no-run` directo (sccache caliente) | 7,5 s  | 16,9 s |
| `cargo clean` + `cargo test --no-run` **sin sccache**            | 14,5 s | 67,7 s |

De cero a «todos los tests compilados» hay 7,5 s con caché y 14,5 s sin ella:
sccache sigue dando ~1,9× en el caso frío, que es el caso dominante del agente
(worktrees nuevos, cambios de rama). El `user` de 67,7 s sobre 14,5 s de pared
muestra que la compilación fría ya explota los 8 núcleos (~4,7× de CPU).

### Bucle incremental (el día a día)

| Escenario                                                                         | real       |
| --------------------------------------------------------------------------------- | ---------: |
| `touch` en `src/` → `cargo build`                                                 | 0,43 s     |
| `touch` en `src/` → `cargo test --no-run`                                         | 2,95 s     |
| `touch` en `tests/meta_tests.rs` → `cargo test --no-run`                          | 0,25 s     |
| **Edición real** en `src/` (miss de sccache) → `cargo test --no-run`              | 3,1 s      |
| Edición real en `src/`, **sin sccache y con incremental** → `cargo test --no-run` | 1,8 s      |
| Edición en `src/` → `cargo test` completo (compilar + enlazar + correr todo)      | 4,6 s      |
| Edición en `src/` → `cargo test --lib` (solo unitarios)                           | 3,1 s      |
| `cargo test` con todo al día (nada que compilar)                                  | 0,66–1,7 s |

### Ejecución de los tests (todo ya compilado)

401 tests en 7 binarios + doctests. Tiempo de ejecución real sumado: **0,46 s**.

| Binario                                           | Tests               | real    |
| ------------------------------------------------- | ------------------: | ------: |
| `lql` (unitarios de la librería)                  | 376                 | 0,37 s  |
| `state_resolution_props`                          | 2                   | 0,01 s  |
| `meta_tests`                                      | 7                   | <0,01 s |
| `contract_tests`                                  | 16                  | <0,01 s |
| `fixture_tests`                                   | 0 (+14 ignored)     | <0,01 s |
| `integration_tests`                               | 0 (+1 ignored, red) | <0,01 s |
| `lql` (binario `main`, vacío por diseño ADR 0001) | 0                   | <0,01 s |

Paralelismo de ejecución: el binario de la librería tarda 0,38 s con los hilos
por defecto (8) y 0,81 s con `--test-threads=1` — el paralelismo ya se
aprovecha y aporta ~2×, aunque en términos absolutos da igual. Los binarios se
lanzan en serie, pero 6 de los 7 tardan ≤0,01 s, así que no hay nada que
paralelizar ahí.

Proptests medidos uno a uno con `--exact` (los 14 más lentos): el peor es
`fake_linear::tests::prop_fake_is_a_model` con **0,29 s**; el segundo, 0,05 s;
el resto, ≤0,03 s. Ningún test individual es un problema.

### Verificación del bug de stdin (commit `5266114`)

| Escenario                                                             | real   |
| --------------------------------------------------------------------- | -----: |
| stdin cerrado: `cargo test < /dev/null`                               | 0,66 s |
| tubería abierta (no TTY): `cargo test` recibiendo stdin de `sleep 30` | 0,67 s |

**Sin bloqueo.** Antes del fix, `epic_update_requires_at_least_one_flag` se
quedaba leyendo stdin para siempre con una tubería abierta — en entornos no
interactivos (agentes, CI local) eso se percibía como «cargo test lentísimo»
cuando en realidad era un cuelgue. Era la causa real de la sorpresa del dueño,
y está corregida y verificada.

### ¿Dónde se va el tiempo del bucle de edición?

Tras editar un fichero de `src/`, el suelo es ~3 s. Desglose medido:

- Compilar el crate `lql` tras un `touch` (aciertos de caché en todo):
  `cargo build` = 0,43 s. La compilación en sí es barata.
- `cargo test --no-run` con los mismos aciertos = 2,95 s. La diferencia
  (~2,5 s) es **enlazar y firmar** los binarios de test. Y no es «porque son
  7»: `cargo test --lib` (un solo binario) cuesta 3,1 s, prácticamente lo
  mismo. Los enlaces van en paralelo y el muro es el binario de test de la
  librería, que arrastra todo el grafo (clap, reqwest, serde, proptest) —
  exactamente lo que ya diagnosticó el ADR 0001 (ld64 + firma ad-hoc +
  debuginfo en macOS).
- Quitar el debuginfo del todo (`CARGO_PROFILE_TEST_DEBUG=0`, probado por
  variable de entorno, sin tocar `Cargo.toml`): 2,86 s frente a 2,95 s —
  **~0,1 s, dentro del ruido**. `line-tables-only` ya está en el suelo; no hay
  nada que rascar debilitando el debuginfo.
- El `lld` ya se midió en el ADR 0001 (~3 %, ruido) y sigue sin tener sentido.

### Contraste con las medidas del implementador

Repetidas, no asumidas. Coinciden en el patrón y en casi todas las cifras:
incremental `touch src` → `--no-run` (2,95 s aquí, 2,80 s allí), `cargo test`
todo al día (1,7 s / 1,8 s), binario lib (0,37 s / 0,39 s), hilos (0,38/0,81 s
frente a 0,35/0,80 s), y la lista de proptests lentos es la misma con el mismo
líder (0,29 s / 0,30 s). Dos discrepancias menores, ambas explicables: su
`cargo build` limpio dio 11,6 s frente a mis 5,8 s (su caché estaba más fría;
mi pasada tuvo 99 % de aciertos) y su lista tenía 9 binarios frente a mis 7
(restos de compilaciones anteriores en su `target/`; un `cargo clean` los
elimina y `cargo test` solo ejecuta 7).

## Causas de la percepción de lentitud

1. **El cuelgue de stdin** (ya corregido en `5266114`): un test bloqueado para
   siempre no es lentitud, es un deadlock, pero desde fuera parecía «cargo
   test tarda minutos». Verificado hoy: 0,67 s con tubería abierta.
2. **El muro de enlace de macOS** (~2,5 s fijos por cada edición de `src/`):
   conocido, diagnosticado y mitigado en los ADR 0001/0002. Está en el suelo
   práctico para este grafo de dependencias; las palancas restantes (lld,
   debug=0) están medidas y no pagan.
3. No hay tests lentos, ni proptests desbocados, ni red en los tests, ni
   serialización evitable.

## Recomendaciones

### (a) Aplicables sin debilitar ningún test

Ninguna obligatoria: la batería ya es rápida. Tres apuntes de bajo coste,
todos con la medida delante:

1. **Mantener sccache global tal cual** (reafirma ADR 0002): 7,5 s frente a
   14,5 s en el caso frío (~1,9×), que es el caso dominante del agente. El
   peaje en el bucle de edición existe y está medido: +1,2 s por iteración
   (3,1 s frente a 1,8 s con incremental). Para una sesión larga de edición a
   mano, el escape ya documentado
   (`RUSTC_WRAPPER= CARGO_INCREMENTAL=1 cargo test`) recupera ese 1,2 s/ciclo;
   no hace falta cambiar nada.
2. **Durante la iteración, `cargo test --lib <filtro>`** (ya en ADR 0001):
   ahorra ~1,4 s por ciclo frente al `cargo test` completo (3,1 s frente a
   4,6 s). El ahorro es modesto porque el enlace del binario grande domina
   igual; el `cargo test` completo queda para antes de commitear.
3. **Nit documental** (no lo aplico, por mandato): el comentario del `justfile`
   dice «270 tests» y hoy son 401. Sin efecto en rendimiento.

No recomiendo consolidar los ficheros de `tests/` en un solo crate: la medida
lo descarta (los enlaces van en paralelo y el muro es el binario de la
librería; `--lib` con un solo binario cuesta lo mismo que `--no-run` con 7).
Tampoco `cargo nextest`: la fase de ejecución completa es 0,46 s; no hay nada
que ganar.

### (b) Que debilitan o cambian cobertura (decisión del dueño)

**Ninguna merece la pena** — las medí para descartarlas, no para proponerlas:

- Quitar debuginfo (`debug = 0` en el perfil `test`): ahorro medido ~0,1 s
  (ruido) a cambio de perder `file:line` en los panics. No.
- Recortar casos de proptest: el proptest más caro cuesta 0,29 s y toda la
  suite de proptests junta menos de 1 s. No.

## Veredicto: correcto

La batería ya es rápida: 0,46 s de ejecución pura, 4,6 s el ciclo completo
editar→compilar→correr todo, 7,5 s de cero a tests compilados con caché. La
lentitud que sorprendió al dueño era el cuelgue de stdin, que está corregido y
verificado hoy con la tubería abierta (0,67 s). Lo que queda de coste fijo
(~2,5 s de enlace+firma en macOS por edición de `src/`) está en el suelo
práctico: las palancas restantes se midieron y no pagan.


---
**Revisor:** arnés `fable` · modelo `claude-fable-5` · inicio 2026-11-28T10:01:32+01:00 · 440 s trabajando · aceptado por `review`
