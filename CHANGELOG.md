# Changelog

Every notable change, grouped by kind. This project follows [Semantic
Versioning](https://semver.org/): the version lives in `Cargo.toml`, the tag is `vX.Y.Z`,
and the rules for bumping it are in [`docs/versioning.md`](docs/versioning.md).

## [0.5.0] — pending updates, reported instead of guessed

### Added

- **Pending updates are reported, not guessed**: `U` opens a view that asks every
  integration what has a newer version — `checkupdates` with `pacman -Qu` as the fallback
  for pacman, `<helper> -Qua` for the AUR, `flatpak remote-ls --updates` for flatpak — and
  `--print-updates` prints the same answer as JSON. A source that cannot answer appears
  under `NOT DETERMINED` with its own reason instead of being left out, so an empty list
  only ever means "asked and nothing pending", and "up to date" is printed only when every
  source answered. pacman and AUR rows are labelled `whole system`: Arch does not support
  partial upgrades, so applying them is the separate operation that is still pending.
- `--adapter ID` restricts `--print-updates` the way it already restricted
  `--print-inventory`, and it restricts the *query*: a scoped export runs that integration's
  command and no other, so asking about pacman no longer waits on flatpak.

### Changed

- The three print modes are mutually exclusive and say so. Each one ends the run, so
  `--print-inventory --print-updates` used to print whichever came first and silently drop
  the other request; it is now refused. This also closes the older
  `--print-inventory`/`--print-plan` collision, which had the same silent failure.
- An `--adapter` id that no integration carries is now an error that prints nothing, instead
  of an empty answer that reads as "nothing pending".
- A flatpak update row records its installation scope, and the view refuses to act when one
  ref is installed twice, rather than choosing an installation nobody picked.
- Rows that could not be read keep the flatpak report inconclusive and say how many there
  were, so a changed column layout cannot make an unusable answer look current.

## [0.4.0] — privileged removal and the pull-request gate

### Added

- **Privileged removal asks for the root password**: a removal whose plan needs root now runs
  as `sudo -- <program> <argv verbatim>`. The terminal is handed to `sudo` for exactly the
  confirmed command, so the prompt is visible; the interface still refuses to run as root and
  never prompts for, reads or stores a password. A helper that asks for itself (`yay`,
  `paru`) is never wrapped in `sudo`, because handing a build helper root is not the same as
  letting it ask.
- The preview and the operation history show the argv that actually runs, `sudo -- …`
  included, instead of a command the machine would refuse.
- The README carries a command line reference, and the updates section describes what
  `--check-update` and `--update` really do.

### Changed

- A privileged program, and `sudo` itself, resolve only from `/usr/bin`, `/bin`, `/usr/sbin`
  and `/sbin`, in that order, and from nowhere else — never from `PATH`, and never from a
  directory added with `--extra-search-path`, which the user running the interface can write
  to. A privileged program the system directories do not provide is **refused** instead of
  being elevated, and a missing `sudo` is reported as not found rather than quietly running
  the command unprivileged. Unprivileged commands still resolve through the search path, as
  before.
- `--print-plan` JSON is unchanged: whether a command elevates is decided in memory and is
  never serialized.
- `main` is protected by the pipeline rather than by an approval. A pull request needs a
  green `ci` run, a branch up to date with `main` and every conversation resolved, and
  `enforce_admins` makes the same rules bind the maintainer. GitHub forbids approving your
  own pull request, so with one maintainer a required approval would freeze every change of
  theirs; `CODEOWNERS` still requests the maintainer as reviewer on every pull request.
- `protect-main.sh` keeps a pull request required — `required_pull_request_reviews` with a
  count of zero, which is what refuses a direct push — and refuses to report success when the
  applied rule would not require one.
- Actions in the workflows are pinned by commit SHA, with `dependabot.yml` keeping the pins
  fresh.

### Fixed

- A privileged removal (`pacman -R`, an AUR removal, a system flatpak) no longer runs
  unprivileged and reports the package manager's refusal: the plan already marked those
  commands as needing root, but nothing acted on the mark.

## [0.3.0] — update checks, verified updates and release workflow

### Added

- **Update check** (`--check-update`, and `check_for_updates = true` in the configuration):
  reads the release API once and says whether a newer version exists. Off by default, uses
  `curl`, HTTPS only, with a deadline; a failed check goes to the log and never to the screen.
- **Verified update** (`--update --yes`): downloads the published binary, requires the
  release's `SHA256SUMS`, verifies the hash, and swaps the binary with an atomic rename. A
  missing checksum or a mismatch stops before anything is written over the installed binary.
  Downloaded content is never executed.
- **Release workflow**: a `v*` tag builds the binary, publishes `SHA256SUMS`, refuses a tag
  that disagrees with `Cargo.toml`, and creates the GitHub release.

## [0.2.0] — themes, cleanup and packaging

### Added

- **Themes**: six palettes (`zelda`, `cyberpunk`, `rei`, `monokai`, `matrix`, `cviper`) plus
  a `default` that keeps the terminal's own colours, a selector window (`t`) with live
  preview, and support for user theme files in `~/.config/omarchy-control-center/themes/`.
  A rejected theme file is reported with the exact field, never silently ignored.
- **Quarantine cleanup** (`C`, `V`): leftovers nobody owns are moved into a quarantine area
  that records their original path, so a restore is a real operation; purging is a separate,
  explicit step. Omarchy plugin removal backups and Hyprland backup copies are reclaimable.
- **Omarchy shell plugins** (`omarchy plugin list --json`): list, detail and removal of
  third-party plugins through Omarchy's own manager, with the plan stating whether the
  manager deletes the clone or moves a plain directory aside.
- **Etapa 5 integrations**: lazy.nvim, Zsh, Hyprland inspection, systemd services, Cargo
  tools, Python tools (uv/pipx) and fonts/themes/icon themes.
- **Installer** (`install.sh`): builds, installs, verifies, adds the `control-center` short
  name, offers to place the prefix on `PATH` with a marked block, and installs the Omarchy
  bar widget. `--dry-run`, `--uninstall` and `--purge-state` included.
- **Omarchy bar widget** (`omarchy-plugin/`): a bar button that opens the control center or
  its installation instructions.
- **CI**: formatting, lints and the full suite on every push and pull request.
- **Branch protection as code**: `scripts/protect-main.sh` re-applies the `main` rules,
  including the required `ci` check, and refuses when its prerequisites are missing.
- **Documentation**: architecture, adapters, security, maintenance, roadmap, contributing,
  and screenshots generated from the real renderer.

### Changed

- `--read-only` now refuses `--print-plan` before reading the inventory, so the answer no
  longer depends on what happens to be installed.
- The draw loop never walks the filesystem: cleanup sizes are measured once when the view
  opens.

### Fixed

- Font rows are collapsed per file: fontconfig lists one row per style and language variant,
  which produced duplicate identities (`84` on the reference machine).
- Hyprland comment stripping is quote-aware, so `".../fix-ultrawide-mode --now"` is not
  truncated at `--`.
- A lazy-install shim (`uv` behind mise) is refused instead of executed: running it installs
  the tool as a side effect.
- The test suite no longer depends on the ambient `PATH` or on a package manager.

## [0.1.0] — first published version

The initial published state: pacman, AUR and flatpak inventories, Omarchy plugins, operation
plans with a typed confirmation and drift detection, controlled removal, read-only mode, and
the operation history.
