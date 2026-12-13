# PMail and Thunderbird

PMail follows Thunderbird's fields, settings, shortcuts and flows, so Thunderbird is the yardstick for what it does
and what it lacks. This compares the two by area, as of the Google account's arrival. "Yes" means PMail does it the
way Thunderbird does; "Partly" says what is missing; "No" is not there yet.

## Accounts

| Thunderbird | PMail | Notes |
| --- | --- | --- |
| Exchange (EWS) | Yes | One account, NTLM, settings tested by signing in before saving. |
| Gmail with OAuth2 (IMAP + SMTP) | Yes | "Adicionar conta de email": name and address, the settings found for Gmail, then Google's sign-in in the browser. The refresh token is kept in the system keyring. |
| Any IMAP/SMTP or POP3 server, found through autoconfig (ISPDB, MX lookup) | No | Only `gmail.com` and `googlemail.com` are recognised; a Google Workspace domain is not looked up by its MX. |
| Microsoft 365 / Outlook.com with OAuth2 | No | |
| Several accounts at once, with unified folders | Partly | Unified inbox, Sent, Archive and Trash merged by arrival; each account's folders under its name. One Exchange and one Google account; a second Google address asks to remove the first. |
| Several identities per account, and choosing the sender in compose | Partly | One identity; a new message goes from the first account (compose has no "De" picker yet). An answer goes from the account of the message it answers. |
| Removing an account | Partly | Google: "Remover conta". Exchange: edit or replace the server settings. |

## Reading

| Thunderbird | PMail | Notes |
| --- | --- | --- |
| Folder pane, message list, message pane | Yes | Apple Mail and Spark's layout. |
| HTML bodies with remote content blocked | Yes | Cleaned with ammonia; inline `cid:` pictures shown. |
| Attachments: open and save | Partly | Opens the first attachment with the system's program; no "Salvar como" or list of every attachment. |
| Threads (conversation view) | Partly | Groups collapse in the list; no threaded tree. |
| Columns and sorting | No | Newest first only. |
| Quick filter (unread, starred, has attachment) and search | Partly | Unread filter and a search over the loaded list (accents and case ignored); no server-side or full-text search. |
| Tags | No | Category pills come from the sample only. |
| Junk mail filtering | No | The provider's spam folder is not shown. |
| Message source, headers view, print | No | |
| Offline mail (local copies) | No | Every list and body is read from the server. |

## Organising

| Thunderbird | PMail | Notes |
| --- | --- | --- |
| Archive, delete, flag, mark read/unread, move, with undo | Yes | "Desfazer" in the toast. Gmail archives by its labels (taking `\Inbox` off). |
| Delete to Trash or remove at once | Yes | The server setting, as Thunderbird's. |
| Folders: new, subfolder, rename, delete | Yes | Gmail labels, nested ones included. |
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
| Address book and autocomplete | No | |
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
| New mail check every N minutes | Yes | |
| New mail notification and tray icon | Yes | `pmail-tray` on Linux, for the Exchange account. |
| Newsgroups, RSS, chat | No | Out of scope. |
| Add-ons | No | Out of scope. |
| Import and export | No | |
| Themes and dark mode | No | |
