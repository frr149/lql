# PRD — Orden de los epics y huecos que obligan a usar `lql raw`

- **Issue:** pendiente de abrir en GitHub
- **Rama propuesta:** `feat/epic-order`
- **Estado:** implementado en la rama `feat/epic-order` (T00–T10). Ver «Notas de implementación» al final.
- **Fecha:** 2026-11-28 (lql 1.8.0)

## Contexto

lql es un CLI cuyo consumidor principal es un agente LLM. Su invariante para esa superficie es la
**honestidad semántica** (`docs/plans/semantic-honesty-prd.md`): toda intención explícita produce un efecto
observable o un error tipado, y un `exit 0` describe el efecto real. Cada uso de `lql raw` es un síntoma: o el
agente no conoce el subcomando, o falta una función.

Este PRD sale de leer **todas** las sesiones de Claude Code guardadas en la máquina de desarrollo
(`~/.claude/projects/*/*.jsonl`, incluidas las de subagentes) y del código de lql 1.8.0. Hay dos problemas:

- **a) Huecos que acaban en `raw`.** 26 llamadas con GraphQL a mano, en 6 sesiones de 5 proyectos, entre el 4 y el
  28-nov-2026 (más 4 que solo leían `lql raw --help`).
- **b) Un epic desordenado sin que nadie lo notara.** Dos veces (26 y 27-nov) se pidió crear tareas «al final del
  epic»; lql las dejó **arriba**, el agente dijo «están al final», y nada en la salida de lql permitía ver lo
  contrario. Se descubrió al consultar `sortOrder` con `raw`.

Los dos problemas tienen la misma raíz: **lql no conoce el orden manual de Linear** (`Issue.sortOrder`). No lo
lee, no lo escribe y no lo muestra.

## Evidencia

### a) Usos de `lql raw`, por necesidad

Una llamada puede cubrir varias necesidades; se cuenta en cada una.

| Necesidad                                                                                 | Llamadas                               | Sesiones | ¿Lo cubre lql 1.8.0?                                                                                                               |
| ----------------------------------------------------------------------------------------- | -------------------------------------- | -------- | ---------------------------------------------------------------------------------------------------------------------------------- |
| Ver los issues de un epic **en su orden** (`sortOrder`)                                   | 9 (3 fallaron con «Query too complex») | 2        | No: `epic view` ordena por `updatedAt`; `list --sort` no tiene orden manual                                                        |
| Ver relaciones, sobre todo las **inversas** (bloqueado por, relacionado desde otro issue) | 5 (3 de ellas sobre un epic entero)    | 3        | No: `view` solo muestra `relations`, nunca `inverseRelations`                                                                      |
| Colocar issues en una posición del epic (`issueUpdate { sortOrder }`)                     | 2 (7 mutaciones)                       | 1        | No                                                                                                                                 |
| Leer campos sueltos: UUID, URL, título, descripción, comentarios, fecha                   | 9                                      | 5        | **Sí**: `lql view <ID> --json` ya devuelve `id`, `url`, `title`, `description`, `comments`, `dueDate` (problema de descubrimiento) |
| Estado del epic o de su proyecto (completar, renombrar al sustituirlo)                    | 2                                      | 1        | No (`epic update` no tiene `--status`)                                                                                             |
| Subir un fichero y adjuntarlo a un issue                                                  | 2 (más 1 bloqueada por un hook)        | 1        | No                                                                                                                                 |
| Listar los estados de un team                                                             | 2                                      | 1        | Parcial (los errores de estado listan los válidos)                                                                                 |
| Historial de un issue y filtro por `canceledAt`                                           | 3                                      | 1        | No                                                                                                                                 |
| Relación `duplicate` (necesaria para pasar a «Duplicate»)                                 | 1                                      | 1        | No: `relate` solo admite `blocks`, `blocked-by`, `related`                                                                         |
| Quitar la fecha límite (`dueDate: null`)                                                  | 1 (2 issues)                           | 1        | No                                                                                                                                 |
| Borrar un issue                                                                           | 1                                      | 1        | No (y es deliberado: acción destructiva)                                                                                           |

Las tres primeras filas son el núcleo de este PRD y coinciden con el problema b).

**Por qué falló la consulta de relaciones del epic.** El agente anidó los issues dentro de
`projects { nodes { issues(first: 50) { … relations { … } inverseRelations { … } } } }`. Las conexiones anidadas
sin `first` toman 50 por defecto y se multiplican. Medido el 28-nov sobre el mismo epic (17 issues), solo lectura:

| Forma de la consulta                                                                                         | Resultado           |
| ------------------------------------------------------------------------------------------------------------ | ------------------- |
| `projects { issues(first: 50) { relations { … } } }` (sin `first` en relaciones)                             | «Query too complex» |
| `projects { issues(first: 30) { relations(first: 5) { … } } }`                                               | «Query too complex» |
| `issues(filter: {project: {id: {eq: $p}}}, first: 250) { relations(first: 50) inverseRelations(first: 50) }` | Correcta            |

Es decir: la clave no es trocear por número de issues, sino **consultar `issues` en la raíz filtrando por
proyecto** y acotar todas las conexiones anidadas. `queries.rs` ya documenta el presupuesto de ~10.000 puntos.

### b) Cronología del desorden

Orden decidido por el dueño del epic: KC-214, KC-209, KC-215, KC-210, KC-211, KC-212, KC-213 (fijado a mano con
`raw` el 26-nov).

**26-nov, sesión 1.**
- 16:15. Petición: añadir un bloque de tareas «al epic, al final».
- 16:18. `lql create … --project "<epic>" --json` crea KC-211 y KC-212. La salida JSON no dice nada de proyecto
  ni de posición: `{"id":"KC-211","state":"backlog",…}`.
- 16:18:42. El agente comprueba con `lql epic view <epic> | grep …`. La lista sale por `updatedAt` y muestra a
  KC-209 delante de KC-212, que parece correcto.
- 16:18:53. El agente afirma: «ya está en Linear, al final del epic». **Falso**: los dos quedaron encima de todos.
- 17:20. Petición: crear un issue «como el primer ítem». El agente consulta `sortOrder` con `raw`, ve que «los
  valores actuales ponían arriba del todo las tareas más nuevas» y recoloca 6 issues con 6 mutaciones `raw`.
- 19:02. Coloca KC-215 entre KC-209 y KC-210, otra vez con `raw`.
- No queda ninguna lección registrada (ni memoria ni skill), así que la siguiente sesión no lo sabe.

**27-nov, sesión 2 (otro directorio de trabajo).**
- 16:09. Petición: «crear dos tareas al final del epic».
- 16:18. `lql create … --project "<epic>"` crea KC-216 y KC-217.
- 16:19. El agente dice: «He creado las dos tareas al final del epic».
- 16:43–16:57. Cuatro peticiones más «al final del epic» o «al final del todo» (KC-218 a KC-221). Las cuatro veces
  el agente responde «está al final del epic» o «es la última del epic». Ninguna llamada lo comprueba.
- 17:25. Petición: «pon orden en Linear». El agente ejecuta `epic view` y filtra la lista con `sed`. La lista sale por
  `updatedAt`, no por posición. Para ordenar:
  - renumera la «etapa N» de los títulos (lee cada título con `raw` y lo reescribe);
  - crea KC-222 y KC-223 (que también quedan arriba);
  - mete KC-129 y KC-196 en el proyecto con `update --project`. Conservan su `sortOrder` antiguo y quedan al fondo,
    aunque KC-129 se titula «etapa 0».
- 17:32. `lql update` responde `✓ KC-223 Backlog → Backlog` (×7) a cambios de título, descripción y proyecto: la
  confirmación ni siquiera nombra lo que cambió.

**28-nov.**
- Sesión 3: lista el team con `lql list --team KC --all | grep …` (orden por prioridad). No ve nada raro.
- Sesión 1, retomada: consulta `sortOrder` con `raw` y lo descubre.

**Orden real comprobado el 28-nov** (solo lectura, `sortOrder` ascendente = de arriba abajo):

```
KC-223 KC-222 KC-221 KC-220 KC-219 KC-218 KC-217 KC-216   ← las 8 nuevas, en orden inverso de creación
KC-214 KC-209 KC-215 KC-210 KC-211 KC-212 KC-213          ← el orden decidido, intacto pero debajo
KC-196 KC-129                                             ← metidas con update --project: sortOrder antiguo
```

Hay además **cuatro inversiones objetivas**, detectables sin conocer la intención: KC-218, KC-219 y KC-223 están
*bloqueadas por* KC-209 y, sin embargo, aparecen **encima** de ella; y KC-218 también está encima de KC-212, que
la bloquea (corregido en la implementación: el borrador decía tres). Esas relaciones se crearon con `lql relate`
en la misma sesión, segundos después de crear los issues.

**Regla de Linear observada.** Un issue nuevo recibe un `sortOrder` unas 1.000 unidades por debajo del mínimo del
team: KC-216 −160.930 bajo KC-214 −160.000, y luego −161.838, −162.849… También ocurre con un issue creado sin
proyecto (KC-213). «Nuevo» significa «arriba».

### Por qué nadie se enteró

1. **`create` no confirma la posición.** Ni en texto ni en `--json`. El agente rellenó el hueco con su intención
   («al final») y la presentó como un hecho. Es un *silent wrong-success* (invariante 3): `exit 0`, y el efecto
   real es el contrario del pedido.
2. **`epic view` muestra un orden que no es el del epic** (`orderBy: updatedAt`). Comprobar con lql daba una
   respuesta plausible y falsa, que es peor que no poder comprobar.
3. **`epic view` vuelca primero el cuerpo entero del epic.** En este caso son 190 líneas de investigación. Hubo 4
   llamadas que tuvieron que filtrar con `grep`, `sed` o `tail` para llegar a la lista, y una con `head -60` se
   quedó sin verla.
4. **`list --sort` acepta cualquier valor.** `lql list --sort manual` termina con `exit 0` y ordena por prioridad,
   porque todo valor que no sea `updatedAt` o `createdAt` cae en el orden de cliente por prioridad. Es un
   *silent drop*.
5. **Las relaciones inversas no se ven.** `lql view KC-218` muestra `Relations: related KC-178` y omite que está
   bloqueada por KC-209 y KC-212. La comprobación «el bloqueante va antes» no se podía hacer desde lql.
6. **El orden se codificó en los títulos («etapa N»)**, porque lql no ofrecía otra forma de expresarlo. El modelo
   mental del agente era el título, no la posición.
7. **El arreglo del 26-nov fue manual y no dejó rastro.** Lo que lo evita de verdad es que lo haga lql, que es
   determinista, y no la memoria de un agente.

Las peticiones de las sesiones dicen 6 veces «al final» y 1 vez «el primero». Ninguna pide «arriba» ni acepta el
comportamiento por defecto de Linear.

## Decisiones

- **D1. El orden de un epic es `Issue.sortOrder` de los issues de su proyecto, ascendente.** Es lo que Linear usa
  para el orden manual. Lo confirma el arreglo del 26-nov: tras fijar `sortOrder`, el dueño vio el orden que había
  decidido. La interfaz de Linear agrupa por estado, así que «posición» significa posición dentro del orden
  manual, no dentro del grupo. T01 lo verifica una vez a ojo.
- **D2. Al meter un issue en un proyecto, va al final por defecto (`--last`).** Vale para `create --project` (o
  proyecto del context-map), `epic add` y `update --project`. Se respeta el principio de cero flags obligatorios:
  no se exige posición, se aplica un valor por defecto que coincide con 6 de 7 peticiones reales, y **siempre se
  confirma** dónde quedó. Para el comportamiento de Linear, `--first`. Coste: una consulta paginada más (~200 ms).
- **D3. La confirmación sale de releer, no de lo que se intentó escribir** («output truth»). Tras escribir, lql
  relee el orden del proyecto e imprime la posición real.
- **D4. No se parsean títulos** («etapa N»): es una convención del usuario, no de Linear. La comprobación de orden
  usa solo datos objetivos: un issue no puede estar encima de otro que lo bloquea.
- **D5. Sin bloqueo entre sesiones concurrentes** (YAGNI). Si dos sesiones colocan a la vez en la misma posición,
  la relectura de D3 muestra el resultado real.
- **D6. No se añade `issue delete`** (destructivo; el flujo correcto es Canceled o Duplicate): es el único
  `NonGoal` de M12. Adjuntos, historial, `epic update --status` y estados entran en T08b.

## Modelo de tipos

Criterio: toda regla de este PRD que se pueda expresar en tipos de Rust se expresa en tipos, de forma que el estado
ilegal no compile o no se pueda construir. Las comprobaciones en tiempo de ejecución quedan solo en los **bordes**,
cada una una sola vez: argv (clap), respuesta de Linear (serde) y ficheros (fixtures, registro). Por dentro circulan
tipos ya validados («parse, don't validate»).

**Punto de partida (lql 1.8.0).** Los comandos manejan `serde_json::Value` y devuelven `Result<_, String>`. Los
pocos tipos de dominio que hay son:
- `TeamSource`;
- `NormalizedRelation { api_type: &'static str, invert: bool, display }`;
- `StateInfo { state_type: String }`;
- `LinearMeta`, `TeamInfo` y `ProjectInfo`.

Este PRD **no** reescribe los comandos existentes (YAGNI). Los tipos nuevos entran por los caminos que toca:
orden, relaciones, `update`, `raw` y fixtures. Se reutilizan `LinearMeta`, `TeamInfo` y `find_state_for_mutation`,
y `NormalizedRelation` se sustituye.

Módulo nuevo `src/domain.rs` (o uno por concepto, si crece). En los bloques de abajo, `NonEmpty<T>` es un `Vec`
que no puede estar vacío: un newtype con constructor `NonEmpty::new(Vec<T>) -> Option<Self>`, sin dependencia
nueva.

### M1. Identificadores: clave legible frente a UUID

```rust
pub struct TeamKey(String);                          // ASCII en mayúsculas; solo con FromStr
pub struct IssueKey { team: TeamKey, number: NonZeroU32 }   // "KC-218"; FromStr + clap value_parser
pub struct IssueUuid(String);   // solo lo construye serde al leer una respuesta de Linear
pub struct ProjectId(String);   // ídem
pub struct InitiativeId(String);
pub enum EpicRef { Slug(SlugId), Id(InitiativeId) }  // la URL se parsea a Slug en el borde (normalize_epic_ref)
pub struct IssueRef { key: IssueKey, uuid: IssueUuid }      // resultado de resolver una clave
```

- **Irrepresentable:**
  - mandar `"KC-218"` como `id` de una mutación, o pedir en argv un UUID que el usuario no conoce. Las mutaciones
    reciben `&IssueUuid`, y argv solo produce `IssueKey`;
  - una clave mal formada (`kc218`, `KC-0`) dentro de un comando.
- **Elimina:**
  - las 5 llamadas `raw` que solo buscaban el UUID (pasan a `resolve(&IssueKey) -> IssueRef`);
  - la heurística `looks_like_issue_id` repetida (`middleware.rs` pasa a usar `IssueKey::from_str`).

### M2. Valor y posición en el orden manual

```rust
pub struct SortOrder(f64);       // finito: SortOrder::new(f64) -> Option<Self>; Ord con total_cmp
pub struct Rank(NonZeroUsize);   // posición 1..N; no existe la posición 0
pub struct Slot { rank: Rank, of: NonZeroUsize }      // invariante rank <= of, con constructor privado

pub struct Placed { issue: IssueRef, sort_order: SortOrder, rank: Rank }

/// El orden de un proyecto tal y como lo devuelve Linear. Solo se construye con `ProjectOrder::from_nodes`,
/// que ordena por SortOrder, numera y rechaza claves repetidas.
pub struct ProjectOrder { project: ProjectRef, issues: Vec<Placed> }
impl ProjectOrder {
    pub fn slot_of(&self, key: &IssueKey) -> Option<Slot>;      // None = no está en el proyecto (ausencia real)
    pub fn neighbors(&self, key: &IssueKey) -> Option<Neighbors>;
}

pub enum Neighbors {
    Alone,
    First  { before: IssueKey },
    Last   { after: IssueKey },
    Between { after: IssueKey, before: IssueKey },
}
```

- **Irrepresentable:**
  - un `sortOrder` NaN, que rompería cualquier comparación;
  - una posición 0, o «19 de 18»;
  - una lista de epic sin ordenar o con un issue repetido;
  - los pares `after: Option` / `before: Option` con el caso «ninguno» sin nombre: `Neighbors::Alone` es un caso de
    dominio (V2c).
- **Elimina:**
  - la propiedad *permutation invariance* de T04: el planificador recibe `&ProjectOrder`, ya ordenado. Basta un
    test de `from_nodes`;
  - el test de T01 «ordena por `sortOrder` y no por `updatedAt`» como test de formato: pasa a ser uno solo, de
    `from_nodes`.

### M3. Destino de un movimiento y petición válida

```rust
pub enum Target { First, Last, After(IssueKey), Before(IssueKey) }

/// Bloque a mover: no vacío, sin repetidos y en el orden de los argumentos.
pub struct MoveBlock(NonEmpty<IssueKey>);   // MoveBlock::new(Vec<IssueKey>) -> Result<Self, DuplicateInBlock>

/// Petición coherente: el ancla no forma parte del bloque.
pub struct MoveRequest { block: MoveBlock, target: Target }   // MoveRequest::new(..) -> Result<Self, AnchorIsMoving>
```

En clap, las cuatro opciones forman un `ArgGroup` con `multiple = false`, y el borde produce `Option<Target>`.
- `epic move`: el grupo es `required = true`, así que llega `Target`.
- `create`, `epic add` y `update --project`: el `None` («sin opción») es el default de D2. Se resuelve **una vez**
  en el borde con `target.unwrap_or(Target::Last)` (V2b) y hacia dentro solo circula `Target`.

- **Irrepresentable:**
  - posiciones como strings (`"after:KC-1"`) o como varios `Option` a la vez (`--after` y `--first` juntos);
  - un bloque vacío o con repetidos;
  - un ancla que también se mueve.
- **Elimina:**
  - `test_epic_move_flags_mutually_exclusive`: la exclusión la hace clap. Queda un único test de parseo AX;
  - el error `AnchorIsMoving` dentro del planificador: el planificador ya no puede recibirlo.

### M4. Plan de movimiento: vacío frente a mutaciones

```rust
pub enum MovePlan {
    AlreadyInPlace,                          // idempotencia: cero mutaciones, por construcción
    Moves(NonEmpty<Mutation>),
}
pub struct Mutation { issue: IssueRef, new_sort_order: SortOrder }

pub enum PlanError {
    NotInProject { missing: NonEmpty<IssueKey>, project: ProjectRef },   // apunta a `epic add`
    AnchorNotInProject { anchor: IssueKey, project: ProjectRef },
    NoRoom { after: IssueKey, before: IssueKey },  // el punto medio coincide con un extremo
}

pub fn plan(order: &ProjectOrder, req: &MoveRequest) -> Result<MovePlan, PlanError>;   // pura
```

- **Irrepresentable:**
  - un plan «con cambios» pero sin mutaciones, o una ejecución que lanza peticiones con `AlreadyInPlace`: el
    ejecutor hace `match`, y ese brazo no tiene cliente;
  - un `sortOrder` nuevo NaN (es `SortOrder`).
- **Elimina:** la mitad del test de idempotencia. Queda la propiedad «planificar sobre el resultado da
  `AlreadyInPlace`» y desaparece la comprobación de «cero llamadas al cliente», que ya es estructural.

### M5. Confirmación leída, no supuesta

```rust
/// Prueba de que se escribió: solo la devuelve el ejecutor de mutaciones (constructor privado).
pub struct WriteReceipt { project: ProjectRef }

/// Orden releído DESPUÉS de escribir. Solo lo construye `reread(client, WriteReceipt)`.
pub struct ReadBack(ProjectOrder);

pub struct PositionReport { issue: IssueKey, slot: Slot, neighbors: Neighbors }   // solo desde &ReadBack
impl ReadBack { pub fn report(&self, key: &IssueKey) -> Result<PositionReport, VanishedAfterWrite>; }

pub enum Placement { NoProject, Placed(PositionReport) }   // en la salida de create, epic add y update
```

- **Irrepresentable:**
  - imprimir como confirmada la posición del **plan** (el error del 27-nov: decir lo que se intentó). Los
    formateadores solo aceptan `&PositionReport`, y eso solo existe tras releer (D3);
  - una salida con proyecto y sin línea de posición: `format_created` hace `match` sobre `Placement`.
- **Elimina:**
  - el criterio y el test «ninguna salida de éxito con proyecto omite la línea de posición» (T05);
  - `test_create_json_has_position_fields`: es el `Serialize` derivado de `PositionReport`;
  - la propiedad *read-back* de T05 como PBT. Queda un único test con FakeLinear en el que el servidor guarda otro
    valor y la salida muestra el del servidor.

### M6. Relaciones: tipo y dirección

```rust
/// Cerrado: docs/linear-schema.md, IssueRelationType = blocks | duplicate | related | similar.
/// Un valor nuevo de Linear falla al deserializar, con el valor en el error (ruidoso, no se descarta).
pub enum RelationKind { Blocks, Duplicate, Related, Similar }
pub enum Direction { Outgoing, Incoming }            // relations / inverseRelations
pub struct Edge { kind: RelationKind, direction: Direction, other: IssueKey }

/// Lo que se muestra; función total con match exhaustivo sobre (kind, direction).
pub enum Meaning { Blocks, BlockedBy, DuplicateOf, DuplicatedBy, Related, Similar }
pub fn meaning(kind: RelationKind, dir: Direction) -> Meaning;

/// Lo que se escribe en argv (clap ValueEnum con alias: blocked-by/blockedby, duplicate-of/dup…).
pub enum RelationArg { Blocks, BlockedBy, Related, DuplicateOf }
pub struct NewRelation { kind: RelationKind, from: IssueRef, to: IssueRef }   // from = issueId de la API
pub fn new_relation(arg: RelationArg, a: IssueRef, b: IssueRef) -> NewRelation;

/// Arista canónica de bloqueo, independiente de desde qué lado se leyó.
pub struct BlockEdge { blocker: IssueKey, blocked: IssueKey }
```

- **Irrepresentable:**
  - la «ceguera booleana» de `invert: bool` y `api_type: &'static str`, en la que un `blocked-by` mal invertido
    compila. `new_relation` es la única traducción y `BlockedBy` intercambia `from` y `to` en un solo sitio;
  - una dirección perdida: es lo que hace hoy `view`, que ignora `inverseRelations`. `Edge` siempre lleva
    `Direction`;
  - un tipo de relación desconocido tratado como `related`.
- **Elimina:**
  - `test_view_groups_relations_by_meaning`: el `match` exhaustivo obliga a etiquetar cada combinación, y queda un
    test de tabla de 8 filas;
  - la propiedad *symmetry* de T03 sobre la salida de `view`. Pasa a ser una propiedad de
    `edges_from_node -> Vec<BlockEdge>`: el mismo bloqueo leído desde A (directa) y desde B (inversa) da la misma
    `BlockEdge`.

### M7. Violación de orden con su prueba

```rust
/// Arista de bloqueo con los dos extremos dentro del proyecto. Solo la construye `ProjectOrder::locate`.
pub struct InProjectEdge { blocker: Placed, blocked: Placed }

/// Prueba de la violación: el bloqueado va encima de su bloqueante. Invariante blocked.rank < blocker.rank,
/// garantizado por el constructor privado.
pub struct OrderViolation { blocker: Placed, blocked: Placed }
impl OrderViolation { pub fn fix(&self) -> MoveRequest; }   // mover `blocked` After(blocker)

pub enum OrderCheck { Consistent { edges_checked: usize }, Violated(NonEmpty<OrderViolation>) }
pub fn check_order(order: &ProjectOrder, edges: &[BlockEdge]) -> OrderCheck;
```

- **Irrepresentable:**
  - una violación sin pruebas (un string «KC-218 está mal»), o con las posiciones al revés;
  - una arista con un extremo fuera del proyecto contada como violación;
  - una orden sugerida que no sea la que ejecuta `epic move`. Se imprime desde el `MoveRequest` que devuelve
    `fix()`, el mismo tipo que recibe `plan`.
- **Elimina:**
  - `test_order_violations_ignores_cross_project`: `locate` descarta los externos por tipo, y queda un test de
    `locate`;
  - `test_epic_check_suggested_moves_fix_order`, que se funde con la propiedad *fix converges*: se aplica
    `plan(fix())` en memoria y vuelve a salir `Consistent`;
  - el código de salida «a mano»: `exit 1` si y solo si `Violated`.

### M8. Orden de listado

```rust
#[derive(clap::ValueEnum, serde::Deserialize)]
pub enum SortKey { Priority, Updated, Created, Manual }   // alias de clap: updatedat, createdat, sortorder, position, order; ignore_case
```

`[defaults] sort` del config también deserializa a `SortKey`: un valor inválido falla al cargar el config, no al
listar.

- **Irrepresentable:** el valor desconocido que hoy cae en el orden por prioridad sin avisar (*silent drop*):
  `--sort manual` en 1.8.0.
- **Elimina:**
  - `normalize_sort` y `sort_client_side` por cadenas;
  - `test_normalize_sort_unknown_is_error` y la propiedad *filter non-vacuity* de T02: clap rechaza el valor y
    lista los posibles. Queda un test de parseo AX-13 (`--sort foo` falla) como regresión.

### M9. Estados del epic y del workflow

```rust
/// Estado de la iniciativa en Linear (valores observados: Planned, Active, Completed). Se fija con introspección en T08b.
pub enum InitiativeStatus { Planned, Active, Completed }
/// Tipo del estado de un proyecto (ProjectStatus.type).
pub enum ProjectStatusType { Backlog, Planned, Started, Paused, Completed, Canceled }
/// Lo que acepta `epic update --status`, con correspondencia total a los dos niveles.
pub enum EpicStatus { Planned, Active, Completed, Canceled }
pub fn epic_status_targets(s: EpicStatus) -> (InitiativeStatus, ProjectStatusType);
/// Sustituye StateInfo.state_type: String.
pub enum StateType { Triage, Backlog, Unstarted, Started, Completed, Canceled }
```

- **Irrepresentable:**
  - un estado de epic que solo cambie uno de los dos niveles: el 25-nov hicieron falta dos mutaciones `raw` a mano,
    `initiativeUpdate` y `projectUpdate`;
  - comparar estados por cadena (`s.state_type == "canceled"`).
- **Elimina:** los guards por cadena en `find_state` y `find_state_for_mutation`. La categoría pasa a ser
  `StateType` y la ambigüedad sigue siendo un error.
- **Resuelto en T08b (introspección del 28-nov):** `InitiativeStatus` tiene `Canceled` (Proposed, Planned, Active,
  Completed, Canceled); anotado en `docs/linear-schema.md`.

### M10. Resultado de `update`: un diff, no un booleano

```rust
pub enum DueChange { Set(NaiveDate), Clear }     // --due none|clear|- → Clear; sin centinelas de texto
pub enum ProjectChange { Into { project: ProjectRef, target: Target } }   // mover a un proyecto siempre coloca (D2)
pub enum FieldChange {
    Title(String), Description(Body), State(StateId), Priority(Priority),
    Project(ProjectChange), Due(DueChange), AddLabels(NonEmpty<LabelId>), Team(TeamId),
}
/// Petición no vacía: el «No changes specified» se decide en el borde, una vez.
pub struct UpdateRequest { issue: IssueRef, changes: NonEmpty<FieldChange> }

pub enum Field { Title, Description, State, Priority, Project, Due, Labels, Team }
pub struct FieldDiff<T> { before: T, after: T }   // after leído de la respuesta del servidor
pub enum Changed {
    Title(FieldDiff<String>), Description, State(FieldDiff<StateName>),
    Priority(FieldDiff<Priority>), Project(FieldDiff<Option<ProjectName>>, Placement),
    Due(FieldDiff<Option<NaiveDate>>), Labels(FieldDiff<Vec<LabelName>>), Team(FieldDiff<TeamKey>),
}
pub enum UpdateOutcome { Changed(NonEmpty<Changed>), NoOp }   // NoOp: el servidor devolvió lo mismo que había
pub enum Priority { None, Urgent, High, Medium, Low }
```

- **Irrepresentable:**
  - el `✓ KC-223 Backlog → Backlog` del 27-nov: solo se imprime una transición de estado si hay
    `Changed::State`, y ese caso solo se construye cuando `before != after`;
  - un éxito sin efecto que se presenta como cambio (`NoOp` tiene nombre propio);
  - `--due none` como fecha de texto;
  - un cambio de proyecto sin posición.
- **Elimina:**
  - `test_update_state_still_reports_transition` y el caso «solo título no imprime estado», ahora estructurales.
    Queda la propiedad *diff exact*, que sí prueba el cálculo de `Changed`;
  - el test de «No changes specified»: es el constructor de `NonEmpty`.

### M11. Fixtures: anonimizada frente a cruda

```rust
pub enum Raw {}          // tipos fantasma, sin valores
pub enum Anonymized {}
pub struct Fixture<S> { json: Value, _s: PhantomData<S> }

impl Fixture<Raw>        { pub fn capture(json: Value) -> Self; }                 // solo en tools/anonymize_fixture
pub fn anonymize(f: Fixture<Raw>, r: &mut Renamer) -> Fixture<Anonymized>;
impl Fixture<Anonymized> {
    pub fn write(&self, path: &Path);   // único escritor de tests/fixtures/**; añade un sello { version, sha256 }
    pub fn load(name: &str) -> Self;     // único lector de los tests; verifica el sello o hace panic
}
/// Renombrado inyectivo por construcción: tabla real→ficticio con su inversa y un contador por categoría.
pub struct Renamer { /* … */ }
```

`Fixture<Raw>` no implementa `write` ni `load`, y `capture` no es visible desde el crate de tests.

- **Irrepresentable:** que el código guarde en el repo, o cargue en un test, una fixture sin anonimizar. No
  compila.
- **Lo que los tipos no cubren:** que alguien copie a mano un JSON al directorio. Para eso quedan el sello, que
  `load` rechaza si falta o no cuadra, y la guarda de anonimato de T00, que sigue siendo esencial.
- **Elimina:** la propiedad *injective renaming* como PBT costosa. `Renamer` es inyectivo por construcción, y basta
  un test de la tabla inversa.

### M12. Casos de `raw` y su cobertura

```rust
pub enum RawNeed {
    EpicOrder, Relations, Reposition, FieldLookup, EpicStatus, Attach,
    TeamStates, History, CanceledFilter, DuplicateRelation, ClearDue, DeleteIssue,
}
pub enum Coverage { Command(CoveringCommand), NonGoal(NonGoal) }
pub enum CoveringCommand { EpicView, EpicViewRelations, ViewRelations, EpicMove, ViewJson, EpicUpdateStatus,
                           Attach, States, History, ListCanceledSince, RelateDuplicateOf, UpdateDueNone }
pub enum NonGoal { DeleteIssue }
pub fn coverage(need: RawNeed) -> Coverage;   // match exhaustivo: una necesidad nueva sin cobertura no compila

pub enum Classified { Known(RawNeed), Uncovered }   // T09: lo que no encaja tiene nombre (V2c), no es un Option
pub fn classify(q: &ParsedQuery) -> Classified;
```

- **Irrepresentable:**
  - una necesidad sin comando ni no-objetivo declarado;
  - un aviso de `raw` que apunte a un comando distinto del que da la cobertura: T09 imprime `coverage(need)`;
  - una fixture de T00 con una necesidad que no esté en la tabla (falla al deserializar `RawNeed`).
- **Elimina:**
  - `test_every_raw_case_has_a_command_or_is_a_non_goal`, que se reduce a «cada fixture deserializa su `RawNeed`»;
  - `test_raw_hint_names_the_covering_command`: hay una sola fuente. Queda un test por variante de `classify` sobre
    las fixtures.

### M13. Lo que guarda el registro de `raw`

```rust
pub enum OperationKind { Query, Mutation, Subscription }
/// Nombre GraphQL (`[_A-Za-z][_0-9A-Za-z]*`). Solo lo construye el parser, y solo desde la posición de un campo
/// raíz, nunca desde argumentos ni literales.
pub struct FieldName(String);
#[derive(Serialize)]
pub struct RawLogEntry { ts: DateTime<Utc>, op: OperationKind, roots: Vec<FieldName>, need: Classified }
```

- **Irrepresentable:** que una entrada del registro guarde un valor (título, UUID, variable). `RawLogEntry` no
  tiene ningún campo `String` libre, y `FieldName` no se puede construir desde un argumento.
- **Elimina:** `test_raw_log_has_root_fields_without_literals` como test de extremo a extremo con el registro. Pasa
  a ser un test del parser: los argumentos y los literales nunca salen como `FieldName`.

### Lo que sigue en tiempo de ejecución (complejidad esencial)

- Los **bordes**, una vez cada uno:
  - parseo de argv (clap y `IssueKey`);
  - deserialización de Linear (`RelationKind`, `SortOrder`, nodos);
  - sello de las fixtures;
  - lectura y escritura del registro (un fallo no es fatal).
- La **aritmética** de `sortOrder` y `NoRoom`, que es esencial: las propiedades de T04 (*order preserved*,
  *block contiguous*, *anchor respected*, *no collision*, *round trip*, *composition*) se mantienen.
- La **exactitud** de `check_order` contra un oráculo de fuerza bruta, la convergencia de `fix()` y el cálculo de
  `Changed` (*diff exact*).
- La **guarda de anonimato** sobre el disco (T00).

## No-objetivos

- Reordenar dentro de los grupos por estado de la interfaz, o en vistas personales de Linear.
- Ordenar subissues (`subIssueSortOrder`) o por prioridad (`prioritySortOrder`).
- Reequilibrar `sortOrder` cuando dos vecinos quedan demasiado cerca (los `Float` aguantan unas 50 bisecciones;
  si se agota el hueco, error con la solución).
- Cambiar el `2>&1` de los agentes. La advertencia de duplicados ya va a stderr; un agente que mezcla stderr con
  `--json` rompe su propio JSON (pasó el 27-nov). No es un fallo de lql.

---

## Tareas

### T00: los 26 casos de `raw` como fixtures anonimizadas

**Objetivo**: que cada uso de `raw` analizado en este PRD sea un caso de test permanente, público y sin datos reales.

**Depende de**: nada. Va primero: los tests de T01–T09 usan estas fixtures.

**Entregable**:
- `tests/fixtures/raw_cases/<nn>-<necesidad>.json`: por cada una de las 26 llamadas, la consulta GraphQL, la respuesta
  (recortada a lo que el caso necesita) y la necesidad de la tabla de «Evidencia».
- `tools/anonymize_fixture` (binario de desarrollo en Rust, determinista): sustituye títulos, descripciones, nombres,
  correos, URL y UUID por valores ficticios estables (`Issue A`, `user-1@example.com`, UUID derivado por hash de un
  contador), y mantiene `sortOrder`, identificadores `XX-n` renumerados, tipos de relación y estructura. Se ejecuta
  sobre las capturas **antes** de copiarlas al repo; las capturas originales no salen de la máquina.
- `tests/raw_cases.rs`: cada caso declara su `RawNeed`; qué lo cubre lo dice `coverage(need)` (M12), no la fixture.
- Tipos `Fixture<Raw>` / `Fixture<Anonymized>` y `Renamer` (M11): `Fixture<Anonymized>::write` es el único escritor
  de `tests/fixtures/**` (con sello `{version, sha256}`) y `Fixture<Anonymized>::load` el único lector de los tests.

**Criterios de aceptación**:
- Guarda (test) de anonimato sobre `tests/fixtures/**`: ningún correo que no sea `@example.com`, ningún UUID que no
  venga del generador, ningún título fuera de la lista de nombres genéricos, ningún dominio real. Se ve en rojo con
  una fixture sin anonimizar.
- Cobertura por construcción: `coverage(RawNeed)` es un `match` exhaustivo; una necesidad nueva sin comando ni
  no-objetivo no compila. Una fixture con una necesidad desconocida no deserializa.
- `load` rechaza una fixture sin sello o con el sello que no cuadra.

**Tests**:
- `test_fixtures_are_anonymous` (se ve en rojo con una fixture real de prueba, que no se commitea)
- `test_every_raw_case_deserializes_its_need` (sustituye al test de cobertura: la cobertura la da el compilador)
- `test_fixture_load_rejects_missing_or_bad_seal`
- Propiedad *anonymizer idempotent*: anonimizar dos veces da lo mismo que una.
- Propiedad *structure preserved*: la fixture anonimizada tiene las mismas claves, longitudes de listas, `sortOrder` y
  tipos de relación que la original.
- `test_renamer_inverse_table`: `Renamer` es inyectivo por construcción (tabla con inversa); sustituye a la PBT
  *injective renaming*.

---

### T00b: un único doble de Linear (`FakeLinear`), y solo uno

**Objetivo**: que ningún test hable con la API real de Linear y que todos usen el mismo doble, fiel a lo observado.
Hoy hay cuatro `MockClient` copiados (`src/commands/epic.rs:1053`, `create.rs:428`, `update.rs:212`,
`labels.rs:145`), y el PRD usaba «FakeLinear» en una docena de tests sin definirlo: cada tarea se habría hecho el
suyo. Es el patrón P21 de AP (*The Highlander*, `~/code/ap/adversarial-patterns.md`): dos rutas que responden a la
misma pregunta («¿qué contesta Linear?») acaban divergiendo. La regla es **no sincronizar, eliminar**: queda uno.

**Depende de**: T00 (se carga con sus fixtures).

**Entregable**:
- `tests/support/fake_linear.rs` (o un módulo `#[cfg(test)]` compartido): `FakeLinear`, un `GraphQLClient` con
  estado en memoria (issues con `sortOrder`, proyectos, relaciones directas e inversas, estados, iniciativas) que
  **aplica** las mutaciones que usa lql y responde a sus consultas con la forma de Linear.
- Comportamiento de Linear observado y documentado, con su fuente (fixture o sesión):
  - un issue creado sin posición queda unas 1.000 unidades por debajo del mínimo del team (arriba del todo);
  - `update --project` conserva el `sortOrder` anterior;
  - rechaza con «Query too complex» las consultas por encima de un presupuesto (las conexiones anidadas bajo
    `projects` del 28-nov);
  - opciones para los casos adversos: ignorar el `sortOrder` del create, guardar otro valor del pedido, devolver dos
    páginas, fallar a mitad de un lote.
- Los cuatro `MockClient` se borran y sus tests pasan a `FakeLinear`.
- Mismo tratamiento para el fork ya conocido `looks_like_uuid` (`src/commands/epic.rs:703` y
  `src/commands/project.rs:308`, byte a byte; caso del eval de Highlander): una sola función, la de M1
  (`IssueUuid::parse`).

**Cómo se impide que vuelva a ocurrir** (Highlander: eliminar y vigilar, no sincronizar):
- **Meta-test estructural** `test_single_linear_double`: recorre `src/` y `tests/` y exige que `impl GraphQLClient
  for` aparezca exactamente para `Client` (el real) y `FakeLinear`. Un mock nuevo en cualquier fichero hace fallar
  la batería con un mensaje que dice dónde está el único doble. Se ve en rojo con los cuatro `MockClient` de hoy.
- El mismo meta-test, para las funciones de parseo de identificadores (`looks_like_uuid` y parecidas): una sola
  definición.
- **Contraste con la realidad, para que el doble no se invente Linear:** cada comportamiento del fake cita su
  fixture de T00 (respuesta real anonimizada). Un test de contrato `#[ignore]` (`cargo test -- --ignored`, con
  `LINEAR_API_KEY`, sobre un proyecto de pruebas, nunca sobre un epic real) comprueba contra la API real las dos
  suposiciones que más importan: dónde queda un issue nuevo y si Linear respeta el `sortOrder` del create. Si
  Linear cambia, ese test falla y se corrige el fake, no los tests.
- `cargo test` sin `--ignored` no abre ninguna conexión de red: test que lo comprueba con un `Client` sin clave.

**Tests**:
- `test_single_linear_double` (meta-test; rojo con los `MockClient` actuales)
- `test_single_uuid_parser` (meta-test; rojo con el `looks_like_uuid` duplicado)
- `test_fake_new_issue_goes_to_top_like_linear` (contra la fixture del 28-nov)
- `test_fake_rejects_nested_project_issue_query` (contra la consulta que falló el 28-nov)
- `test_default_test_run_opens_no_network`
- Propiedad *fake is a model*: para secuencias aleatorias de mutaciones, el estado de `FakeLinear` coincide con un
  modelo de referencia simple (lista ordenada por `sortOrder` y conjunto de relaciones).
- `contract_linear_sort_order_on_create` (`#[ignore]`, red real)

### T01: `sortOrder` en las consultas y `epic view` en el orden real, compacto

**Objetivo**: que lo que lql muestra como lista de un epic sea su orden real, sin tener que pasar por el cuerpo.

**Depende de**: nada.

**Entregable**:
- `queries.rs`: nueva `PROJECT_ORDER_QUERY`, en la raíz y paginada. Devuelve
  `issues(filter: {project: {id: {eq: $projectId}}}, first: 250, after: $after)` con
  `id identifier sortOrder state{name type} …` (los mismos campos que `ISSUES_QUERY`) y `pageInfo`. Añadir
  `sortOrder` a `ISSUES_QUERY`.
- `epic.rs::attach_epic_issues`:
  - usa la consulta nueva por proyecto y ordena por `sortOrder` ascendente;
  - pagina, porque hoy lee `first: 250` sin mirar `hasNextPage`.
- `format.rs::format_epic_view`:
  - cabecera (id, estado, nombre, recuentos, URL) y después la lista, con una columna `#` de posición 1..N;
  - el cuerpo del epic solo con `--body`;
  - sin `--body`, una línea: `body: 190 lines (use --body)`.
- `--json`: cada issue lleva `position` y `sort_order`.

**Criterios de aceptación**:
- Con issues de `sortOrder` −3, −1 y −2, la lista sale −3, −2, −1 con `#` 1, 2 y 3, sea cual sea su `updatedAt`.
- Sin `--body`, el cuerpo no aparece y la lista empieza antes de la línea 6. Con `--body` el cuerpo sale completo.
- Si un proyecto tiene más de 250 issues, se leen todas las páginas.
- Verificación manual, una vez: en la vista del proyecto en Linear, con orden manual y sin agrupar, el orden
  coincide con `#`. Si no coincide, se para y se revisa D1.

**Tests**:
- `test_epic_view_orders_by_sort_order_not_updated_at`: FakeLinear con `updatedAt` en el orden contrario.
- `test_epic_view_hides_body_by_default`
- `test_epic_view_body_flag_shows_full_body`
- `test_project_order_query_paginates`: FakeLinear con dos páginas.
- `test_epic_view_json_has_position_and_sort_order`
- Fixture anonimizada `epic_order_17.json`: los `sortOrder` reales del 28-nov con títulos genéricos (`Issue A`…).
  El orden mostrado debe coincidir con la cronología de este PRD.

### T02: `list --sort manual` y rechazo de valores de orden desconocidos

**Objetivo**: poder listar en orden manual, y que un `--sort` que lql no entiende falle en vez de ignorarse.

**Depende de**: T01, por `sortOrder` en `ISSUES_QUERY`.

**Entregable**:
- `SortKey` (M8) como `clap::ValueEnum` con alias (`updatedat`, `createdat`, `sortorder`, `position`, `order`) e
  `ignore_case`; también `Deserialize` para `[defaults] sort`. Se borran `normalize_sort` y `sort_client_side`.
- Un valor desconocido lo rechaza clap listando los posibles; en el config, falla al cargar.
- `list.rs` hace `match` sobre `SortKey`; `Manual` ordena con `SortOrder` (M2) en el cliente.

**Criterios de aceptación**:
- `lql list --project P --sort manual` sale en `sortOrder` ascendente.
- `lql list --sort foo` termina con exit ≠ 0, nombra los valores válidos y no hace ninguna petición.
- `priority`, `updated` y `created` siguen como hoy.

**Tests**:
- `test_sort_key_aliases_parse`
- `test_sort_unknown_rejected_by_clap` (AX-13; en rojo contra 1.8.0, donde `--sort foo` da exit 0)
- `test_config_invalid_sort_fails_on_load`
- `test_list_manual_sort_client_side`
- Sobran por M8: `test_normalize_sort_unknown_is_error` y la propiedad *filter non-vacuity*.

### T03: relaciones completas en `view` y `epic view --relations`

**Objetivo**: ver las dependencias de un issue y de un epic entero sin `raw` y sin pasarse del presupuesto de
complejidad.

**Depende de**: T01.

**Entregable**:
- `ISSUE_BY_IDENTIFIER` añade `inverseRelations(first: 50) { nodes { type issue { identifier } } }` y
  `relations(first: 50)`.
- Las respuestas se deserializan a `Edge { kind: RelationKind, direction, other: IssueKey }` (M6); un tipo de
  relación fuera del esquema falla al deserializar con el valor en el error.
- `format_view` agrupa con `meaning(kind, direction)` (match exhaustivo):
  `Blocks: …`, `Blocked by: …`, `Related: …`, `Similar: …`, `Duplicate of: …`, `Duplicated by: …`.
- `edges_from_node` produce `BlockEdge { blocker, blocked }` canónicas, que usa T06.
- `--json` añade `inverseRelations`.
- `epic view --relations`:
  - lee las relaciones con una consulta en la raíz por proyecto: `issues(filter: {project: …}, first: 100)` con
    `relations(first: 20) { pageInfo{hasNextPage} … }` e `inverseRelations(first: 20) { … }`;
  - nunca anida bajo `projects`;
  - si una página de relaciones viene incompleta (`hasNextPage`), completa ese issue con
    `ISSUE_RELATIONS_QUERY`, que ya existe.
- Columnas añadidas: `blocked_by` y `blocks` (identificadores separados por `;`).

**Criterios de aceptación**:
- Si A bloquea a B, `lql view B` muestra `Blocked by: A` y `lql view A` muestra `Blocks: B`.
- `epic view --relations` sobre un epic de 17 issues hace como mucho 2 peticiones (orden + relaciones) y no
  devuelve «Query too complex». Hay un test de forma de la consulta: ninguna conexión anidada sin `first`, y
  `issues` en la raíz.
- Un issue con más de 20 relaciones se completa: el test con FakeLinear no pierde ninguna.

**Tests**:
- `test_view_shows_inverse_blocked_by`: reproduce el caso KC-218 (AX-14).
- Propiedad *symmetry* sobre `edges_from_node`: el mismo bloqueo leído desde A (directa) y desde B (inversa) da la
  misma `BlockEdge`.
- `test_meaning_table` (8 combinaciones; sustituye a `test_view_groups_relations_by_meaning`, que el `match`
  exhaustivo hace innecesario)
- `test_unknown_relation_kind_fails_loud`
- `test_epic_relations_query_is_root_level_and_bounded`: inspecciona el texto de la consulta.
- `test_epic_relations_follows_up_truncated_issue`
- Integración (ignorada sin red): `epic view --relations` sobre un epic real no da error de complejidad.

### T04: planificador de posición puro y `lql epic move`

**Objetivo**: colocar uno o varios issues en una posición del epic con una orden idempotente, sin `raw` y sin UUID.

**Depende de**: T01.

**Entregable**:
- Tipos de M2–M5: `Target`, `MoveBlock`, `MoveRequest`, `ProjectOrder`, `MovePlan`, `PlanError`,
  `WriteReceipt`, `ReadBack`.
- Función pura `plan(order: &ProjectOrder, req: &MoveRequest) -> Result<MovePlan, PlanError>`. Los hermanos son
  los `Placed` de `order` salvo los del bloque; el bloque queda contiguo y en el orden de los argumentos:
  - `Last`: `max + 1000·i`;
  - `First`: `min − 1000·(k−i)`;
  - `After X`: valores repartidos entre X y su siguiente (o `X + 1000·(k+1)` si X es el último);
  - `Before X`: el caso simétrico.
- Errores: `PlanError::{NotInProject, AnchorNotInProject, NoRoom}` (M4). `AnchorIsMoving` y `DuplicateInBlock`
  los da el constructor de `MoveRequest`/`MoveBlock` en el borde; el planificador no puede recibirlos.
- CLI: `lql epic move <EPIC> <ISSUE>... (--first | --last | --after <ID> | --before <ID>)`, `ISSUE` parseado a
  `IssueKey`; las cuatro opciones son un `ArgGroup` `required`, `multiple = false`.
- Los issues que no estén en el epic dan `NotInProject` y apuntan a `epic add`.
- El ejecutor hace `match` sobre `MovePlan`: `Moves` lanza `issueUpdate(IssueUuid, {sortOrder})` (agrupables con
  alias) y devuelve un `WriteReceipt`; `AlreadyInPlace` no tiene cliente y sale `already in place`.
- Salida: el orden releído (D3) con los issues movidos marcados.
- Uso para fijar el orden completo: `lql epic move <EPIC> A B C D --first`. Es lo que se hizo a mano el 26-nov con
  6 mutaciones `raw`.

**Criterios de aceptación**:
- `epic move E KC-224 --after KC-209` deja KC-224 justo debajo de KC-209 y no cambia el orden relativo de ningún
  otro issue.
- Repetir la misma orden no hace mutaciones y sale con exit 0 y `already in place`.
- Si el ancla no está en el epic, sale con exit ≠ 0, nombra el proyecto y no muta nada (atomicidad: se valida todo
  antes de escribir).
- La posición que se imprime sale de releer, no del plan. Con un FakeLinear que guarda otro valor, la salida
  muestra el valor guardado.

**Tests** (PBT con `proptest`, que ya se usa en `cli.rs`):
- Propiedad *order preserved*: los issues que no se mueven conservan su orden relativo.
- Propiedad *block contiguous*: los movidos quedan seguidos y en el orden de los argumentos.
- Propiedad *anchor respected*: con `After X`, el primero de los movidos va justo después de X.
- Propiedad *no collision*: ningún `sortOrder` nuevo coincide con uno que ya existe.
- Propiedad *idempotent*: aplicar el plan y volver a planificar la misma orden da `MovePlan::AlreadyInPlace`.
- `test_project_order_from_nodes_sorts_and_ranks` (sustituye a la propiedad *permutation invariance*: el
  planificador ya recibe un `ProjectOrder` ordenado)
- `test_move_request_rejects_anchor_in_block` y `test_move_block_rejects_duplicates` (constructores)
- `test_epic_move_anchor_not_in_project_is_error`
- Sobra `test_epic_move_flags_mutually_exclusive` (lo garantiza el `ArgGroup`); queda un test de parseo AX.
- `test_epic_move_output_reads_back` (FakeLinear)
- Fixture AX-15: recolocar los 6 issues del 26-nov con una sola orden reproduce el orden decidido.
- Propiedad *round trip*: mover un bloque y devolverlo a su ancla original deja el orden inicial.
- Propiedad *composition*: `move X --after Y` seguido de `move Z --after X` da lo mismo que `move X Z --after Y`.

### T05: posición al crear, en `epic add` y en `update --project`, con confirmación

**Objetivo**: que meter un issue en un epic lo deje donde se pide (al final por defecto) y que la salida diga dónde
quedó.

**Depende de**: T04.

**Entregable**:
- `create`, `epic add` y `update` aceptan `--first`, `--last`, `--after <ID>` y `--before <ID>`.
  - Si hay proyecto (explícito o del context-map) y no se da ninguna, se usa `--last` (D2).
  - Sin proyecto, cualquiera de esas opciones da error: `--after needs a project (--project or epic add)`.
- `create`:
  - el borde resuelve `Option<Target>` a `Target` (default `Last`, D2) una sola vez;
  - calcula el `sortOrder` con `plan` antes de crear y lo manda en `issueCreate` con
    `sortOrder` y `preserveSortOrderOnCreate: true` (los dos campos están en `docs/linear-schema.md`);
  - si el `sortOrder` devuelto no es el pedido, corrige con un `issueUpdate`;
  - relee siempre la posición final (D3).
- `epic add` y `update --project` colocan con `issueUpdate` después de asignar el proyecto. En `epic add` con varios
  issues, el bloque queda contiguo y en el orden de los argumentos.
- La salida se construye con `Placement` (M5): `NoProject` o `Placed(PositionReport)`, y `PositionReport` solo sale
  de `ReadBack`. Salida de texto: una línea más, siempre que hay proyecto, por ejemplo:
  `  project "P": position 18/18 (last; after KC-196)` o `position 10/18 (after KC-209; before KC-215)`.
- Salida `--json`: añade `project`, `position`, `position_of`, `after`, `before` y `sort_order`.

**Criterios de aceptación**:
- `lql create "X" --project P` en un proyecto de 17 issues confirma `position 18/18`. La relectura demuestra que X
  está al final aunque Linear lo hubiera puesto arriba (FakeLinear que ignora el `sortOrder` del create: lql lo
  corrige y lo confirma).
- `lql create "X" --project P --first` confirma `position 1/18`.
- `lql update KC-129 --project P` (issue con un `sortOrder` antiguo) lo deja al final, no donde caiga su valor
  antiguo, y lo confirma.
- `lql epic add E A B` deja A y B seguidos al final, en ese orden.
- Ninguna salida de éxito con proyecto omite la línea de posición: lo garantiza el `match` sobre `Placement` (sin
  test propio).
- Integración (ignorada sin red), en un proyecto de pruebas: crear con `--last` y comprobar el orden con
  `PROJECT_ORDER_QUERY`. Es la prueba de que `preserveSortOrderOnCreate` hace lo que su nombre dice. Si no lo
  hace, queda la corrección con `issueUpdate`, ya cubierta.

**Tests**:
- `test_create_with_project_defaults_to_last`: reproduce el 27-nov (AX-16).
- `test_create_first_flag`
- `test_create_corrects_ignored_sort_order` (FakeLinear)
- `test_update_project_places_last_not_stale_sort_order`: el caso KC-129.
- `test_epic_add_block_contiguous_in_argument_order`
- `test_position_flags_without_project_error`
- `test_create_reports_server_position_not_plan` (FakeLinear que guarda otro `sortOrder`; sustituye a la PBT
  *read-back*, que M5 hace estructural)
- Sobra `test_create_json_has_position_fields` (`Serialize` derivado de `PositionReport`).
- Propiedad *append monotonic*: crear N issues sin opciones los deja en las posiciones finales, en orden de creación.

### T06: comprobación de orden contra los bloqueos (`epic check` y avisos)

**Objetivo**: detectar sin heurísticas un epic mal ordenado, antes de que lo descubra una persona.

**Depende de**: T03 y T05.

**Entregable**:
- Tipos de M7. Función pura `check_order(order: &ProjectOrder, edges: &[BlockEdge]) -> OrderCheck`:
  `ProjectOrder::locate` convierte cada `BlockEdge` en `InProjectEdge` (o la descarta si un extremo es externo) y
  cada `OrderViolation` lleva los dos `Placed` como prueba. La orden sugerida se imprime desde `fix() -> MoveRequest`,
  el mismo tipo que ejecuta `epic move`. Exit 1 si y solo si `OrderCheck::Violated`.
- `lql epic check <EPIC>`:
  - sin violaciones: exit 0 y `✓ order consistent with N blocking relations`;
  - con violaciones: exit 1 y una línea por cada una, por ejemplo
    `KC-218 (#6) is above KC-209 (#10), which blocks it`, más la orden que lo arregla:
    `lql epic move E KC-218 --after KC-209`.
- `epic view --relations` muestra las mismas violaciones al final.
- `relate A blocks B` (y `blocked-by`): si A y B están en el mismo proyecto y el orden viola la relación, aviso por
  stderr con la orden que lo arregla. La relación se crea igual: es un aviso, no un error.
- T05: después de colocar, si el issue colocado tiene bloqueos dentro del proyecto, se aplica la misma
  comprobación.

**Criterios de aceptación**:
- Sobre la fixture anonimizada del 28-nov, `epic check` devuelve exactamente 4 violaciones (los equivalentes de
  KC-218, KC-219 y KC-223 frente a KC-209, y KC-218 frente a KC-212) y exit 1.
- Si se aplican las órdenes que propone, `epic check` sale con exit 0.
- Una relación con un issue de fuera del epic no cuenta como violación.
- `relate` sigue con exit 0 cuando avisa. El aviso va a stderr, nunca a stdout.

**Tests**:
- `test_check_order_detects_blocked_above_blocker`
- `test_locate_drops_external_edges` (sustituye a `test_order_violations_ignores_cross_project`)
- `test_epic_check_fixture_28nov_three_violations` (AX-17)
- `test_relate_warns_on_stderr_when_order_violated`
- Propiedad: un orden que es una extensión lineal del grafo de bloqueos nunca da violaciones.
- Propiedad *exactness* (contra un oráculo de fuerza bruta): las violaciones son exactamente los pares
  `a blocks b` con `pos(b) < pos(a)`, ni más ni menos.
- Propiedad *fix converges*: aplicar `plan(v.fix())` en memoria para cada violación deja `OrderCheck::Consistent`
  (absorbe a `test_epic_check_suggested_moves_fix_order`).

### T07: salida veraz de `update`

**Objetivo**: que la confirmación de `update` diga qué cambió, no un `Backlog → Backlog`.

**Depende de**: nada. La línea de posición llega con T05.

**Entregable**:
- Tipos de M10. El borde construye `UpdateRequest { changes: NonEmpty<FieldChange> }` (el «No changes specified»
  es el constructor). Tras la mutación, `diff(before, response) -> UpdateOutcome`: `Changed(NonEmpty<Changed>)` o
  `NoOp`, con el `after` de cada campo leído de la respuesta.
- `format_updated(&UpdateOutcome)` imprime `✓ KC-223 updated: title, description, project` y solo con
  `Changed::State` la transición `state Backlog → Done`; `NoOp` imprime `no change`.
- Con `--json` sale el `UpdateOutcome` serializado (campo, antes, después).
- `UPDATE_MUTATION` pide también `project { name }`, `dueDate`, `priority` y `description`.

**Criterios de aceptación**:
- Un `update` que solo cambia el título nunca imprime una transición de estado.
- Si el servidor devuelve un título distinto del pedido, la salida muestra el del servidor.
- `update --state Done` sigue imprimiendo la transición.

**Tests**:
- `test_update_title_only_reports_title`: reproduce el 27-nov (AX-18).
- `test_update_reports_server_values`
- `test_update_same_value_is_noop`
- Sobra `test_update_state_still_reports_transition`: solo `Changed::State` imprime transición, y solo se construye
  con `before != after`.
- Propiedad *diff exact*: los campos que imprime `update` son exactamente la diferencia entre el issue antes y
  después (ni de más ni de menos).

### T08: huecos pequeños vistos en las sesiones

**Objetivo**: cerrar tres usos de `raw` de una línea cada uno.

**Depende de**: nada.

**Entregable**:
- `relate A duplicate-of B`: `RelationArg::DuplicateOf` (M6, alias `duplicate`, `dup`, `duplicates`) →
  `new_relation` da `NewRelation { kind: Duplicate, from: A, to: B }` (`issueId = A`, `relatedIssueId = B`).
  `NormalizedRelation { api_type, invert }` desaparece.
- `update --state Duplicate`, cuando Linear responde `missing duplicate relation`: error accionable
  `Linear requires a duplicate relation first: lql relate <ID> duplicate-of <CANONICAL>`.
- `update --due none` (alias `clear` y `-`) se parsea a `DueChange::Clear` (M10) y manda `dueDate: null`.

**Criterios de aceptación**:
- `relate KC-109 duplicate-of KC-196` crea la relación sin UUID.
- El error de Duplicate nombra la orden exacta que lo resuelve.
- `--due none` deja la fecha vacía, y la salida (T07) dice `due cleared`.

**Tests**:
- `test_new_relation_duplicate_of_direction` y `test_new_relation_blocked_by_swaps_ends`
- `test_duplicate_state_error_is_actionable`
- `test_update_due_none_sends_null`

### T08b: los huecos de `raw` que quedaban sin comando

**Objetivo**: que ninguna necesidad vista en las sesiones (salvo borrar, no-objetivo) obligue a usar `raw`.

**Depende de**: T00 (sus casos son fixtures).

**Entregable**:
- `lql epic update <EPIC> --status <planned|active|completed|canceled>` (2 llamadas): `EpicStatus` como
  `ValueEnum` y `epic_status_targets` (M9) cambia iniciativa y proyecto juntos. Antes, fijar con introspección los
  valores reales de `InitiativeStatus` y de `ProjectStatus.type` y anotarlos en `docs/linear-schema.md`.
- `lql states --team <T>`: los estados del team con su `StateType` (M9), que sustituye a `state_type: String`
  (2 llamadas).
- `lql attach <ID> <fichero>`: sube el fichero y lo adjunta; salida con la URL del adjunto (2 llamadas).
- `lql history <ID>`: cambios de estado, asignación, proyecto y posición con fecha, y `lql list --canceled-since
  <fecha>` (3 llamadas).

**Criterios de aceptación**:
- Cada caso de T00 de esas necesidades queda cubierto por su comando (lo comprueba
  `test_every_raw_case_has_a_command_or_is_a_non_goal`).

**Tests**:
- Un test por comando contra su fixture de T00.
- Propiedad: `history` está ordenado por fecha y su último estado coincide con el de `view`.

---

### T09: `raw` avisa y deja rastro

**Objetivo**: convertir el «raw es un *smell*» en algo que lql recuerda solo, y poder contar los huecos sin tener
que buscar en sesiones como se ha hecho para este PRD.

**Depende de**: nada (mejor después de T01–T08, para que el aviso pueda apuntar a los comandos nuevos).

**Entregable**:
- `raw.rs` escribe en stderr una línea, por ejemplo:
  `note: raw is an escape hatch. lql view <ID> --json already returns id, url, title, description, comments; epic order: lql epic view; reorder: lql epic move. If this is routine, open an issue.`
- Añade una línea a `~/.local/share/lql/raw.jsonl` con un `RawLogEntry` (M13): `ts`, `OperationKind`, los
  `FieldName` raíz (`issueUpdate`, `projects`…) y la clasificación. El tipo no tiene campos de texto libre: no
  puede guardar variables ni literales.
- `LQL_RAW_QUIET=1` silencia el aviso (el registro se mantiene).
- **Aviso según lo que se pide, no genérico.** `raw` analiza los campos raíz y los argumentos de la consulta (sin
  guardar valores) y, con una tabla de equivalencias, dice el comando que ya lo hace: p. ej. `issues` filtrado por
  proyecto con `sortOrder` → `lql epic view <EPIC>`; `issueUpdate { sortOrder }` → `lql epic move`; `issue { id url }`
  → `lql view <ID> --json`. La tabla es `classify(&ParsedQuery) -> Classified` seguido de `coverage(need)` (M12),
  la misma función que usa T00: aviso y cobertura no pueden divergir. Con `Classified::Uncovered` lo dice
  expresamente: `no lql command covers this: if you need it again,
  propose an interface change (lql issue) with this case`, para que el agente piense en un cambio de interfaz en
  lugar de normalizar el atajo.

**Criterios de aceptación**:
- La salida de `raw` en stdout no cambia: sigue siendo JSON válido. El aviso solo va a stderr.
- El registro nunca contiene valores de la consulta. Test con una consulta que lleva un título y un UUID literales.
- Si falla la escritura del registro, `raw` no falla.

**Tests**:
- `test_raw_note_goes_to_stderr_only`
- `test_field_name_parser_never_emits_arguments_or_literals` (sustituye a
  `test_raw_log_has_root_fields_without_literals`: con M13 basta probar el parser)
- `test_raw_log_failure_is_non_fatal`
- `test_classify_raw_fixtures`: cada fixture de T00 se clasifica en su `RawNeed`. Sobra
  `test_raw_hint_names_the_covering_command`, porque el aviso es `coverage(need)`.
- `test_raw_hint_without_match_suggests_interface_change`

---

### T10: revisión del rendimiento de los tests (Fable, `/improve`)

**Objetivo**: que la batería siga siendo rápida tras añadir PBT y fixtures.

**Depende de**: T00–T09.

**Entregable**: revisión de Fable con `/improve`, centrada en la velocidad de los tests, con una regla: **medir antes
de opinar**.
- Medir primero: tiempo de `cargo test` en limpio y en incremental, tiempo por binario de test y los tests más
  lentos (`cargo test -- -Z unstable-options --report-time` o `cargo nextest run`), y cuántos casos genera cada PBT.
- Averiguar la máquina donde corren: número de núcleos y de qué tipo (`sysctl -n hw.ncpu hw.perflevel0.physicalcpu
  hw.perflevel1.physicalcpu` en macOS, `nproc` en Linux), si va con batería o en bajo consumo, y si los tests ya
  aprovechan el paralelismo (hilos de `cargo test`, binarios en serie, tests que se serializan por estado global).
- Proponer cambios solo con la medida delante: paralelizar donde compense (p. ej. `nextest`, o juntar binarios de
  test), acotar los casos de PBT por perfil (rápido en `check`, largo aparte), sin red en los tests.

**Criterios de aceptación**:
- Informe con las medidas antes y después en `docs/research/`.
- Ningún test se debilita para ganar tiempo sin decisión del dueño del repo.

---

## Orden de implementación

T00 → T00b → T01 → T02 → T03 → T04 → T05 → T06 → T07 → T08 → T08b → T09 → T10.

Los tipos del «Modelo de tipos» entran con la primera tarea que los usa: M11–M12 en T00; M1–M2 en T01; M8 en T02;
M6 en T03; M3–M5 en T04–T05; M7 en T06; M10 en T07–T08; M9 en T08b; M13 en T09.

T01 a T06 forman una unidad: sin T05 no se evita que se repita lo del 27-nov, y sin T01 no se puede comprobar.
T00 va antes que todo: sus fixtures alimentan los tests. T07, T08 y T08b son independientes. T09, después de
T08b, para que el aviso apunte a todos los comandos. T10, al final.

## Verificación

- `cargo test` y `cargo clippy --all-targets -- -D warnings` en verde.
- Cada test nuevo de regresión (AX-13 a AX-18) se ve en **rojo** contra 1.8.0 antes del cambio.
- Prueba manual sobre un proyecto de pruebas de Linear (nunca sobre un epic real):
  - crear 3 issues sin opciones y comprobar que la salida dice `3/3`;
  - `epic move … --after`, y ver que `epic view` y la interfaz de Linear coinciden;
  - crear una relación que viola el orden: `relate` avisa y `epic check` sale con exit 1.
- Las fixtures nuevas son públicas: sin títulos, nombres ni contenido reales. Solo `sortOrder`, identificadores y
  tipos de relación.

## Notas de implementación (28-nov)

- **Fixtures (T00).** Las 26 llamadas están en `tests/fixtures/raw_cases/`, selladas por
  `tools/anonymize_fixture.rs` (ejemplo de cargo, no se distribuye). Los tests de los casos viven en
  `src/domain/raw.rs` y no en `tests/raw_cases.rs`, porque `Fixture<Anonymized>::load` es código de test del crate.
  Las 7 fixtures anteriores al anonimizador (ya saneadas a mano en 3f61c98) pasan una guarda básica (correos y
  dominios), no la estricta: sus URL de Linear llevan el usuario público del dueño.
- **`FakeLinear` (T00b)** responde solo los campos que pide la consulta, como Linear. Eso destapó tres consultas de
  lql que no pedían lo que luego usaban: `sortOrder` en `CREATE_MUTATION`, `inverseRelations` en la vista y
  `status` en `PROJECT_UPDATE_MUTATION`.
- **Historial (T08b).** El `IssueHistory` de Linear no registra los cambios de `sortOrder`: `lql history` muestra
  estado, proyecto, responsable, título, prioridad y fecha, y lo dice.
- **Fallo encontrado en T10.** `epic update` y `project update` leían stdin sin pedirlo cuando no era un TTY: con
  una tubería abierta el comando se quedaba colgado (y un test también), y un stdin con datos habría sustituido el
  cuerpo del epic en silencio. Ahora solo leen stdin con `--description-file -`.

