# PMail and Thunderbird

PMail follows Thunderbird's fields, settings, shortcuts and flows, so Thunderbird is the yardstick for what it does
and what it lacks. This compares the two by area, as of the local profile's arrival. "Yes" means PMail does it the
way Thunderbird does; "Partly" says what is missing; "No" is not there yet.

## Accounts

| Thunderbird | PMail | Notes |
| --- | --- | --- |
| Exchange (EWS) | Yes | NTLM; found by Autodiscover from the address and password; settings tested by signing in before saving. |
| Gmail with OAuth2 (IMAP + SMTP) | Yes | "Adicionar conta": name and address, then Google's sign-in in the browser. The refresh token is kept, encrypted, in the profile's logins. |
| Any IMAP/SMTP or POP3 server, found through autoconfig (ISPDB, MX lookup) | Partly | IMAP/SMTP found through the provider's file, the ISP database, MX, Autodiscover and guessing, or typed by hand. No POP3. |
| Microsoft 365 / Outlook.com with OAuth2 | No | |
| Several accounts at once, with unified folders | Yes | Any number of accounts. Unified Entrada, VIPs, Sinalizadas, Enviadas, Arquivo and Lixeira; each account's folders under its name, collapsible. |
| Several identities per account, and choosing the sender in compose | Partly | One identity per account, picked in compose's "De"; an answer starts from the account of the message it answers. |
| Removing an account | Yes | "Remover conta" forgets the account, its mail kept here and its passwords. |
| Saved passwords (`logins.json` sealed with `key4.db`) | Yes | The profile's `logins` table, AES-256-GCM with the key in `key.bin`, keyed by origin as Thunderbird's. No primary password. |

## Reading

| Thunderbird | PMail | Notes |
| --- | --- | --- |
| Folder pane, message list, message pane | Yes | Apple Mail and Spark's layout. |
| HTML bodies with remote content blocked | Yes | Cleaned with ammonia; inline `cid:` pictures shown. |
| Attachments: open and save | Partly | Opens the first attachment with the system's program; no "Salvar como" or list of every attachment. |
| Threads (conversation view) | Partly | Groups collapse in the list; no threaded tree. |
| Columns and sorting | No | Newest first only. |
| Quick filter (unread, starred, has attachment) and search | Partly | Unread filter; full-text search (accents and case ignored) over every header and the bodies kept here. No server-side search. |
| Tags | No | Category pills come from the sample only. |
| Junk mail filtering | Partly | The provider's spam folder is shown under its account; no filtering of our own. |
| Message source, headers view, print | No | |
| Offline mail (local copies) | Yes | Headers of every folder synced into the profile, bodies kept once opened and prefetched for the newest. See [architecture.md](architecture.md). |

## Organising

| Thunderbird | PMail | Notes |
| --- | --- | --- |
| Archive, delete, flag, mark read/unread, move, with undo | Yes | "Desfazer" in the toast. Gmail archives by its labels (taking `\Inbox` off). |
| Delete to Trash or remove at once | Yes | The server setting, as Thunderbird's. |
| Folders: new, subfolder, rename, delete | Yes | On every account; on Gmail they are labels, nested ones included. |
| Message filters (rules) | No | Planned. |
| Saved searches and virtual folders | No | |

## Composing

| Thunderbird | PMail | Notes |
| --- | --- | --- |
| New, reply, reply all, forward | Yes | Gmail: quoted below "Em <data>, <nome> escreveu:", forwards carry the original's attachments, `In-Reply-To` and `References` set. |
| HTML editor (bold, lists, links) | No | Plain text, sent as HTML. |
| Cc | Yes | |
| Bcc | No | |
| Attaching files | No | |
| Drafts and templates | No | |
| Address book and autocomplete | Yes | Personal book, collected addresses, Google's contacts (`CardDAV`) and Exchange's (read-only); To and Cc complete, most-used first. |
| Signature per identity, for replies and forwards | Yes | |
| Spell check | No | |
| Ask before sending with a shortcut | Yes | |
| Read receipts, delivery status | No | |
| OpenPGP and S/MIME | No | |

## Calendar

| Thunderbird | PMail | Notes |
| --- | --- | --- |
| Exchange and Google calendars (CalDAV) | Yes | Exchange through EWS, Google through the Calendar API: every calendar shown in Google Calendar. |
| Week view, new event, delete | Yes | New events go to the first account's calendar (Google: the primary one). |
| Day, month and multiweek views | No | |
| Editing an event, recurrence, reminders | No | |
| Invitations (accept, decline) | No | |
| Tasks | No | |

## Other

| Thunderbird | PMail | Notes |
| --- | --- | --- |
| Keyboard shortcuts | Yes | Thunderbird's: Ctrl+N, Ctrl+R, Ctrl+Shift+R, Ctrl+L, Ctrl+K, F5, A, Delete, S, M, F/B, N/P, Ctrl+Enter, Escape. |
| New mail check every N minutes | Yes | Per account, in the background; IMAP also by IDLE. |
| New mail notification and tray icon | Partly | `pmail-tray` on Linux, for the first Exchange account. |
| Newsgroups, RSS, chat | No | Out of scope. |
| Add-ons | No | Out of scope. |
| Import and export | No | |
| Themes and dark mode | No | |
