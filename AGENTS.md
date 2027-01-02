# PMail

A personal email client in Rust. The desktop window is drawn with GPUI through
[gpui-kit](https://github.com/longbridge/gpui-component); Linux (Wayland) and Windows first, phones later.

## Language

Everything versioned is in English: code, identifiers, comments, docs, commits and pull requests (PMail is open
source). Only the app's user-facing text and its sample data are Brazilian Portuguese.

## Git

- `main` takes code only through a pull request with CI green on Linux and Windows, the owner's included: GitHub
  refuses a direct push. Work on a branch, open it with `gh pr create`, wait for `gh pr checks --watch` and merge. No
  one else's approval is needed.
- Merging publishes: every push to `main` runs the `Release` workflow, and installed copies update themselves from it.

## Layout

A virtual workspace, one crate per folder in `crates/`:

Where and how everything is kept, the sync engine and the sign-in flows: [docs/architecture.md](docs/architecture.md).

- `app/` (`pmail-app`, binary `pmail`): two processes, the service and the window ("Two processes" in the
  architecture). `service.rs` is the service (`service/`: its updates and the windows it tells), `shell.rs` the window's
  process, `link.rs` what joins them over the socket of `instance.rs`, and `wire.rs` the traits of `source.rs` as
  calls: a method added to one of those traits goes in its list there. `window.rs` holds the state and actions, with the panes in
  `window/` (rail, sidebar, list, reader); `compose.rs` is the compose sheet, `calendar.rs` the week calendar,
  `contacts.rs` the address books, `administration.rs` the Administração screen over `organization.rs`, `settings.rs` the settings screen and `prefs.rs` the Geral settings it writes.
  `source.rs` holds the traits the window calls off the UI thread: `Mailbox` (mail and calendar), `Accounts` (the
  settings screen) and `AddressBooks`, plus `Sample`, the in-memory inbox the UI tests drive. `accounts.rs` is
  `Profile`, the real implementation: it opens the profile's store, moves older versions' files in
  (`accounts/legacy.rs`) and starts `engine.rs`, one sync thread per account. `stored.rs` is the `Mailbox` read from
  the store; `remote.rs` is the `Remote` trait a server implements for the engine, with `exchange.rs` over
  `pmail-ews` and `imap.rs` over `pmail-imap` (Gmail included, with Google Calendar and `CardDAV` contacts).
  `alerts.rs` checks new mail against the person's alerts and tells other programs (`cli/alerts.rs` its commands).
  `inbox.rs` builds the list's sections, groups, tabs and search, `body.rs` paints a message's HTML, `look.rs` the
  colours, fonts, avatars and capsules, and the pieces the screens share (the side panels' glass, rows and headings,
  the forms' rows and fields), `icons.rs` serves `assets/icons`. `main.rs` only picks what to run: the
  service, the window (over the sample with `--sample`) or a command (`cli.rs`, see "Agents" in the architecture). `plugins/pmail` is the agents' plugin and skill for those commands.
- `core/` (`pmail-core`): the mail model, with no I/O: messages, folders and sync batches (`sync.rs`), the servers' filters (`filter.rs`),
  the alerts' conditions and notice (`alert.rs`), what a server found of a sender (`origin.rs`), contacts and
  vCard (`contact.rs`, `vcard.rs`), the cleaned page a message's HTML is shown in (`html.rs`) and the list's dates,
  sizes and addresses (`mail.rs`). The app depends on it, never the other way.
- `store/` (`pmail-store`): the profile's SQLite database (`pmail.db`) and the logins' key (`key.bin`): accounts,
  logins sealed with AES-256-GCM, folders, messages, bodies, full-text search, address books and prefs.
- `ews/` (`pmail-ews`): Exchange over EWS with NTLM, as a library: folders, incremental sync (`sync.rs`), messages,
  sending, calendar and the Contacts folder (`contacts.rs`). Its live tests read a real account from the
  `exchange.env`-style file `PMAIL_EWS_ENV` names.
- `imap/` (`pmail-imap`): any IMAP/SMTP server with a password or XOAUTH2: folders by SPECIAL-USE, incremental sync
  with CONDSTORE, IDLE, acts, APPEND, composing (`compose.rs`) and reading (`open.rs`) messages.
- `carddav/` (`pmail-carddav`): `CardDAV` discovery, sync-collection and write-back.
- `autoconfig/` (`pmail-autoconfig`): finds an address's servers as Thunderbird's account setup does (ISP file, ISP
  database, MX, Exchange Autodiscover with NTLM, guessing).
- `google/` (`pmail-google`): Google's installed-app sign-in (PKCE, a loopback port), access tokens and the Calendar
  API. The OAuth client comes from `PMAIL_GOOGLE_CLIENT_ID` and `PMAIL_GOOGLE_CLIENT_SECRET` at build time or a
  `google-client.json` of one's own, never the repository.
- `admin/` (`pmail-admin`): administers an Exchange organization and its Active Directory without Windows: remote
  PowerShell over WinRM with Kerberos (`kerberos.rs`, `winrm.rs`) and PSRP (`powershell.rs`), the Exchange cmdlets
  (`exchange.rs`), LDAPS to the domain controller (`directory.rs`) and finding the organization (`detect.rs`). Its
  live tests, read-only, read the controller and a login from the file `PMAIL_ADMIN_ENV` names.
- `editor/` (`pmail-editor`): the compose editor's document (text, inline styles, paragraphs) and its HTML, with no
  drawing.

A new crate goes in `crates/<name>/`, inherits `[workspace.package]` and `[lints] workspace = true`, and gets an
entry in `[workspace.dependencies]` when another crate uses it. A third-party crate more than one member uses
(`ureq`, `rustls`, `serde`…) is declared there once, at one version, and taken with `.workspace = true`.

## Interface

- Layout follows Apple Mail (the frame, the reader, compose) and Spark (the list: a raised Priority block, then
  Today, Yesterday and Earlier). Account fields, settings, shortcuts and their wording follow Thunderbird.
- Fonts are embedded (`assets/fonts`): Rubik for text, JetBrains Mono for numbers, times and counts. They are
  static weights because GPUI draws a variable font only at its default instance; a new weight is cut from the
  upstream variable font with `fonttools varLib.instancer`.
- A message's body is mail HTML, which needs a browser's layout: `body.rs` lays it out with Blitz and paints it on
  the CPU, off the UI thread, into an image the reader shows. gpui-kit's `TextView` drops the CSS, and a child
  webview embeds only under X11 on Linux. Blitz drops a table cell whose `display` is no longer a cell, so the
  phone rules of responsive mail (`max-width` media queries) are turned off and a cell styled as a block is put
  back as a cell; the root's size misses tables that overflow it (and `html,body{height:100%}` holds it to the
  one-pixel viewport the page is laid out in), so the body's width and height are measured from its boxes. Links
  are areas over the image, listed while painting.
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

Build and run the development profile locally, also to prove a change: `cargo run -p pmail-app`. Optimized binaries come
from the `Release` workflow; a local `--release` needs a strong reason, such as measuring performance, and the owner
told before it is built.

UI tests use gpui-kit's harness (`gpui-kit` with `test-support` in `[dev-dependencies]`, `#[gpui_kit::test]`): give
the element an id, `.test_support()` and an `aria_label`, then `window.click(id, cx)` and
`window.find(id).label()`. They run headless (`DISPLAY= WAYLAND_DISPLAY=`). The battery in `app/tests/` (`mail.rs`,
`compose.rs`, `calendar.rs`, `settings.rs`, `folders.rs`, `contacts.rs`) opens the window over a `Sample` on a fixed
day through `tests/common`, with chosen settings (`open_with`; `quick()` sends without the question), fake accounts
(`FakeAccounts`) and address books over an in-memory store, acts by clicks, keys and typing, and checks the mailbox
itself. Time-based behaviour (the read delay, the toast)
advances the fake clock with `cx.executor().advance_clock`, never a real wait. With `test-support`, `.test_support()` changes the element's type:
a helper that returns one names it `gpui_kit::base::ObservedElement<Stateful<Div>>`. GPUI hands a click to every
element under the pointer, so an element drawn over clickable ones calls `.occlude()`. A popup menu is
`deferred(anchored())`; `anchored` is positioned absolutely, so it sits in a zero-height `relative()` box where the
menu should open, or it lands at the top of its container.

On Linux only Wayland on Hyprland matters: no X11 and no Xvfb. To see the real window without touching the desktop,
start a headless sway (`WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 sway`), run `pmail` with its
`WAYLAND_DISPLAY` and take screenshots with `grim`; clicks go through a virtual pointer
(`zwlr_virtual_pointer_v1`).

The tray icon, the new-mail notifications and starting at login are the service's (`app/src/desktop/`, described in
`docs/architecture.md`); there is no separate tray program. To try the two processes, give them a `HOME` and an
`XDG_RUNTIME_DIR` of their own; `PMAIL_UPDATE_URL` points the updates at a local folder served over HTTP.
