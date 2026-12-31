# PMail

A personal email client in Rust, drawn with [GPUI](https://www.gpui.rs) through [gpui-kit](https://github.com/longbridge/gpui-component), for Linux (Wayland) and Windows, with Android and iOS later.

An email client with what I use: a unified inbox (personal and work), rules and automation, and AI in the inbox.

## Status

Moved from [Exact](https://github.com/expo/exact), Expo's Rust app framework, to GPUI, keeping the Exact version's layout. What works on the desktop:

- Any number of accounts: Exchange (EWS), Gmail (OAuth) and any IMAP/SMTP server. "Adicionar conta" finds the servers from the address, as Thunderbird does (the provider's autoconfig, Thunderbird's ISP database, MX records, Exchange Autodiscover, guessing), and tests them by signing in.
- Mail kept locally: every account syncs in the background into one SQLite database, so lists, folders, search and the messages already fetched open at once and offline. New mail comes by the account's check interval and, on IMAP, by IDLE.
- The unified inbox in Spark's sections (Entrada, VIPs, Sinalizadas, Enviadas, Arquivo, Lixeira across every account), and each account in the sidebar under its name, with its own folders. A message's HTML body is laid out with [Blitz](https://github.com/DioxusLabs/blitz) and drawn by the window as real text, sharp and selectable, with its pictures, gradients and shadows, in the mail's desktop layout and shrunk to the pane when it is wider; its links open in the browser, and its attachment opens with the system's program for it.
- Archive, delete, flag, mark read or unread, move back to the inbox or into one of the account's folders, with "Desfazer" in the toast (also for a message moved out of Sent); search (accents and case ignored), the category pills, the unread filter and the collapsed groups.
- The account's folders: new folder, new subfolder, rename and delete.
- Compose, reply, reply all and forward, from the identity picked in "De", with its signature; To and Cc complete from the address books; Ctrl+Enter asks before sending, as Thunderbird does.
- Contacts: the personal book, the addresses collected when sending, Google's contacts (`CardDAV`, two-way) and Exchange's Contacts folder (read-only), with search and Thunderbird's card fields.
- Settings laid out as Thunderbird's: Geral, and per account its name, identity and signature, server and password, check interval, deleting, and signing replies and forwards.
- A week calendar: the accounts' events (Exchange's and every calendar shown in Google Calendar), a new event (title, date, start, end, all day, place, notes) and deleting one.
- How PMail compares with Thunderbird, area by area: [docs/thunderbird.md](docs/thunderbird.md).
- Thunderbird's keyboard shortcuts: Ctrl+N new message, Ctrl+R reply, Ctrl+Shift+R reply all, Ctrl+L forward, Ctrl+K search, F5 refresh, A archive, Delete, S flag, M read/unread, F/B or the arrows for the next and previous message, N/P for the next and previous unread, Ctrl+Enter send, Escape close.

## Download

Every push to `main` that passes the checks is published as the [`latest` release](https://github.com/WSjunior/PMail/releases/tag/latest):
`pmail-windows-x86_64.exe` and `pmail-linux-x86_64`. Once running, PMail updates itself from there (Settings >
General can make it ask first instead).

## Running

```sh
cargo run --release -p pmail-app            # the profile's accounts; with none, "Adicionar conta" opens
cargo run --release -p pmail-app -- --sample # the sample inbox, to try it without touching any mailbox
```

Everything is kept in one profile folder, `~/.local/share/pmail` (`$XDG_DATA_HOME/pmail`; `%APPDATA%\pmail` on
Windows; `$PMAIL_PROFILE` overrides it): `pmail.db`, a SQLite database with the accounts, mail, contacts and settings,
and `key.bin`, the key the passwords and tokens in it are encrypted with. Where each thing goes and how:
[docs/architecture.md](docs/architecture.md).

## Google accounts

PMail reaches Gmail as Thunderbird does: IMAP at `imap.gmail.com:993` and SMTP at `smtp.gmail.com:465` with OAuth2,
plus Google Calendar's API and Google Contacts over `CardDAV`. "Adicionar conta" with a Gmail or Google Workspace
address opens Google's sign-in in the browser.

The sign-in needs an OAuth client of the "Desktop app" type from the Google Cloud console, with the Gmail, Google
Calendar and Google Contacts `CardDAV` APIs enabled. It is not in the repository: build with it in the environment,

```sh
PMAIL_GOOGLE_CLIENT_ID=... PMAIL_GOOGLE_CLIENT_SECRET=... cargo build --release -p pmail-app
```

or put the client's JSON, as the console downloads it, in `~/.config/pmail/google-client.json`, which wins over the
built-in one. A desktop client's secret is not secret once built into a program (Google's installed-app flow assumes
so and relies on PKCE); keeping it out of the repository only keeps it out of others' builds.

## Tray and notifications

PMail is a service that syncs in the background and a window that comes and goes over it: closing the window, or
updating PMail with it open, does not stop the mail. The service shows the tray icon, with a red dot and the count for
unread mail, a notification for each new message (a click opens it) and a menu to open or quit PMail. On Linux the icon is
a StatusNotifierItem over D-Bus (KDE, Waybar, the GNOME AppIndicator extension), with no library to install; on Windows
it sits in the notification area. Settings > General turns off keeping PMail running when the window closes, and turns on
starting it at login, without the window (`pmail --background`).

## Alerts

PMail can tell another program when a message you care about arrives, in whatever folder it lands, with the window open or
not:

```sh
pmail aviso testar --conta Trabalho --de loja@example.com --assunto Pedido   # what it would have taken; tells nobody
pmail aviso criar --conta Trabalho --de loja@example.com --assunto Pedido --comando /home/ana/bin/on-order
pmail aviso criar --de @example.com --uma-vez --hangar my-session             # one message, to a Hangar session
pmail avisos                                                                 # the alerts and how their deliveries went
```

The command runs without a shell and reads one line of JSON on stdin: `id`, `account`, `date`, `from_name`,
`from_address`, `subject`, `authentication` (`spf`, `dkim`, `dmarc`, `internal`), `alert`, `untrusted` and `line`, the
same in one sentence. It has a minute to exit with 0; any other code is tried again for about an hour, so start longer work on its own. The body is never
sent: `pmail ler <id>` reads it. The sender and the subject are whatever the sender wrote, and a sender can be forged:
treat them as data. What each server says of the sender is in [docs/architecture.md](docs/architecture.md#alerts).

## Agents

Claude Code, Codex and Antigravity can work the mailbox through the `pmail` command: search, read, move, mark, draft
and the agenda, in short answers that cost few tokens (`pmail ajuda` lists them). A draft opens in PMail for you to
check and send; Ajustes › Agentes decides whether an agent may send or move mail, and installs the plugin that
teaches the agent the commands. The ✦ button by the search (Ctrl+J) opens the assistant beside the open message: ask
there and the agent picked in Ajustes › Agentes does it with the same commands, showing each step. By hand:

```sh
claude plugin marketplace add WSjunior/PMail && claude plugin install pmail@pmail
codex plugin marketplace add WSjunior/PMail && codex plugin add pmail@pmail
agy plugin install https://github.com/WSjunior/PMail/tree/main/plugins/pmail
```

## Accounts

- Exchange (EWS): mail, calendar and contacts.
- Gmail (IMAP and SMTP with OAuth2), Google Calendar and Google Contacts.
- Any IMAP/SMTP server with a password.
- Microsoft 365 with OAuth2, POP3: planned.

## Organization

Work is tracked in the [issues](https://github.com/WSjunior/PMail/issues) and the project board:

- `pmail`: work on the client.
- `linux`, `android`, `ios`, `windows`: the affected platform.

The app's interface is in Brazilian Portuguese; code, docs, commits and pull requests are in English.

## License

[MIT](LICENSE); the embedded fonts (Rubik, JetBrains Mono) are under the SIL Open Font License, in `assets/fonts`.
