# Local Worktree (Optics Development)

Unframed is developed in two Git worktrees of the same repository: a primary
worktree on `main` that is always canonical, and a linked worktree on `local`
(`../unframed-local`) that is free to build against unpublished sibling-repository
state in `../optics`.

Contributors who change only Unframed do not need a local worktree; they can build
directly from `main` following the [Build & Run Guide](build-and-run.md).

---

## Why a Local Worktree

When an Unframed feature requires a matching change in **Optics** (`../optics`),
working directly on `main` creates four conflicts:

1. **`main` pins a published Optics tag.** `Cargo.toml` depends on an immutable
   Git tag of `ming2k/optics`, and release/CI builds run with `--locked`.
   Unpublished Optics changes are invisible to that build.
2. **Local `[patch]` overrides must never land on `main`.** Redirecting Optics
   crates to `../optics/crates/*` rewrites `Cargo.lock` with local paths. If
   either the patch or that lockfile reaches `main`, `main` stops building
   anywhere except your machine.
3. **Production links statically; iteration wants shared libraries.** `main`
   enables `features = ["static"]` on Optics dependencies so shipped binaries
   embed `liboptics_*.a` archives with no runtime SONAME dependency. During
   local iteration, dynamically linking `../optics/build` via `rpath` lets a
   `meson compile` take effect immediately without relinking Rust.
4. **Both graphs are needed side by side.** You still need a clean canonical
   tree for verification, promotion, and releases while local work is in flight.

A linked Git worktree shares one object store, refs, and hooks, while isolating
the working tree, `.cargo/config.toml`, `Cargo.lock`, and `target/`.

---

## Architecture & Invariants

| Concern | Primary worktree (`main`) | Development worktree (`local`) |
| :--- | :--- | :--- |
| **Directory** | `../unframed/` | `../unframed-local/` |
| **Branch** | `main` | `local` |
| **`Cargo.toml`** | Identical across both branches (`git` tag + `features = ["static"]`) | Same |
| **Rust bindings** | Tagged `ming2k/optics` Git source | Sibling `../optics/crates/*` via `[patch]` |
| **`Cargo.lock`** | Canonical, tagged, committed | Worktree-local, never committed |
| **Cargo config** | `.cargo/config.toml` absent | Copied from [`.cargo/optics-local.toml`](../../.cargo/optics-local.toml) |
| **Native linkage** | Static `liboptics_*.a` archives (default `static` feature) | Shared `../optics/build/` via `[env] OPTICS_DYNAMIC = "1"` + `rpath` |
| **Target cache** | Primary `target/` | Worktree-local `target/` |

### Core Invariants

1. **Identical Manifests, Worktree-Local Overrides**: `main` and `local` never
   diverge on `Cargo.toml` link settings. Only `unframed-local`'s untracked
   `.cargo/config.toml` overrides the mode with `[patch]` and `OPTICS_DYNAMIC = "1"`.
2. **Optics Upstream First**: `main` must depend solely on an immutable,
   publicly tagged Optics release — never on local or uncommitted Optics state.
3. **Always-Buildable Main (Atomic Promotion)**: Every commit on `main` must
   build independently with `cargo check --locked`. Feature code, any Optics tag
   bump in `Cargo.toml`, and the regenerated canonical `Cargo.lock` land
   together in one atomic squash commit.
4. **Target Directory Isolation**: Keep separate `target/` directories per
   worktree; do not share `CARGO_TARGET_DIR` across canonical and patched trees.

---

## Workspace Setup

Place the repositories under a common parent directory:

```text
projects/
├── unframed/       # Primary worktree on main (canonical, static Optics)
├── unframed-local/   # Linked worktree on local (local patch, dynamic Optics)
└── optics/         # Sibling Optics checkout
```

1. **Create the linked worktree** from `projects/unframed/`:
   ```bash
   git worktree add -b local ../unframed-local main
   ```
2. **Enable local Optics mode and hooks** inside `projects/unframed-local/`:
   ```bash
   cd ../unframed-local
   cp .cargo/optics-local.toml .cargo/config.toml
   git config core.hooksPath .githooks
   ```
   [`.cargo/optics-local.toml`](../../.cargo/optics-local.toml) redirects all
   Optics crates (`optics-app{,-sys}`, `optics-window{,-sys}`, `optics-ui{,-sys}`,
   `optics-gfx{,-sys}`, and `optics-build`) to `../optics/crates/*` and sets
   `OPTICS_SOURCE_DIR`, `OPTICS_BUILD_DIR`, and `OPTICS_DYNAMIC = "1"`.
3. **Build Optics and resolve the local graph**:
   ```bash
   meson setup ../optics/build ../optics -Dtests=false -Dbuildtype=debugoptimized  # first time only
   meson compile -C ../optics/build
   cargo check
   cargo tree -i optics-app   # confirm path points to ../optics/crates/optics-app
   ```

---

## Daily Development (`unframed-local`)

Run day-to-day commands inside `projects/unframed-local/`:

```bash
# Recompile Optics after C or shader edits (zero Rust relink when headers are unchanged):
meson compile -C ../optics/build

# Build, lint, test, and run against shared libraries in ../optics/build:
cargo check
cargo clippy --all-targets
cargo test --all-targets
cargo run -- -d samples

# After ../optics bumps its workspace version ahead of Cargo.toml:
cargo update -p optics-app -p optics-app-sys -p optics-window -p optics-window-sys \
  -p optics-ui -p optics-ui-sys -p optics-gfx -p optics-gfx-sys -p optics-build

# Verify the production static closure inside local on demand:
OPTICS_DYNAMIC=0 cargo build
```

Leave the locally patched `Cargo.lock` unstaged when committing on `local`. Never
bypass the hook with `--no-verify` — [`.githooks/pre-commit`](../../.githooks/pre-commit)
is strictly read-only and refuses commits that stage `Cargo.lock` or
`.cargo/config.toml`.

---

## Feature-Level Atomic Promotion to `main`

`local` holds fine-grained WIP commits built against local Optics; `main` holds
curated, individually buildable atomic commits. Never fast-forward `main` onto
`local`.

### 1. Publish the Optics Tag First (if Optics changed)

In `projects/optics/`:

```bash
cd ../optics
git checkout main && git pull --ff-only
git tag -v vX.Y.Z || git tag -a vX.Y.Z -m "vX.Y.Z"
git push origin vX.Y.Z
meson compile -C build
```

### 2. Squash, Re-pin, Verify, and Commit on `main`

In `projects/unframed/` (primary worktree, no `.cargo/config.toml`):

```bash
cd ../unframed
git pull --ff-only

# Squash local changes into the staging area (do not commit yet):
git merge --squash local

# If Optics was bumped, update the tag in Cargo.toml, then regenerate canonical Cargo.lock:
OPTICS_SOURCE_DIR="$PWD/../optics" OPTICS_BUILD_DIR="$PWD/../optics/build" cargo check

# Confirm remote Git resolution (no local ../optics paths):
cargo tree -i optics-app

# Full locked static verification (omit OPTICS_* if matching Optics is installed system-wide):
OPTICS_SOURCE_DIR="$PWD/../optics" OPTICS_BUILD_DIR="$PWD/../optics/build" cargo check --locked
OPTICS_SOURCE_DIR="$PWD/../optics" OPTICS_BUILD_DIR="$PWD/../optics/build" cargo clippy --locked --all-targets
OPTICS_SOURCE_DIR="$PWD/../optics" OPTICS_BUILD_DIR="$PWD/../optics/build" cargo test --locked --all-targets
OPTICS_SOURCE_DIR="$PWD/../optics" OPTICS_BUILD_DIR="$PWD/../optics/build" cargo build --locked --release

# Single atomic promotion commit:
git commit -m "feat(<scope>): <summary>

Adopt Optics vX.Y.Z."
git push origin main
```

For production installation from `main`, run [`scripts/install.sh`](../../scripts/install.sh):
it compiles release static archives in `../optics/build-static-release`, builds
release binaries with `OPTICS_STATIC=1` and `--locked`, and runs `readelf`
checks to reject any shared Optics dependency or non-system `RPATH` before
installing.

### 3. Reset `local` onto `main`

Because `local`'s changes now live inside the squash commit on `main`, reset
rather than rebase (`unframed-local/.cargo/config.toml` stays untouched):

```bash
cd ../unframed-local
git reset --hard main
cargo check   # regenerates the local patched Cargo.lock
```

---

## Release Tagging

When cutting an Unframed release (`vX.Y.Z`) on `main`:

```bash
cd ../unframed
# Update package.version in Cargo.toml, then verify:
OPTICS_SOURCE_DIR="$PWD/../optics" OPTICS_BUILD_DIR="$PWD/../optics/build" cargo check --locked
git add Cargo.toml Cargo.lock
git commit -m "release(unframed): bump version to vX.Y.Z"
git tag -a vX.Y.Z -m "vX.Y.Z"
git push origin main --follow-tags
```

Then resynchronize `unframed-local` with `git reset --hard main && cargo check`.

---

## Git Hook Guard & Maintenance

[`.githooks/pre-commit`](../../.githooks/pre-commit) is strictly read-only and
switches behavior based on whether `.cargo/config.toml` contains
`[patch."https://github.com/ming2k/optics"]`:

- **Always**: refuses a staged `.cargo/config.toml`.
- **Local Optics mode (`unframed-local/`)**: refuses staged `Cargo.lock` changes
  and release-shaped version bumps in `Cargo.toml`.
- **Canonical mode (`unframed/`)**: validates `cargo metadata --locked` whenever
  `Cargo.toml` or `Cargo.lock` is staged.

### Rebasing Unpromoted `local` Work When `main` Advances

```bash
cd ../unframed && git pull --ff-only
cd ../unframed-local
git restore Cargo.lock
git rebase main
cargo check
```

### Recovering Canonical State

If a worktree's `Cargo.lock` is accidentally polluted by local paths:

```bash
rm -f .cargo/config.toml
git restore Cargo.lock
cargo check --locked
```
