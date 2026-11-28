# /improve — rama `feat/epic-order` (diff contra `main`)

- **Revisor:** Fable (arnés fable), skill /improve (Beck, Fowler, Acton, Nygard)
- **Fecha:** 2026-11-28
- **Alcance:** código de producción del diff (`src/` sin módulos de test)
- **Verificación previa:** `cargo clippy --all-targets -- -D warnings` limpio; `cargo test` en verde (exit 0), sin red.

Contexto aplicado: CLI para un solo usuario, decenas de llamadas/día, proyectos de cientos de issues; lente de
honestidad semántica (`docs/plans/semantic-honesty-prd.md`); filtro coste/beneficio para dev solo.

**Valoración general.** El diseño del núcleo es muy bueno: `order.rs` separa un planificador puro con invariantes
por construcción (`SortOrder` finito, `Rank` ≥ 1, `ProjectOrder` solo ordenado y sin repetidos, `PositionReport`
solo tras releer) y las propiedades PBT (permutación, contigüidad, idempotencia, round-trip, composición,
exactitud del check) son exactamente las que tocan. Los tipos de M1–M10 hacen irrepresentables los errores del
26-27-nov. Los hallazgos de abajo son casi todos de los bordes: una query que no pide un campo que el código lee
(y un doble de test que lo tapa), y el tratamiento de fallos *después* de una escritura correcta.

---

## Hallazgos

### 1. [Nygard/corrección] BLOQUEANTE — `IssueByIdentifier` no pide `project { id }`, pero `relate` y `epic add` lo leen

- **Fichero:** `src/queries.rs:333-335`; consumidores: `src/commands/relate.rs:68`, `src/commands/epic.rs:416-421`.
- **Problema:** la query selecciona `project { name }` sin `id`. GraphQL devuelve exactamente la selección, así
  que en producción `issue["project"]["id"]` es siempre ausente. Dos consecuencias:
  1. **`relate`**: `same_project` (relate.rs:68) nunca casa → el aviso de orden tras crear un bloqueo (la red de
     seguridad de T06 para el escenario exacto del 26-27-nov: relaciones creadas segundos después de los issues)
     **no se emite jamás** en producción.
  2. **`epic add`**: `current_project_id` (epic.rs:416) nunca es igual al proyecto → un issue **ya asignado**
     nunca se salta: se re-muta, se cuenta en «assigned N issues» (cuenta falsa) y, sin posición explícita, entra
     en `to_place` y **se mueve al final**. Es decir, `lql epic add E KC-1` sobre un issue ya en E reordena el
     epic en silencio con exit 0 — justo la clase de bug que este PRD existe para matar, y la rama «Already
     assigned» es código muerto en producción.
- **Por qué los tests no lo ven:** `prune_to_selection` de `FakeLinear` (src/fake_linear.rs:518-541) poda por
  **nombre plano**, no por ruta: como `id` aparece en otra parte de la query (el `id` del issue, el de labels),
  el fake conserva también `project.id`. El doble es más generoso que Linear y valida un contrato que la API real
  no cumple.
- **Propuesta (FIX, dos partes):**
  1. Añadir `id` al bloque `project` de `ISSUE_BY_IDENTIFIER` (una línea). Con eso reviven el aviso de `relate`,
     el skip de `epic add` y se habilita el hallazgo 3.
  2. Para que no vuelva a colar: hacer la poda del fake consciente de rutas (podar `project` con la selección
     *anidada* de `project`, no con el set global). Es el único punto donde el fake miente hoy; si se considera
     caro, como mínimo un test que afirme que la respuesta fake de `ISSUE_BY_IDENTIFIER` **no** contiene
     `project.id` mientras la query no lo pida — ese test habría fallado hoy.

### 2. [Nygard] IMPORTANTE — comprobaciones consultivas post-escritura convierten un fallo transitorio en fallo del comando

- **Ficheros:** `src/commands/epic.rs:346` (`run_add`), `src/commands/update.rs:18` (`run`),
  `src/commands/relate.rs:77` (`read_order(...)?` dentro del camino del warning).
- **Problema:** los avisos de orden son consultivos (la mutación ya se aplicó con éxito), pero los tres sitios
  propagan con `?`. Si Linear da un 500/timeout en esa relectura, el comando termina con exit ≠ 0 y un error
  genérico **después de haber escrito bien**: un *wrong-failure*. El consumidor es un agente: reintentará, y el
  reintento de `relate` crea una relación duplicada y el de `update` repite la mutación (y con `--project`
  recoloca otra vez).
- **Propuesta (FIX):** en los tres sitios, degradar el fallo de la comprobación a warning:
  `match order_warnings(...) { Ok(ws) => ..., Err(e) => print_warning(&format!("could not check order: {e}"), ...) }`.
  La escritura confirmada manda; la comprobación es best-effort y lo dice.

### 3. [Fowler/honestidad] IMPORTANTE — `update --project P` con el issue ya en P: la salida dice «unchanged» y el issue se mueve

- **Fichero:** `src/commands/update.rs` (`update_output`, bloque `placement`).
- **Problema:** a diferencia de `epic add` (que distingue `updated` de `skipped`), `update_output` llama a
  `place_existing(..., Target::Last)` siempre que hay `--project`, sin comparar con el proyecto actual. Si el
  issue ya estaba en P (reintento, o `--project` usado como contexto junto a otro flag), el diff del servidor
  da `NoOp`/sin cambio de proyecto — y aun así el issue se recoloca al final. Salida: «✓ KC-1 unchanged…» o
  «updated: title» seguido de una línea de posición nueva. Efecto real contradiciendo el texto, y D2 habla de
  colocar al *meter* un issue en un proyecto, no en cada mención del proyecto.
- **Propuesta (FIX, depende del hallazgo 1):** con `project { id }` disponible en el issue leído, saltar
  `place_existing` cuando `proyecto_actual == destino` y no haya flag de posición explícito; informar la posición
  actual si se quiere (`ReadBack` no es necesario: basta omitir la línea). Con flag explícito, mover, como ahora.

### 4. [Nygard] IMPORTANTE — escrituras parciales cuyo error no dice qué quedó aplicado

- **Ficheros:** `src/order.rs:682-705` (`execute`), `src/order.rs:732-753` (`create_at`),
  `src/commands/epic.rs:530-536` (`update_output`: initiative + project).
- **Problema:** tres caminos de lote/doble escritura donde un fallo a mitad deja estado intermedio y el error no
  lo cuenta:
  - `execute`: con un bloque de k mutaciones, si falla la i-ésima el error es solo «Linear rejected the new
    position of X» — no dice que i−1 ya se aplicaron ni cómo verlo.
  - `create_at`: si la relectura (o el movimiento correctivo) falla tras un `issueCreate` correcto, el comando
    termina en error **sin mencionar que el issue existe**; el reintento del agente crea un duplicado (la
    detección de duplicados es solo un warning).
  - `epic update --status`: initiative actualizada y `projectUpdate` falla → epic Completed con proyecto Started,
    y el error solo nombra la mitad fallida.
- **Propuesta:**
  - FIX (barato, solo mensajes): en `execute`, incluir el progreso: «… ({applied}/{total} moves already applied;
    run lql epic view <EPIC> / epic check)». En `epic update`, anteponer «initiative updated, but …» al error del
    proyecto.
  - ISSUE (decisión del dueño): en `create_at`, si la relectura falla tras crear, imprimir el issue creado con un
    warning «created as KC-n; position unverified: {e}» en vez de devolver Err. Cambia la forma del retorno
    (`Placement::Unverified` o similar); es el único de los tres que toca tipos.

### 5. [honestidad] IMPORTANTE — `--canceled-since` machaca un `--state` explícito en silencio

- **Fichero:** `src/commands/list.rs:172-179` (`apply_canceled_since`), llamado tras aplicar los demás filtros.
- **Problema:** `filter["state"] = {"type": {"in": ["canceled"]}}` sobrescribe incondicionalmente. Reemplazar el
  default está bien (y está documentado), pero `lql list --state started --canceled-since 2026-11-01` descarta la
  intención explícita del usuario sin error ni aviso: el *silent drop* que la misión del proyecto prohíbe.
- **Propuesta (FIX):** si `opts.state.is_some()` y hay `--canceled-since`, error accionable
  («--canceled-since already filters by state canceled; drop --state»). Una comprobación en `run` antes de
  aplicar el filtro.

### 6. [Acton] MENOR — peticiones repetidas en `epic add` y `update --project`

- **Ficheros:** `src/commands/epic.rs:341-351` (`run_add`), `src/commands/update.rs:7-24` (`run`).
- **Problema:** `run_add` vuelve a pedir el epic que `add_output` acaba de resolver, y `order_warnings` relee el
  orden que `place_existing` acaba de releer; `update --project` hace dos `LinearMeta::fetch` (uno en
  `update_output`, otro en `run`) y acaba en ~8-9 peticiones por invocación. A decenas de llamadas/día no duele
  (~200 ms por petición), pero son 3-4 peticiones gratis.
- **Propuesta (ISSUE, opcional):** devolver desde `add_output`/`update_output` lo ya resuelto (ProjectRef y, si
  se quiere, el `ReadBack`) y pasarlo a `order_warnings` con una variante que acepte un orden ya leído. Solo si
  se toca esa zona por otra razón; no paga una reestructuración propia.

### 7. [Beck] MENOR — duplicación del cálculo de huecos entre `plan` y `plan_new`

- **Fichero:** `src/order.rs:516-534` y `src/order.rs:559-572`.
- **Problema:** la resolución de `insert_at` + vecinos `lo`/`hi` + los cuatro casos (extremos con STEP, punto
  medio con comprobación de `NoRoom`) está dos veces, con la única diferencia de k valores frente a uno.
- **Propuesta (FIX pequeño):** extraer `fn gap_values(lo: Option<&Placed>, hi: Option<&Placed>, k: usize) ->
  Result<Vec<f64>, PlanError>` y que `plan_new` sea el caso `k = 1`. Mantiene los tests tal cual.

### 8. [honestidad] MENOR — `lql history` trunca en 100 entradas sin decirlo

- **Fichero:** `src/queries.rs:182` (`history(first: 100)` sin `pageInfo`), `src/commands/history.rs`.
- **Problema:** un issue con más de 100 eventos pierde los más antiguos en silencio («ningún dato descartado en
  silencio»).
- **Propuesta (FIX):** añadir `pageInfo { hasNextPage }` a la query y, si es `true`, una última línea
  «… older entries not shown (Linear returned the first 100)». No hace falta paginar.

### 9. [honestidad] MENOR — el comando de arreglo imprime el placeholder literal `<EPIC>` aun cuando el epic se conoce

- **Ficheros:** `src/commands/epic.rs:106` (`order_warnings`), `src/commands/relate.rs:84`.
- **Problema:** `v.fix().command("<EPIC>")` obliga al agente a sustituir a mano. En `epic add` el llamante tiene
  `opts.epic_id`; en `relate`/`update` es legítimo no conocerlo (solo se conoce el proyecto), pero ahí el
  `<EPIC>` ni siquiera dice cómo encontrarlo.
- **Propuesta (FIX parcial):** añadir parámetro `epic_ref: Option<&str>` a `order_warnings`; `run_add` pasa el
  real, los demás producen «…move <EPIC> (see lql epic list)». Coste mínimo.

### 10. [Beck] MENOR — restos cosméticos del borrado de `normalize_sort`

- **Fichero:** `src/cli.rs` (≈1078-1080 y ≈1434-1436): comentarios «ERR-13…» huérfanos seguidos de líneas en
  blanco donde vivían los tests eliminados.
- **Propuesta (FIX trivial):** borrar los dos restos.

---

## Lo que se revisó y está bien (sin hallazgo)

- **Acton:** presupuesto de peticiones correcto en los caminos calientes: `epic view` = 1 + ⌈n/250⌉;
  `--relations` añade ⌈n/100⌉ + solo los follow-ups truncados; `epic move` = lectura + k mutaciones + relectura.
  El dedup O(n²) de `check_order` y el límite n²+1 de `repair` son irrelevantes a cientos de issues. La query de
  relaciones en raíz (no anidada bajo `projects`) reproduce la medición del PRD y el fake castiga la forma
  anidada (`too_complex`).
- **Nygard:** paginación con cursor defensivo («another page without a cursor»), reqwest blocking con su timeout
  por defecto (30 s) también en `put_bytes`, log de `raw` nunca fatal, rollback de `epic create` con mensaje
  explícito cuando el propio rollback falla.
- **Fowler/tipos:** la frontera argv→`IssueKey`/`Target`, mutaciones→`IssueUuid`, y la confirmación solo desde
  `ReadBack` cumplen M1–M5 de verdad (constructores privados, no convención). `RelationKind` cerrado que falla
  ruidoso. El parser de `raw` no conserva literales (con PBT que lo prueba).

## Veredicto

**incorrecto** — por el hallazgo 1: dos entregables de la rama (aviso de orden en `relate`, skip de
`epic add` sobre issues ya asignados) no funcionan contra la API real, y el segundo reintroduce en producción el
reordenamiento silencioso que el PRD venía a eliminar, con exit 0. El arreglo es una línea en la query (más el
ajuste de fidelidad del fake); con los hallazgos 1-5 aplicados, el resto de la rama está en muy buena forma y el
veredicto pasaría a correcto-con-hallazgos.


---
**Revisor:** arnés `fable` · modelo `claude-fable-5` · inicio 2026-11-28T09:46:18+01:00 · 462 s trabajando · aceptado por `review`
