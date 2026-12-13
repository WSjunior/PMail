# PMail

A personal email client in Rust, drawn with [GPUI](https://www.gpui.rs) through [gpui-kit](https://github.com/longbridge/gpui-component), for Linux (Wayland) and Windows, with Android and iOS later.

An email client with what I use: a unified inbox (personal and work), rules and automation, and AI in the inbox.

## Status

Moved from [Exact](https://github.com/expo/exact), Expo's Rust app framework, to GPUI, keeping the Exact version's layout. What works on the desktop:

- Mail from an Exchange account (or the sample inbox with none): the unified inbox in Spark's sections, VIPs, Flagged, Sent, Archive, Trash and the account's own folders. A message's HTML body is laid out with [Blitz](https://github.com/DioxusLabs/blitz) and painted into the reader, in the mail's desktop layout and shrunk to the pane when it is wider; its links open in the browser, and its attachment opens with the system's program for it.
- Archive, delete, flag, mark read or unread, move back to the inbox or into one of the account's folders, with "Desfazer" in the toast (also for a message moved out of Sent); search (accents and case ignored), the category pills, the unread filter and the collapsed groups.
- The account's folders: new folder, new subfolder, rename and delete, from the "+" of Pastas and a folder's menu (right click or "…").
- Compose, reply, reply all and forward, sent through the account, with the identity's name and signature; Ctrl+Enter asks before sending, as Thunderbird does.
- Settings laid out as Thunderbird's: Geral (mark read at once, after some seconds or never; the send question), the account's identity and signature, its server (the Exchange URL, user and password, tested by signing in before they are saved), how often to check for mail and whether deleting goes to the Trash or removes at once, and when replies and forwards are signed. They are kept in `~/.config/pmail/settings.json`; the gear by Contas opens them.
- A week calendar: the account's events, a new event (title, date, start, end, all day, place, notes) and deleting one.
- Thunderbird's keyboard shortcuts: Ctrl+N new message, Ctrl+R reply, Ctrl+Shift+R reply all, Ctrl+L forward, Ctrl+K search, F5 refresh, A archive, Delete, S flag, M read/unread, F/B or the arrows for the next and previous message, N/P for the next and previous unread, Ctrl+Enter send, Escape close.

## Running

```sh
cargo run --release -p pmail-app            # the account in ~/.config/pmail/exchange.env, else the sample
cargo run --release -p pmail-app -- --sample # the sample even with an account, to try it without touching the mailbox
```

## Connecting an Exchange account

The app, `pmail-ews` and the tray read the same account file. In the app, the gear by Contas, then Configurações do servidor: "Testar conexão" signs in with what is typed, and "Salvar" writes it to the file and opens the account. By hand:

1. Build and install the helper: `cargo build --release -p pmail-ews`, then copy `target/release/pmail-ews` to a folder on your `PATH`, such as `~/.local/bin`.
2. Write `~/.config/pmail/exchange.env` (mode 600) with the Exchange endpoint URL (the EWS address), the user (`DOMAIN\user` or an e-mail address) and the password, or a command that prints them, for a password manager:

   ```sh
   EWS_URL=https://mail.example.com/EWS/Exchange.asmx
   USERNAME=ana            # or DOMAIN\ana
   PASSWORD=...
   # Or, in place of the two above, a command that prints USERNAME= and PASSWORD= lines:
   # SECRETS_COMMAND=gopass cat mail/exchange.env
   ```

3. Check it: `pmail-ews list inbox 5` prints the newest messages as JSON.

## Tray icon (Linux)

`pmail-tray` keeps PMail in the system tray with the window closed: a red dot and the count for unread mail, a notification for each new message, and a click that opens PMail. Build it with `cargo build --release -p pmail-tray`, copy `target/release/pmail-tray` to `~/.local/bin`, start it, and run `pmail-tray --autostart` to start it at login (`--no-autostart` undoes that). It needs `libayatana-appindicator`.

## Supported accounts (planned)

- Generic IMAP/SMTP
- Gmail
- Microsoft 365 / Exchange

## Organization

Work is tracked in the [issues](https://github.com/WSjunior/PMail/issues) and the project board:

- `pmail`: work on the client.
- `linux`, `android`, `ios`, `windows`: the affected platform.

The app's interface is in Brazilian Portuguese; code, docs, commits and pull requests are in English.

## License

[MIT](LICENSE); the embedded fonts (Rubik, JetBrains Mono) are under the SIL Open Font License, in `assets/fonts`.
