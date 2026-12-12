# PMail

A personal email client built with [Exact](https://github.com/expo/exact), Expo's Rust app framework, for Linux (Wayland), Windows, Android and iOS.

The project has two goals:

1. An email client with what I use: a unified inbox (personal and work), rules and automation, and AI in the inbox.
2. Testing Exact in a real app. It is still pre-1.0, and when something breaks the plan is to fix it in Exact itself and open a PR upstream, not to work around it.

## Status

Prototype: the inbox runs on sample data while the spike connects to IMAP, lists the inbox and opens an HTML email on the four platforms.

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
