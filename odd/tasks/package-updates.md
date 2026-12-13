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
