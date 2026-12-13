# Package updates: what has one, and who applies it

Feature branch: `feat/package-updates`. Answers the request in L1: show which components
have a newer version, and apply them through the package manager each one was installed with.
Arch semantics are honoured instead of imitated (S4).

## Specs

**S1 — Obtener qué tiene actualizaciones.** La aplicación obtiene, por ecosistema y con el
manejador de paquetes que corresponde, qué componentes instalados tienen una versión más
nueva. Fuentes: `checkupdates` (pacman, base de datos temporal), `pacman -Qu` (base de datos
sincronizada local; se reporta como tal porque puede estar desactualizada), `<helper> -Qua`
(AUR/foreing), `flatpak remote-ls --updates`.

**S2 — No determinable nunca se disfraza de "sin actualizaciones".** Cuando una fuente no
puede consultarse (herramienta ausente, comando fallido, integración no disponible), el
resultado se reporta como no determinable junto con la razón. Una lista vacía solo puede
significar "se consultó y no hay nada pendiente".

**S3 — Aplicar con el manejador correcto.** Una actualización que el ecosistema permite por
componente se aplica desde la aplicación con el gestor que la instaló: flatpak con
`flatpak update --user|--system --noninteractive <ref>`, ya existente y alcanzable desde la
vista de actualizaciones. Nunca se inventa un comando para un componente cuyo adaptador no
declara `Update`.

**S4 — Arch no admite actualizaciones parciales.** pacman y AUR no ofrecen update por
paquete: se presentan como "sistema completo" (`SystemWide`), y el upgrade del sistema es una
operación propia con su propio preview y consentimiento, separada de esta vista.

## Tasks

| ID | Spec | Route | Commit |
| --- | --- | --- | --- |
| T1 | S1, S2 | Modelo de dominio `UpdateReport`/`AvailableUpdate` + método por defecto en `ComponentAdapter` + colección en `AdapterRegistry` | `feat(domain)` |
| T2 | S1, S2, S4 | Reportes por adaptador: pacman (`checkupdates`, `pacman -Qu`), AUR (`-Qua`), flatpak (`remote-ls --updates`), con parser compartido y fixtures | `feat(adapters)` |
| T3 | S1, S3 | Pantalla `Updates` (tecla `U`), detalle por fila, y exportación `--print-updates` | `feat(ui)` |
| T4 | S1-S4 | Documentación: README, `docs/adapters.md`, `docs/roadmap.md` | junto a T3 |
| T5 | S4 | Operación de upgrade del sistema (`pacman -Syu` por el helper), preview y consentimiento propios | pendiente, fuera de T1-T3 |

## Delivery

| Slice | Commit | Files |
| --- | --- | --- |
| T1 | `cd8c58c` | `src/domain/update.rs`, `src/domain/{mod,adapter}.rs`, `src/application/{mod,registry}.rs` |
| T2 | `3a485a5` | `src/adapters/{pacman,aur,flatpak}`, `tests/fixtures/*` |
| T3, T4 | `7c2a79f` + este commit | `src/app`, `src/ui`, `src/cli.rs`, `src/main.rs`, `tests/headless_exports.rs`, docs |

Slice boundary: T1 landed at 513 authored lines and T1+T2 at 1013, past the ~400-line
review slice. The split is by layer (domain, adapters, presentation) rather than by size, so
each commit is coherent on its own and the delivery shape (one branch or chained PRs) is the
reviewer's call.

T5 stays open: a whole-system upgrade is its own operation with its own preview and exactly
the kind of consent an irreversible system change needs, and it is not part of this branch.

## Review

Native ordinary review, lineage `review-52e9f75144a6f7cf`, target `sha256:5e59c519…`, tier
medium, lenses resilience/readability/reliability (3 reviewer runs plus one refuter run, all
through the Pi host relay).

Two candidate-caused findings, both deterministic and the same defect seen twice:

| ID | Lens | Severity | Finding |
| --- | --- | --- | --- |
| R3-001 | reliability | CRITICAL | `--print-updates` called `print_updates(&registry)` without `args.adapter`, so `--print-updates --adapter pacman` printed every source's reports and exited successfully. |
| R4-001 | resilience | BLOCKER | The same missing filter also caused unrequested package-manager queries and output outside the requested scope. |

Correction applied in `b786349`: the filter lives in `UpdateSnapshot::only`, so the pending count
and the verdict speak only for the integrations asked about, plus a CLI regression test.
67 diff lines against a 200-line budget.

**The correction plan could not be captured.** The `correction_plan_required` slot rejects the
binding STATUS itself issued (`received 9024c1f…` vs expected `9fd5dc0…`) after three attempts:
serialized form, object form, and the pre-correction candidate tree. No provider token was
invented and no slot was replayed. The lineage therefore stays in `correction_required`: it did
not approve this candidate and it burned nothing. Delivery is not authorized by review.

### Second lineage, corrected candidate

`review-7299d09fb3d61858` reviewed the fixed tree. Same 3 lenses plus refuter. Four findings, all
introduced by the first correction:

| ID | Lens | Severity | Finding |
| --- | --- | --- | --- |
| R2-001 | readability | CRITICAL | The restricted export filtered the *output* of a full sweep, so `--print-updates --adapter cargo` still ran every integration's commands and merely discarded the rest. |
| R3-001 | reliability | CRITICAL | Same defect, plus: an unknown adapter id filtered to an empty snapshot whose verdict was `up_to_date: true`, although nothing had been asked. |
| R4-001 | resilience | BLOCKER | Same defect, with the cost named: unrelated flatpak network work and its 120-second timeout. |
| R4-003 | resilience | CRITICAL | The flatpak parser dropped the `installation` column, so one ref installed for user and system became one indistinguishable row and acting on it could update an installation nobody chose. |

Corrected in `ce23642`: the restriction happens before the query, an unknown id is an error, the
flatpak scope is kept and named, and the screen refuses to act when the inventory recorded that
identity twice. 160 diff lines against the 200-line budget, 308 + 6 tests green.

**The same correction-plan rejection reproduced** on this lineage and its own request hash
(`received 2d5f17f…` vs expected `3fb2e51…`). Two independent lineages failing identically
establish a provider defect in that slot, not a caller mistake; no further attempt was made.

Verified against the host: `--print-updates --adapter pacman` reports pacman alone (7 pending)
and consults nothing else; `--adapter nope` exits 1 with `no integration with the id 'nope' is
registered` and prints nothing.

### Third lineage, after the second correction

`review-daa67e88eb99cbe7` reviewed the tree with both corrections. Three findings, all handled in
`3147324`:

| ID | Lens | Severity | Finding |
| --- | --- | --- | --- |
| R3-001 | reliability | CRITICAL | The three print modes each end the run, so `--print-inventory --print-updates` honoured only the inventory and hid the updates request, and `--print-updates --print-plan` hid the plan. The collision predates this branch. |
| R4-002 | resilience | CRITICAL | The same defect from the resilience side. |
| R4-001 | resilience | CRITICAL | The flatpak adapter warned about and dropped unreadable rows without counting them, so a listing whose rows all failed yielded an empty `updates` beside an empty `undetermined` — which reads as "up to date" from an unusable answer. |

Fix: a clap-level conflict covering every print-mode pair, and unreadable rows now keep the
report inconclusive and say how many there were. 53 diff lines; 309 + 7 tests green.

**The correction-plan rejection reproduced a third time**, on a third lineage, with the tree
untouched and a never-attempted slot (`received 514149a…` vs expected `fc0ce22…`). Three
independent reproductions settle it: the slot rejects its own issued binding, so no lineage on
this provider build can record a correction and none can reach approval. The review loop stops
here rather than spending more model runs against a gate that cannot close.

## Disposition

The human stopped the review loop here, explicitly, after the third reproduction: no further
review is started on this branch, and the corrections are neither re-reviewed nor reopened. The
reason is structural rather than a judgement on the findings — every correction produced a real,
useful defect, but the provider's correction-plan slot cannot register one, so **no lineage on
this build can reach approval**. Spending more model runs could not change that outcome.

What this means for delivery, stated plainly: the branch is verified by its own evidence
(309 + 7 tests, clippy and fmt clean, a real run on the host, and a differential check against
`e3c6da8`), and it carries **no review approval**. Anyone merging it should know that the review
gate was unavailable, not passed.

## Log

**L1** (petición original, verbatim):

> Pregunta no hagas codigo. Es posible hacer que la app obtenga que app tienen updates y aplicarlos desde la misma usando el comando o manejador de paquetes con el que esta instalado?

**L2** (verbatim):

> Implementalo, crea una rama para evitar algun problema esto permitira que si la nueva feature implemetada no funciona podamos volver a la versión funcional

**L3** (evidencia, máquina de desarrollo, 2025): `checkupdates v1.13.1` presente en
`/usr/bin/checkupdates`; `yay` en `/usr/bin/yay` y `yay -Qua` imprime
`cleecode-bin 0.30.2-1 -> 0.30.3-1 [2d18h]`; `pacman -Qu` imprime vacío con la base local sin
sincronizar, lo que confirma que no sirve como fuente principal; `flatpak` **no** está
instalado en esta máquina, por lo que el adaptador flatpak solo puede validarse con fixtures.

**L4** (decisión de arquitectura): la vista de actualizaciones consulta bajo demanda al abrirse,
nunca durante el arranque: `flatpak remote-ls` y `checkupdates` tocan la red o la base de datos
y no deben costar tiempo en cada carga del inventario.

**L5** (review nativa): halló un defecto real — `--print-updates` ignoraba `--adapter`, el mismo
filtro que `--print-inventory` sí respeta. Corregido y cubierto con test. El plan de corrección
no se pudo registrar por un desajuste de binding del proveedor; la lineage quedó en
`correction_required`, sin aprobar y sin quemar autoridad.
