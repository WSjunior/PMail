# PMail

A personal email client built with [Exact](https://github.com/expo/exact), Expo's Rust app framework, for Linux (Wayland), Windows, Android and iOS.

The project has two goals:

1. An email client with what I use: a unified inbox (personal and work), rules and automation, and AI in the inbox.
2. Testing Exact in a real app. It is still pre-1.0, and when something breaks the plan is to fix it in Exact itself and open a PR upstream, not to work around it.

## Status

Prototype. On Linux it works with a Microsoft Exchange account (EWS with NTLM, by the `pmail-ews` helper): the Inbox, Sent, Archive and Deleted Items folders and the account's own folders, with paging; creating, renaming and deleting folders (the "+" beside Pastas and a folder's right-click menu); moving messages by the Mover menu or by dragging them onto a folder; Settings laid out as Thunderbird's, with its fields and wording (the account's name, identity and signature; the server's address, user and password, how often to check for mail and what deleting does; signatures on replies and forwards; when a message counts as read; a question before Ctrl+Enter sends); Thunderbird's keyboard shortcuts and button tooltips; folders that open and close; messages shown as their HTML (formatting, pictures, links that open in the browser), cleaned of scripts and forms; reading, flagging, archiving and deleting with undo, saved on the server; writing with a format bar (font, size, bold, italic, underline, strike, colour, highlight, lists, quote, alignment, links); sending, replying and forwarding in the original's conversation. Without an account it shows sample data.

## Running on Linux

`bun exact.mjs linux` builds the app and prints its binary and `.desktop` file. Start it from the repository's root (its fonts are read from `assets/`) with `EXACT_GPU_RENDER=1`, which the compose window's editor needs on Linux: in the `.desktop` file, `Exec=env EXACT_GPU_RENDER=1 <binary>` and `Path=<repository>`. Showing a message's HTML needs WPE WebKit 2.54 or later.

## Connecting an Exchange account

1. Build and install the helper: `cargo build --release --manifest-path .exact/shells/Cargo.toml -p pmail-ews` (after one `bun exact.mjs linux`), then copy `target/release/pmail-ews` to a folder on your `PATH`, such as `~/.local/bin`.
2. Open PMail, press the gear beside **Contas**, choose **Configurações do servidor** and fill in the Exchange endpoint URL (the EWS address), the user (`DOMAIN\user` or an e-mail address) and the password. **Testar conexão** signs in without saving; **Salvar** signs in and writes `~/.config/pmail/exchange.env` (mode 600), which can also be written by hand. By hand, a command can print the credentials instead, for a password manager; the settings keep it while the password field is left empty:

   ```sh
   EWS_URL=https://mail.example.com/EWS/Exchange.asmx
   USERNAME=ana            # or DOMAIN\ana
   PASSWORD=...
   # Or, in place of the two above, a command that prints USERNAME= and PASSWORD= lines:
   # SECRETS_COMMAND=gopass cat mail/exchange.env
   ```

3. Check it: `pmail-ews list inbox 5` prints the newest messages as JSON.

## Tray icon (Linux)

`pmail-tray` keeps PMail in the system tray with the window closed: a red dot and the count for unread mail, a notification for each new message, and a click that opens PMail. Build it with `cargo build --release --manifest-path .exact/shells/Cargo.toml -p pmail-tray`, copy `target/release/pmail-tray` to `~/.local/bin`, start it, and run `pmail-tray --autostart` to start it at login (`--no-autostart` undoes that). It needs `libayatana-appindicator`.

## Supported accounts (planned)

- Generic IMAP/SMTP
- Gmail
- Microsoft 365 / Exchange

## Organization

Work is tracked in the [issues](https://github.com/WSjunior/PMail/issues) and the project board:

- `pmail`: work on the client.
- `exact`: a problem found in Exact, with a minimal reproduction and a link to the issue or PR in `expo/exact`.
- `linux`, `android`, `ios`, `windows`: the affected platform.

The app's interface is in Brazilian Portuguese; code, docs, commits and pull requests are in English.

## License

[MIT](LICENSE)
