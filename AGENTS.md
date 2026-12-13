# PMail

A personal email client in Rust. The desktop window is drawn with GPUI through
[gpui-kit](https://github.com/longbridge/gpui-component); Linux (Wayland) and Windows first, phones later.

## Language

Everything versioned is in English: code, identifiers, comments, docs, commits and pull requests (PMail is open
source). Only the app's user-facing text and its sample data are Brazilian Portuguese.

## Layout

A virtual workspace, one crate per folder in `crates/`:

- `app/` (`pmail-app`, binary `pmail`): the window. `window.rs` holds the state and actions, with the panes in
  `window/` (sidebar, list, reader); `compose.rs` is the compose sheet, `calendar.rs` the week calendar,
  `settings.rs` the settings screen and `prefs.rs` the settings it writes (`settings.json` under the XDG config
  folder). The settings sign in through the `Accounts` trait in `source.rs` (`LocalAccounts` in `accounts.rs` for
  the real files, a fake in the tests); a Google sign-in hands back the URL to open, a wait that ends when the
  browser comes back, and a cancel. `accounts::open` loads every kept account: one is the mailbox itself, two are
  merged by `combined.rs`, which prefixes every id with its account's place (`0:`, `1:`) and routes calls back by it.
  `source.rs` is the `Mailbox` trait the window calls off the UI thread, with `Sample` (in memory, the inbox shown
  with no account and the one the UI tests drive); `exchange.rs` maps it onto `pmail-ews` and `google.rs` onto `pmail-google`. `inbox.rs` builds the
  list's sections, groups, tabs and search, `body.rs` paints a message's HTML, `look.rs` the colours, fonts,
  avatars and capsules, `icons.rs` serves `assets/icons`. `main.rs` only picks the mailbox and opens the window, so
  the UI tests drive the same view.
- `core/` (`pmail-core`): the mail model, with no I/O. A mail source (the sample, an Exchange account) builds its
  types; the app depends on it, never the other way. What every source writes the same way lives here too: the
  cleaned page a message's HTML is shown in (`html.rs`) and the list's dates, sizes and addresses (`mail.rs`).
- `ews/` (`pmail-ews`): Exchange over EWS with NTLM, as a library and as a command that prints JSON. Its account
  file and commands are in `ews/src/config.rs` and `ews/src/main.rs`; `body` cleans a message's HTML with ammonia
  and inlines its `cid:` pictures (`ews/src/html.rs`).
- `google/` (`pmail-google`): a Google account. `oauth.rs` is the installed-app sign-in (PKCE, a loopback port the
  browser returns to); the client comes from `~/.config/pmail/google-client.json` or `PMAIL_GOOGLE_CLIENT_ID` and
  `PMAIL_GOOGLE_CLIENT_SECRET` at build time, never the repository. `auth.rs` refreshes the access token, `store.rs`
  keeps the address in `google.json` and the refresh token in the keyring. `gmail.rs` is IMAP with XOAUTH2: folders
  are labels, found by their special use whatever their language; a message's id is its `Message-ID`, found again
  with `X-GM-RAW "rfc822msgid:…"`, and `steps` plans the commands each action sends from where the message sits.
  `mime.rs` reads heads, pages and attachments with mail-parser, `send.rs` composes replies and forwards as
  Thunderbird quotes them and sends over SMTP, `calendar.rs` maps the Calendar API.
- `tray/` (`pmail-tray`): the Linux tray companion, which watches mail with the window closed. It follows PDesk's
  tray: `tray-icon` on a tao loop, the left click through libayatana-appindicator's `activate` signal
  (`tray/src/indicator.rs`, the workspace's only `unsafe`), no icon when that library is missing. A worker thread
  reads the inbox's newest 25 through `pmail-ews` every minute; the first look is a baseline, later ones notify each
  new unread message over `org.freedesktop.Notifications`, and a click opens PMail (`tray/src/open.rs`). One per
  session (a lock under `$XDG_RUNTIME_DIR`); `--autostart` writes its autostart entry.
- `editor/` (`pmail-editor`): the compose editor's document (text, inline styles, paragraphs) and its HTML, with no
  drawing.

A new crate goes in `crates/<name>/`, inherits `[workspace.package]` and `[lints] workspace = true`, and gets an
entry in `[workspace.dependencies]` when another crate uses it.

## Interface

- Layout follows Apple Mail (the frame, the reader, compose) and Spark (the list: a raised Priority block, then
  Today, Yesterday and Earlier). Account fields, settings, shortcuts and their wording follow Thunderbird.
- Fonts are embedded (`assets/fonts`): Rubik for text, JetBrains Mono for numbers, times and counts. They are
  static weights because GPUI draws a variable font only at its default instance; a new weight is cut from the
  upstream variable font with `fonttools varLib.instancer`.
- A message's body is mail HTML, which needs a browser's layout: `body.rs` lays it out with Blitz and paints it on
  the CPU, off the UI thread, into an image the reader shows. gpui-kit's `TextView` drops the CSS, and a child
  webview embeds only under X11 on Linux. Blitz drops a table cell whose `display` is no longer a cell, so the
  phone rules of responsive mail (`max-width` media queries) are turned off; the root's scroll width misses tables
  that overflow, so the body's width is measured from its boxes. Links are areas over the image, listed while
  painting.
- The window has no title bar of its own: the system draws the frame.

## Rust

- The toolchain is pinned in `rust-toolchain.toml`; lints, `clippy.toml` and `rustfmt.toml` are the workspace's.
- Silence a lint with `#[expect(lint, reason = "...")]`.
- Errors are `thiserror` enums propagated with `?`; `unwrap` and `expect` only in tests and build scripts.

## Building and checking

Before committing:

```sh
cargo +1.100.1 fmt --all --check
cargo +1.100.1 clippy --workspace --all-targets -- -D warnings
cargo nextest run -p <changed crate>
```

UI tests use gpui-kit's harness (`gpui-kit` with `test-support` in `[dev-dependencies]`, `#[gpui_kit::test]`): give
the element an id, `.test_support()` and an `aria_label`, then `window.click(id, cx)` and
`window.find(id).label()`. They run headless (`DISPLAY= WAYLAND_DISPLAY=`). The battery in `app/tests/` (`mail.rs`,
`compose.rs`, `calendar.rs`, `settings.rs`, `folders.rs`) opens the window over a `Sample` on a fixed day through
`tests/common`, with chosen settings (`open_with`; `quick()` sends without the question) and a fake account file,
acts by clicks, keys and typing, and checks the mailbox itself. Time-based behaviour (the read delay, the toast)
advances the fake clock with `cx.executor().advance_clock`, never a real wait. With `test-support`, `.test_support()` changes the element's type:
a helper that returns one names it `gpui_kit::base::ObservedElement<Stateful<Div>>`. GPUI hands a click to every
element under the pointer, so an element drawn over clickable ones calls `.occlude()`. A popup menu is
`deferred(anchored())`; `anchored` is positioned absolutely, so it sits in a zero-height `relative()` box where the
menu should open, or it lands at the top of its container.

On Linux only Wayland on Hyprland matters: no X11 and no Xvfb. To see the real window without touching the desktop,
start a headless sway (`WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 sway`), run `pmail` with its
`WAYLAND_DISPLAY` and take screenshots with `grim`; clicks go through a virtual pointer
(`zwlr_virtual_pointer_v1`).

`pmail-ews` and `pmail-tray` are installed by hand: `cargo build --release -p pmail-ews` (or `-p pmail-tray`), then
copy the binary from `target/release/` onto the `PATH` (`~/.local/bin`).
