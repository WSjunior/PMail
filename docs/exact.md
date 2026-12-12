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
