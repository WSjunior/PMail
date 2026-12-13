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
- `core/` (`pmail-core`): the mail model, with no Exact and no I/O. A mail source (the sample, an Exchange account)
  builds its types.
- `data/` (`pmail-data`): the Exact adapter. It answers the view's sources, maps the model onto the generated
  shapes (`view.rs`) and holds the sample. It depends on `core`, never the other way. Its `mail` source reads a
  folder of the account, `folders` lists the account's own mail folders as a tree, `page` gives the open message's
  HTML as a `data:` URL for the reading pane's sandboxed frame, `act` marks, flags and moves messages (`move:<folder
  id>` too), `folder` creates, renames and deletes a folder, `account` is the saved account (never its password),
  `checkAccount` and `saveAccount` sign in with the server settings' form (on stdin) and save it, and `deliver`
  sends, each by starting `pmail-ews`
  with `@exact/child-process` (`data/src/mail.rs`).
- `ews/` (`pmail-ews`): a helper program that talks to Exchange over EWS with NTLM and prints JSON. Exact's data
  code has only fetch, whose pooled connections cannot carry NTLM's connection-bound handshake, and no socket for
  IMAP or SMTP; the helper is found on the login shell's `PATH` (grant `process.spawn path:pmail-ews`), so Linux and
  macOS only. Its account file and commands are in `ews/src/config.rs` and `ews/src/main.rs`; `body` cleans a
  message's HTML with ammonia and inlines its `cid:` pictures (`ews/src/html.rs`). With no account file, the app
  shows the sample inbox.
- `tray/` (`pmail-tray`): the Linux tray companion, a separate program because an Exact app cannot own a tray icon
  and mail is watched with the window closed. It follows PDesk's tray: `tray-icon` on a tao loop, the left click
  through libayatana-appindicator's `activate` signal (`tray/src/indicator.rs`, the crate's only `unsafe`), no icon
  when that library is missing. A worker thread reads the inbox's newest 25 through `pmail-ews`'s library every
  minute; the first look is a baseline, later ones notify each new unread message over
  `org.freedesktop.Notifications`, and a click opens PMail (`tray/src/open.rs`: `Activate` on the bus name, else
  Hyprland focus by window class, else `gtk-launch`). One per session (a lock under `$XDG_RUNTIME_DIR`);
  `--autostart` writes `~/.config/autostart/dev.wsjunior.pmail.tray.desktop`. Built and installed by hand, as
  `pmail-ews` is.
- `editor/` (`pmail-editor`): the compose editor's document (text, inline styles, paragraphs) and its HTML, with no
  Exact and no GPU.
- `gpu/` (`pmail-gpu`): the GPU module. Its `compose` surface is the message body: parley lays the document out,
  vello draws it, and typing arrives from a hidden textarea in `ui/compose.contract` through `postMessage` (the
  protocol is in `gpu/src/protocol.rs`). It depends on `editor`, never the other way.
- Pictures and formatted paste: a dropped or pasted PNG or JPEG is lent as a `doc:` path, which `data/`'s `picture`
  source reads (grant `fs.read doc:/`) and hands to the canvas as a `data:` URL. Exact's Linux host gives a paste
  plain text only, so on Linux the canvas reads the clipboard's `text/html` itself over wlr data-control
  (`gpu/src/clipboard.rs`) and `editor` reads it into the document; with no HTML, a paste is its plain text.
- Exact finds app crates only directly beside `app.json`: a new crate is a new top-level folder, not
  `crates/<name>`. Host-side crates join `package.workspace = "../.exact/shells"`; `gpu/` and what it links join
  `"../.exact/gpu"`, a separate workspace.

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
cargo +1.100.1 fmt --manifest-path editor/Cargo.toml --check
cargo +1.100.1 fmt --manifest-path gpu/Cargo.toml --check
cargo +1.100.1 fmt --manifest-path tray/Cargo.toml --check
cargo +1.100.1 clippy --manifest-path .exact/shells/Cargo.toml -p pmail-core -p pmail-data -p pmail-tray --all-targets -- -D warnings
cargo +1.100.1 clippy --manifest-path .exact/gpu/Cargo.toml -p pmail-editor -p pmail-gpu --all-targets -- -D warnings
cargo +1.100.1 test --manifest-path .exact/shells/Cargo.toml -p pmail-core -p pmail-data -p pmail-tray
cargo +1.100.1 test --manifest-path .exact/gpu/Cargo.toml -p pmail-editor -p pmail-gpu
```

`pmail-ews` is built with the app's workspace and installed by hand:
`cargo build --release --manifest-path .exact/shells/Cargo.toml -p pmail-ews`, then copy `target/release/pmail-ews`
onto the `PATH` (`~/.local/bin`). An agent drive starts it only when named: `--process path:pmail-ews=real` reads
the real account, and without it the app falls back to the sample. `app.test.contract` fails the `mail` source
for every test and scripts `mail`, `folders`, `page`, `act`, `folder`, `account`, `checkAccount`, `saveAccount` and
`deliver` with `answer source` where a test needs an
account.

On Linux only Wayland on Hyprland matters: no X11 and no Xvfb. The compose canvas draws only under
`EXACT_GPU_RENDER=1`, in a drive (`exact.mjs agent linux`) and in a real launch alike; without it the canvas is flat
and takes no clicks. A drive shows the reading pane's frame only after `clock +3000 real`, and its taps do not reach
the frame: clicks inside a message are tested in a real window in a headless sway with a virtual pointer. A drive reads
dropped files only with a scratch store (`--storage <name>`). To drive a formatted paste without touching the
desktop's clipboard, run a headless sway (`WLR_BACKENDS=headless sway`), put the HTML on its clipboard with
`wl-copy --type text/html` and give the drive its `WAYLAND_DISPLAY`.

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
