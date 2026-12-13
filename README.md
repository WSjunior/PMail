# PMail

A personal email client in Rust, drawn with [GPUI](https://www.gpui.rs) through [gpui-kit](https://github.com/longbridge/gpui-component), for Linux (Wayland) and Windows, with Android and iOS later.

An email client with what I use: a unified inbox (personal and work), rules and automation, and AI in the inbox.

## Status

Moving from [Exact](https://github.com/expo/exact), Expo's Rust app framework, to GPUI. The GPUI window shows the sample inbox in three panes (folders, the list in Spark's sections, the open message); a message's HTML body is laid out with [Blitz](https://github.com/DioxusLabs/blitz) and painted into the reader. Next come the Exchange account, the actions and shortcuts, settings and compose, which the Exact version already had: its last state is in the history before this move.

## Running

```sh
cargo run --release -p pmail-app
```

## Connecting an Exchange account

The app does not read the account yet; `pmail-ews` and the tray do.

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
