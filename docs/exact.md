# Exact in PMail: limits and traps

What Exact did here that its docs do not make obvious. Exact's own list is `.exact/checkout/docs/agent-pitfalls.md`;
this one holds only what PMail ran into. A trap that is a bug in Exact gets a `bun exact.mjs feedback note` and,
when worth fixing, an issue or pull request upstream (in English).

## Checking quickly

- `./exact.mjs contract build app.contract --errors-only` checks every Contract file in seconds; run it before the
  native build.
- Screenshots without a window: `./exact.mjs agent linux --size 1440x900 "clock data" "clock settle" "screenshot
  /tmp/a.png" "tap <testId>" ...`. It refuses a stale binary: run `./exact.mjs linux` first.
- After pulling `../exact`, run `./exact.mjs update`: `exact.mjs` pins the checkout's commit.

## Contract files

- The root component must be the first component in `app.contract` (`analyze-root-props`).
- Each file names every shape, function, style and keyframes it uses on its `use` lines, keyframes named inside an
  `animation` string included. `./exact.mjs contract fmt --uses app.contract` writes the missing lines.
- Fonts are app-wide: declare them once, in `app.contract`.

## Styling

- `:hover` takes only colours, shadow, opacity and scale, and only `scale` animates; on Linux hover does not change
  the text colour. Pair a hover colour with a spring on `scale` for a visible response.
- A conditional `class=(on ? A : B)` needs the same `:hover` (and focus) rows on both arms (`lower-state-class`):
  put what differs outside the state blocks.
- A native `list` row accepts only `:active`, so the message list is a `scroll` with a `for` of
  `button appearance="none"`.
- Every literal colour warns `lower-colour-one-scheme` (about 90 today). Expected until dark mode, which will need
  `light-dark()` or a theme.

## Performance

- `backdrop-filter` is the most expensive thing on the painted hosts (Linux, Windows, Android). The GPU painter
  renders the scene so far, reads the whole frame back to the CPU, blurs the patch there and uploads the frame
  again, once per element (`host/painted/src/gpu/backdrop.rs`). Measured on 2026-12-12 with `EXACT_SMOKE=1`,
  2553x1376 on an RTX 3070 Ti: about 10 glass elements took a frame from 4.4 ms to 64 ms. PMail uses no
  `backdrop-filter`; translucent fills give the glass look. A GPU blur in Exact is a pull request candidate.
- A hidden window (another workspace) keeps the CPU painter until it is shown: measure a visible window, or
  headless with `EXACT_SMOKE=1 EXACT_PAINTER=gpu EXACT_SIZE=WxH EXACT_SCALE=n`, which prints each phase's time.
- `EXACT_PLAN=<file.plan>` boots another plan on the same binary: build a variant with
  `./exact.mjs contract build <copy>/app.contract -o <file.plan>` to measure a change without rebuilding.

## Motion and tests

- A node with `-exact-exit-animation` stays in the tree until the animation ends: a test advances the clock
  (`clock +600`) before `expect tree missing`.
- To replay an entrance for a new value (a second toast), key a one-item `for`: `for s in [seq].filter(x => show)
  key=s`.
- In-page `sharedElement` (an element flying between places) does not run on Linux or Windows.

## Focus and keys

- Buttons inside a panel under a field take `retainFocus=true tabindex=-1`; otherwise the press blurs the field and
  the panel closes under the pointer.
- `key=` on the root hears keys only while the focus is inside the window; Linux has no global shortcuts.

## Linux window

- The window is opaque (`host/linux/src/window.rs` asks for no transparency), so nothing behind it shows through:
  a blur could only ever blur the app's own background. This is a pull request candidate.
- A visible window paints with the GPU (vello over Vulkan) and still presents through `softbuffer`: every frame is
  read back from the GPU and copied into the window's shared-memory buffer (about 3 ms at 2553x1376).
- A `canvas surface=` (the compose editor) draws only when `EXACT_GPU_RENDER=1` is set
  (`host/painted/src/surfaces.rs`); without it the canvas stays flat, takes no clicks and lets what is behind it
  show. The Windows host sets it itself; the Linux host does not, so the `.desktop` file needs
  `Exec=env EXACT_GPU_RENDER=1 <binary>`. This is a pull request candidate.
- Fonts and other assets are read relative to the working directory: start the binary from the repository's root
  (`Path=` in the `.desktop` file). From elsewhere every declared font fails (`[Fonts] font.registration.failed`)
  and the app falls back to a system face.
- Native controls (checkbox, radio, `select`) draw in the system's scheme: under a dark desktop theme an unchecked
  radio is a black disc on PMail's white panel. PMail is light only until it has a dark theme, so its root holds
  `color-scheme="light"`.
- The pointer over a text field stays the arrow: the host shows the I-beam only for an explicit `cursor="text"`,
  where a browser shows it by itself. Every field and the compose canvas set it. Links inside a frame do get the
  hand. This is a pull request candidate.
- A confirmation (`dialog role="alertdialog"`) is drawn by the host with its own look and ignores
  `buttonStyle="filled"` for its default button.
- Linux draws no tooltip: HTML's `title` reaches the accessibility tree there but shows nothing on hover, where
  Windows, macOS and the web show it. Every button still carries one. This is a pull request candidate.
- `every(ms, …)` takes only a literal; an interval the person sets (minutes between checks) is an `after(expr, …)`
  task keyed by a counter the action it calls increments.
- `answer source X with …` as a step answers anew and its readers ask again at once: a timer that refreshes a
  resource is tested through the state its action changes, not through a second answer.
- The `.desktop` file `bun exact.mjs linux` writes has no `Icon=` line, though `app.json` lists the icons: on
  Wayland the dock and the launcher take the icon only from that file, so the app shows a generic one. Install
  `assets/icon/` into `~/.local/share/icons/hicolor/<size>/apps/dev.wsjunior.pmail.png` and add
  `Icon=dev.wsjunior.pmail`. This is a pull request candidate.

## Frames (iframe) on Linux

- WPE WebKit paints the frame on its own time: a drive shows it only after `clock +3000 real`, and a screenshot
  taken right after `clock settle` shows an empty box.
- The drive's taps (`tap <id> at x y`, `tap app at x y`) do not reach the frame's guest. Test a click inside a
  message in a real window: a headless sway (`WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 sway`) with a virtual
  pointer that stays alive (`wlrctl` creates and drops one per call, and the seat loses its pointer in between).
- A sandboxed guest's `parent.postMessage(text, '*')` reaches the frame's `message=` action, and `openURL` runs
  `gio open` (else `xdg-open`) from the login shell's `PATH`.

## Clipboard and files

- A `ClipboardEvent` has `text` and `files`, never HTML, on any host. The Linux host fills only `text`: an image
  copied from another app does not arrive as a file, and the driver refuses `type <id> paste --file` and
  `--image` there. PMail reads the HTML itself on Linux (`gpu/src/clipboard.rs`); a pasted image works on Linux
  only as a drop. HTML in the event, and the Linux host's pasted images, are pull request candidates.
- A dropped or pasted file is a `doc:` path a data source reads with `storage::request("fs.readFile", …)` under the
  grant `fs.read doc:/`. The data crate takes `exact-data.workspace = true` (the generated workspace adds it) and
  `serde_json = "1"`.
- A resource whose `when` is false asks nothing, and `current(name)` is false until the answer for the current
  arguments arrives: a task on `current(name)` sees each answer once its arguments change.

## Child processes

- `@exact/child-process` is the way out of data code on desktop: a Rust source answers
  `Answer::Later(exact_data::process::exec_file(...))` and reads `exec_reply` in `parse`. Linux and macOS only;
  Windows, Android, iOS and the web refuse every name.
- `maxBuffer` takes 1 byte to 16 MiB, but the request's ceiling is twice `maxBuffer` in base64 plus 64 KiB
  (`data/src/process.rs` in Exact), and the host reserves twice that against the independent lane's 68 MiB: above
  about 13 MiB it is refused before the program runs (`fulfil … refused: This request needs …`). PMail asks 12 MiB
  for a message's page and 4 MiB elsewhere. A limit the API accepts and the host refuses is a pull request candidate.
- Two one-shots never run at once: the host shares 64 MiB between running one-shots (`admit_one_shot` in
  `host/executor/src/process.rs`) and charges each more than that, so one asked while another runs is refused at
  once, before it starts (`Refused: … one-shot child process bytes requested`), not queued. `pmail-data` asks it
  again from `parse` with `Request::due(store.clock_ms() + 400)`; only `NotFound` (no program) means the sample.
- A resource keeps its previous value while asked again: `page` still holds the message before until the next one's
  answer lands, so the reader shows it only when `not pending(page)`.
- Under the agent a `path:` program runs only when the drive names it: `--process path:pmail-ews=real`, a file that
  runs in its place (a read-only wrapper that drops `act` and `send` lets a drive read the real account) or a
  `script:` JSON. Unnamed, the request is refused and `parse` sees a failed outcome. The test runner's
  `tap … drag to` moves the pointer but starts no drag on Linux: `expect drag "<id>" has "text/plain" == …` checks
  what a row carries, and the drop is proven by real input.
- Outside the agent a `path:` program is found on the login shell's `PATH`, not the launching process's: a wrapper
  put first on `PATH` for one launch is not used.
- The agent sets `TZ` to its own time zone (UTC by default), and a child inherits it: times a child formats come out
  in UTC under a drive, in the system's zone in a real launch.
- A write is a `mutation` (`send m = source(args)`): `queue` keeps the order of writes made one after the other,
  `refreshes res` asks a resource again when the reply lands, and its `then` action may not send the same mutation
  (`analyze-then-self-send`), not even through an action it calls. A test reads what was sent with
  `expect sent <source>.<index>`, and `refresh res` in an action asks a resource again.
- Every crate beside `app.json` joins a generated workspace, a helper binary too; a crate that adds dependencies
  exact2's lock lacks needs the app's own `Cargo.lock`, written by `bun exact.mjs lock`.

## Build-time checks

- `bake-scroll-unbounded` fails the build when a `scroll` holds only a child of `height="100%"` (an empty state):
  put the placeholder beside the scroll, absolutely positioned, not inside it. A resource that answers
  `Answer::Later` is unbaked, so the bake draws its loading state, which may be a layout the sample never showed.
