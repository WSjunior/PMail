<!-- exact:begin (exact new writes this block; bun exact.mjs update rewrites it) -->
# pmail: an Exact app

Run `bun exact.mjs --help` first to create `.exact/checkout`; set `EXACT=<checkout>` if needed.

`app.contract` is the view, `data/src/lib.rs` the data module (Rust), `app.test.contract` the tests, `app.json`
the manifest: set `app.name` and `app.id` before building. The app uses Exact at
`.exact/checkout` by path (`EXACT` overrides it).

Its data module's guide is .exact/checkout/docs/reference.md, "Rust data sources". .exact/checkout/docs/start-here-site.md (a site) or
.exact/checkout/docs/start-here.md is the only required reading. `bun exact.mjs contract vocab <name>` answers a
name (none: the card); `bun exact.mjs docs <heading words>` a guide's
section. Run `bun exact.mjs verify` when the features work, and `verify ios|android` at the end for a
phone app. When an iPhone app is ready to try, run `bun exact.mjs share` and send its link;
repeat for each change the person should see. `bun exact.mjs help` lists the verbs, including
app.json's `"commands"`.
To look at your changes in the native app, keep `bun exact.mjs dev --ios` (or `--android`, `--mac`)
running: a saved Contract or TypeScript change reloads the running app in place, in seconds, keeping
its state where it can. Its first run takes a few minutes. Rebuild with that platform's `--run` only
when native code changed.
`bun exact.mjs update` refreshes files. Native verbs (`ios`, `mac`, `linux`, `android`, `windows`)
name their platform in app.json on first use and build in a generated workspace;
`update --without <platform>` stops shipping it.
`bun .exact/checkout/scripts/exact.mjs setup --check` names what a native build lacks (`--platform ios --device` for a phone's: `share`, `ios --device`).

Generated, so don't edit: `exact.mjs` and this block.

## Feedback (required)

When a doc was wrong or missing, a workaround was needed, something took several tries or a
command confused you, record it: `bun exact.mjs feedback note "<what happened>"`. It attaches
exact2's commit and the last exit code, never output or code. `bun exact.mjs feedback status` says
whether notes are sent and whether to keep a diary; under `never`, skip all of this.
<!-- exact:end -->

## Language

Everything versioned is in English: code, identifiers, comments, docs, commits and pull requests (PMail is open
source and its fixes go upstream to Exact). Only the app's user-facing text and its sample data are Brazilian
Portuguese.

## Layout

- `app.contract`: the root screen only (state, actions, page). `ui/`: one component per file, with the shapes and
  filter rules in `ui/model.contract` and styles and motion in `ui/theme.contract`.
- `core/` (`pmail-core`): the mail model, with no Exact and no I/O. A mail source (the sample today, IMAP next)
  builds its types.
- `data/` (`pmail-data`): the Exact adapter. It answers the view's sources, maps the model onto the generated
  shapes (`view.rs`) and holds the sample. It depends on `core`, never the other way.
- Exact finds app crates only directly beside `app.json`, each with `package.workspace = "../.exact/shells"`: a new
  crate is a new top-level folder, not `crates/<name>`.

## Rust

- The workspace is generated, so it has no `[workspace.lints]`: every crate repeats `data/`'s `[lints]` table,
  `clippy.toml` and `rustfmt.toml`.
- Silence a lint with `#[expect(lint)]` and a comment saying why. The exception is the generated `shapes` module,
  which keeps `allow`: which lints fire there depends on the shapes, and an unfulfilled `expect` warns.
- Errors are `thiserror` enums propagated with `?`; `unwrap` and `expect` only in tests and build scripts.

## Building and checking

Exact pins the stable Rust in `rust-toolchain.toml` and rewrites it and `.cargo/config.toml` on every build, so
there is no nightly or custom linker here. Before committing:

```sh
./exact.mjs linux && ./exact.mjs test linux
cargo +1.100.1 fmt --manifest-path data/Cargo.toml --check
cargo +1.100.1 fmt --manifest-path core/Cargo.toml --check
cargo +1.100.1 clippy --manifest-path .exact/shells/Cargo.toml -p pmail-core -p pmail-data --all-targets -- -D warnings
cargo +1.100.1 test --manifest-path .exact/shells/Cargo.toml -p pmail-core -p pmail-data
```

On Linux only Wayland on Hyprland matters: no X11 and no Xvfb.

Before writing Contract, changing the build or blaming Exact for a bug, read `docs/exact.md`: the limits and traps
of Exact found in this repository.

## Pull requests to Exact

Exact's own process governs every upstream change, strictly and without shortcuts. Before writing the fix, read
in the Exact checkout the brief in `CONTRIBUTING.md`, then `AGENTS.md` (its Writing section binds), `rules/RULES.md`
and all of `rules/DEFERRED.md`. Open the pull request only when every point of that brief is met. When one cannot
be met here (a suite that needs macOS or a device, a run the machine cannot hold), stop and ask the user;
disclosing the gap in the description is not a substitute.

Every suite `scripts/affected.mjs` lists for the branch runs and passes on GitHub Actions in the fork before the
pull request opens. Push the branch to the fork, set `TARGET` to it in the `affected` workflow on the fork's
`ci/affected` branch and push that branch: it runs one job per command `affected.mjs` prints, each after the steps
`scripts/async.mjs` runs before it (the app's build before a drive, the lane's web dists before the Cargo and Bun
tests). The workflow never goes into the pull request. Exact's own `tests.yml` is no substitute: it builds only the
default members and skips most of what `affected.mjs` selects.

Evidence comes before the pull request, and the description carries it:

- the list `affected.mjs --json` printed for the branch, and for each of its commands the job that ran it;
- a link to each run, every job green, run on the commit that is the pull request's head (a new push means new
  runs);
- no suite skipped, retried until it passed, or marked as allowed to fail. A failure is fixed in the change, or
  shown to fail on `origin/main` the same way and reported to the user before anything opens.

What the brief does not say:

- Keep the checkout's `origin` on `expo/exact`: the gate and `scripts/affected.mjs` compare with `origin/main`.
  The fork is the remote `fork`; branch from `origin/main` and push there.
- A change under `host/painted` makes `affected.mjs` select nearly every suite, since almost everything depends
  on `exact-painted`.
- Compiling `exact-painted`'s test target takes over 20 GB of RAM in a single `rustc`: run it with nothing else
  compiling.
- Before writing code for a platform, check which painter draws there: Linux uses the vello GPU painter, Windows
  Ink by default, and Android APKs the Canvas reader, so a vello change never runs on an Android device.
- A performance change carries readings before and after (`EXACT_SMOKE=1 EXACT_PAINTER=gpu EXACT_PLAN=<plan>`,
  three fresh processes each) and screenshots from `exact.mjs agent linux` under `EXACT_PAINTER=gpu`, compared
  pixel by pixel, with a CPU-painter screenshot as the control that shows the comparison can fail.
- Recheck every sentence of the description against the final diff and the measured screen (counts, values,
  which elements were on screen) before sending it.
