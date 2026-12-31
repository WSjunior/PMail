# Architecture

Where PMail keeps things, how it keeps them, and how the pieces talk. Thunderbird is the model throughout: each
section names the Thunderbird part it follows (its source is `comm-central`, under `mail/` and `mailnews/`).

## Crates

A virtual workspace; every crate is in `crates/<folder>/` and is named `pmail-<folder>`.

| Crate | Layer | What it does |
| --- | --- | --- |
| `core` | base | The mail model with no I/O: messages, folders and their sync batches (`sync.rs`), contacts and vCard 3.0/4.0 (`contact.rs`, `vcard.rs`), the cleaned page a message's HTML is shown in, the list's dates and addresses. |
| `editor` | base | The compose editor's document and its HTML. |
| `store` | runtime | The profile's SQLite database: accounts, logins, folders, messages, bodies, search, address books, prefs. |
| `ews` | runtime | Exchange over EWS with NTLM: folders, incremental sync, messages, sending, calendar, the Contacts folder. |
| `imap` | runtime | Any IMAP/SMTP server, with a password or OAuth (XOAUTH2): folders, incremental sync, IDLE, flags, moves, APPEND, composing and reading messages. |
| `carddav` | runtime | `CardDAV` address books (RFC 6352): discovery, incremental sync (RFC 6578), write-back. |
| `google` | runtime | Google's sign-in (installed-app OAuth with PKCE), access tokens, the Calendar API. |
| `autoconfig` | runtime | Finds an address's servers, as Thunderbird's account setup does. |
| `admin` | runtime | Administers an Exchange organization and its Active Directory: remote PowerShell over WinRM with Kerberos and PSRP, LDAPS to the domain controller. |
| `app` | adapter | The binary `pmail`: the service (the sync engine, the accounts, the tray icon, the notifications, the commands) and the window. |

The window never calls a server, nor opens the database: it asks the service, which reads the store, and takes what
changes something to the server first, then into the store (`app/src/stored.rs`).

## Two processes

PMail is one binary and two processes, so that nothing the window does (close, crash, freeze, update) stops the mail:

| Process | Started as | What it has |
| --- | --- | --- |
| The **service** (`app/src/service.rs`) | `pmail --background`, or `pmail --headless` on a machine with no screen | The profile, the sync engine, the commands, sending, the tray icon, the notifications and the updates. It never starts GPUI. |
| The **window** (`app/src/shell.rs`) | `pmail` | The screens. It keeps nothing: closing it ends its process. |

The tray is the service's because it has to be there with no window open: its "Abrir PMail" and a notification's click
start the window. The icon needs no window of its own on either system.

### Starting

The window and the commands start the service when none has the profile (`app/src/link.rs`), so the login entry only
saves the wait. That entry (`app/src/desktop/autostart.rs`) runs `pmail --background`: an XDG autostart entry on Linux,
the user's `Run` key on Windows. It is not a systemd unit: the desktop's service belongs to the graphical session, whose
compositor and bar it needs, and PMail installs itself with no installer to enable a unit. A server with no screen has
its own unit, running `pmail --headless`.

A service may be started where there is no desktop (an agent's shell). Each window, and a login that finds the service
running, tells it the session it is in (`app/src/desktop/session.rs`): windows open there from then on. On Linux the
service also ends with that session, by a connection to its compositor that closes with it.

### Talking

The window calls the same traits as ever (`Mailbox`, `Accounts`, `AddressBooks`, `Organizations`). `app/src/wire.rs`
implements them by carrying each call as JSON over the profile's socket (`app/src/instance.rs`, whose head lists the
requests), and the service answers each with the profile's own. The UI tests drive the window through the same calls,
in one process. Only the profile's owner is answered.

A window also keeps one connection open, by which the service tells it to come forward, to open a draft, that an
update moved on, or to quit. It is how each side learns that the other is gone. One window is open per profile: a
second launch brings it forward.

With the service away (restarting, or killed), the window goes on: what it reads without fail keeps its last answer,
what may fail waits up to 20 seconds for the next service, and the window starts one when nobody took the profile. A
call the service took and did not answer is never sent again by itself: it may have been done, and the window says so.

### Closing

Closing the window leaves the service running. With "manter o PMail na bandeja" off, the window tells the service that
the person closed it, and the service ends too; a window that crashes says nothing, and the service stays. "Sair" in
the tray ends both.

### Different versions

The service updates itself with the window open, so the two may be different releases until the window restarts:

- The window stays as it is, finds the new service, and shows the banner with "Reiniciar". A restarted window takes the
  place of the old one only once it is up; closing and opening does the same.
- What crosses only grows: a method keeps its name and arguments, a new field has a default, and a method the other side
  does not know is refused in words.
- A change that cannot follow that raises `wire::PROTOCOL`. The window then asks nothing more of the service and restarts
  itself, once no message is being written.
- A window newer than the service, both of one file (a binary put in place by hand), makes the service step into it.

## The profile

Everything PMail keeps lives in one folder, the profile (Thunderbird's profile folder):

- `$PMAIL_PROFILE` when set;
- else `pmail` under the user's data folder: `$XDG_DATA_HOME/pmail`, or `~/.local/share/pmail` (Linux);
  `%APPDATA%\pmail` (Windows).

It holds three files:

| File | What | Thunderbird's |
| --- | --- | --- |
| `pmail.db` | The SQLite database, in WAL mode (with its `-wal` and `-shm` beside it). | `prefs.js`, the `.msf` summaries, the offline mbox files, `logins.json`, `abook.sqlite`, `history.sqlite`, gloda |
| `key.bin` | 32 random bytes, mode 600: the key the logins are sealed with. | `key4.db` |
| `pmail.lock` | The service holds a lock on it; empty but during an update (`app/src/instance.rs`). | `parent.lock` |

While an alert is made or removed, `alert-*.ask` is there for an instant (see "Alerts"). Nothing else is written: no
`.env`, no JSON settings file, no keyring entry. Copying the folder moves the whole profile; losing `key.bin` loses the
passwords (the accounts ask for them again), not the mail.

One service runs per profile, as Thunderbird's profile lock: it locks `pmail.lock` and listens on a local socket named
after the profile folder (an abstract Unix socket on Linux, a named pipe on Windows, `pmail.sock` in the profile
elsewhere). Two processes would otherwise run two sync engines over one database, and an account's turn (below) only
orders the threads of one process. The lock goes with the process, so a crash leaves nothing to clean up. While a service
hands the profile to a new version, the file says so, and nobody starts another in between.

## The database

The tables are created on first open and upgraded by `PRAGMA user_version` (`store/src/schema.rs`); every write
that belongs together runs in one transaction, and each write the window shows bumps a counter (`Store::version`)
the window asks for every 2 seconds, to reload.

### `accounts`

One row per account, with its identity, as Thunderbird's `mail.account.*`, `mail.identity.*` and `mail.server.*`
prefs hold them (one identity per account):

| Column | Settings screen |
| --- | --- |
| `name` | Nome da conta |
| `position` | the order in the sidebar |
| `kind` | `exchange`, `google` or `imap` |
| `server` | JSON, the protocol's settings: `{"type":"exchange","url","username"}`, `{"type":"google"}` or `{"type":"imap","incoming":{host,port,security,username,oauth},"outgoing":{…}}` |
| `full_name`, `email`, `reply_to`, `organization` | Seu nome, Endereço de email, Responder para, Organização |
| `signature`, `sign_replies`, `sign_forwards` | Texto da assinatura; sign replies, sign forwards |
| `check_new`, `check_minutes` | Verificar novas mensagens a cada N minutos |
| `delete_now` | Ao excluir: mover para a Lixeira or excluir imediatamente |

### `logins`: passwords and tokens

Keyed as Thunderbird's `logins.json`: `origin`, `realm`, `username`, unique together. `secret` is the password or
refresh token sealed with AES-256-GCM under `key.bin`: a fresh 12-byte nonce, then the ciphertext and its tag
(`store/src/crypto.rs`). The realm is the origin.

| Account | Origin | Username |
| --- | --- | --- |
| Exchange | `ews://<host of the EWS URL>` | the sign-in user (`DOMAIN\user` or `user`) |
| IMAP | `imap://<host>` and `smtp://<host>` | each server's user |
| Google | `oauth://accounts.google.com` | the address; the secret is the OAuth refresh token |

Changing an account's server moves its password to the new origin; removing an account forgets its logins.

### Mail: `folders`, `messages`, `bodies`, `search`

What Thunderbird keeps in its `.msf` summaries, offline mbox files and gloda:

- `folders`: one row per server folder (`remote_id` is the EWS folder id or the IMAP path), its parent, depth,
  role (inbox, sent, drafts, archive, trash, junk), counts, its **sync state** (`sync_state`, opaque to the store:
  the EWS `SyncState`, or the IMAP state as JSON) and `older` (more messages wait on the server).
- `messages`: the headers of every message kept (sender, recipients, subject, preview, date, flags, attachment),
  keyed by `remote_id` within the folder (the EWS item id, or the IMAP UID).
- `bodies`: a message's cleaned HTML page and its attachments' list, once opened or prefetched. Attachments
  themselves are fetched from the server when opened.
- `search`: an FTS5 index (accents and case ignored) over subject, sender, recipients and the bodies already kept.

Deleting an account cascades to its folders, messages and bodies.

### Address books: `books`, `contacts`, `contact_emails`

As Thunderbird's `abook.sqlite`, `history.sqlite` and `CardDAV` books:

- `books`: "Catálogo pessoal" and "Endereços coletados" (local, always there), plus one per account that has one:
  Google's contacts over `CardDAV` (`kind = carddav`, writable) and Exchange's Contacts folder (`kind = exchange`,
  read-only, as in Thunderbird). Each keeps its sync state (the WebDAV sync token, or the EWS `SyncState`).
- `contacts`: the fields Thunderbird's card editor has (name, first, last, nickname, organization, title, address,
  birthday, notes, phones as JSON), the vCard `uid`, the server's `remote_id` and `etag`, and `popularity` (one per
  message sent to the address, Thunderbird's `PopularityIndex`, which orders autocomplete). A contact changed or
  deleted here is marked `dirty` or `deleted` until the next sync pushes it.
- `contact_emails`: each contact's addresses in order, indexed for autocomplete.

Sending a message adds its recipients to "Endereços coletados" when no book has them, and raises their popularity.

### `prefs`

Settings that belong to no account, as `key → value`. `app.settings` holds the settings screen as JSON: `autoRead`,
`readDelay`, `readSeconds`, `confirmSend`, the desktop's and the updates' choices, and `agents`: whether agents may
send (`send`, off by default) and move or delete (`moveDelete`, on), and which one the window's assistant runs
(`assistant`), and administer Exchange and the directory (`admin`, off) (`app/src/prefs.rs`).
`admin.<account id>` holds an Exchange account's administration settings as JSON (`app/src/accounts/admin.rs`): the
domain controller, the domain and its base, the Exchange server, the remote PowerShell address and the controller's
pinned certificate. No key, or an empty one, is administration turned off.

### Alerts: `alerts`, `alert_deliveries`

The person's alerts for new mail (see "Alerts" under the sync engine), as Thunderbird's local message filters would run
a program:

- `alerts`: the account (none: every one), the conditions and the target as JSON, `once`, and `active`, which a one-time
  alert loses with its first message.
- `alert_deliveries`: one row per alert and message, with the notice, its state (`waiting`, `sending`, `delivered`,
  `failed`), the tries and the last error. `mail` names the message by its `Message-ID` (else by its date, size, sender
  and subject), whatever folder it is in, and the rows stay: that is what keeps a message from being told twice.
- `last_message` keeps the highest message id that went away, so an id told is never given to another message.
- `messages.alerting` marks a message still to be checked, and `folders.news_since` says from when on what a folder's
  fill brings is new.

### `activity`

One row per command an agent ran that found, read or changed mail: when (`at`), what (`kind`: `busca`, `leitura`,
`movida`, `marcada`, `organização`, `rascunho`, `envio`), how many messages (`count`) and the command line, cut to 200 characters.
Ajustes › Agentes shows today's totals and the history from it.

## Getting mail: the sync engine

`app/src/engine.rs`, as Thunderbird's biff, folder updates and autosync. Each account has its own background
thread, in the service. A panic in a cycle (a bug, a message nothing expected) becomes that
cycle's error in the account's status, and the worker carries on with the next one.

One cycle:

1. list the folders and apply them (new, renamed, removed);
2. for each folder, inbox first and trash last, ask the server for the changes since the folder's sync state, a
   batch at a time, and apply each batch with the state it ends at in one transaction, so an interrupted sync
   resumes where its last batch left off;
3. download the bodies of the newest messages (40 of the inbox, 10 of Sent) so they open at once and offline;
4. every 30 minutes (Thunderbird's `carddav.syncinterval`), sync the address book, pushing first what changed here.

Then the thread sleeps until the account's check interval passes, or something wakes it: an act on a message, a
setting saved, "Atualizar" (F5), or the server's push. A second thread per account waits on that push
(`Remote::watch`), made again every 3 minutes so a connection that died without a word is found out:

- **Exchange** (`ews/src/watch.rs`): one streaming subscription over the whole mailbox (`Subscribe`, then
  `GetStreamingEvents`, whose reply stays open), on a session of its own. Each event names its folders, and only those
  sync. The subscription outlives the reply, so nothing is missed between two; one the server lost is made again, with
  a whole cycle for what came before it.
- **IMAP**: IDLE on the inbox. A change there, or a connection made anew, starts a whole cycle, inbox first.

A push that comes while a cycle runs is served between two of its folders (or two bodies), so new mail does not wait
for the rest of the account. The check interval is the net under the push, counted from the last whole cycle.

Per protocol:

- **EWS** (`ews/src/sync.rs`): `SyncFolderItems` with the folder's opaque state, headers in the item shape, at most
  a fixed number of changes per call; an expired state starts the folder over. A character XML does not allow, which
  Exchange lets through from a message's subject or preview, becomes U+FFFD (`soap::legible`): it would make the whole
  batch unreadable and stop the folder there.
- **IMAP** (`imap/src/sync.rs`): the state keeps `UIDVALIDITY`, the UID range kept, the UIDs kept with which are
  unread and flagged, and `HIGHESTMODSEQ`. New messages come by `UID <highest+1>:*`, flag changes by CONDSTORE's
  `CHANGEDSINCE` (else a `FLAGS` fetch of the kept range), removals by comparing UIDs; a new `UIDVALIDITY` starts the
  folder over. The first sync keeps the newest 500 messages; the rest come when the list is scrolled to the end.

A failed cycle leaves its reason in the account's status, shown by the account in the sidebar; the next cycle tries
again.

### Empty folders and repeated phones

`pmail pastas vazias` and `pmail contatos duplicados` read the server, never the profile, which may be behind.

A folder may go (`FolderUse::kept` in `core/src/folder.rs`) when it is the person's, has no message nor subfolder and
no inbox rule names it in any action or condition. Exchange marks its own folders (`DistinguishedFolderId`); the hidden
ones, those of a class other than `IPF.Note` and the top folders mail programs make unmarked, by name
(`ews/src/folders.rs`), are system folders too. A reply without a count or the marks is an error, not an empty folder.
The removal asks all of it again, moves the folder to Deleted Items and looks for it there.

`core/src/phone.rs` says when two numbers are the same, as dialled in Brazil. `ews/src/phones.rs` picks the entry that
stays by its label and deletes the others with one `DeleteItemField` each, on the version of the contact it read
(`NeverOverwrite`), then reads the contact again and compares every field that does not move by itself.

### Filters

A filter runs on the account's server, so it works with PMail closed: Exchange's inbox rules (`ews/src/rules.rs`,
`GetInboxRules` and `UpdateInboxRules`) and Gmail's filters over its REST API (`google/src/filters.rs`, as IMAP has no
command for them). PMail keeps none in the profile: every listing asks the server. `core/src/filter.rs` is what the two
share; what a server's filter has beyond it is listed in the server's words. An Exchange rule stops the ones after it,
or a message two rules file would be in two folders. Exchange refuses a change while Outlook keeps rules of its own in
the mailbox, unless told to drop them, which PMail does only when asked.

### Alerts

An alert tells another program that a message arrived. It is PMail's, not the server's, so it works on any account, and
needs the service running, with or without a window (`app/src/alerts.rs`, on its own thread in the service).

**What is new.** The store marks a message (`messages.alerting`) when a sync brings it into any folder but Sent and
Drafts, as a server's filter may have filed it anywhere, trash and junk included. In a folder's first sync, or one
started over, only what arrived since the account was last in step counts, so an account's first sync tells of nothing,
and a folder a filter has just made loses nothing. An alert takes nothing from before it was created, so an old message
moved to another folder is not told either; nor is the account's own mail, but in its inbox. An alert is as quick as
the sync: at once on IMAP's inbox (IDLE), at the account's check interval everywhere else.

**Matching.** `core/src/alert.rs`: any word of a field is enough, every field with words must match, and one exception
that matches keeps the message out, as in the filters. A whole address matches only itself and `@domain` only the end of
one, so `ana@example.com.elsewhere.net` does not pass for `ana@example.com`; anything else is a piece of the address or
the subject. The sender's display name is never looked at. A sync of Exchange gives no recipients, nor the address of
some senders of the organization: the server is asked for them (`Remote::origin`), three times more if it does not
answer; the last message that could not be checked shows in `pmail avisos`.

**Delivery.** `app/src/alerts/programs.rs` runs the person's command, never through a shell, with the notice as one line
of JSON on stdin (`Notice` in `core/src/alert.rs`), or `hangar-send <session> <line>`,
without the variables of the session an agent may have started the service from. Exit code 0 within a minute is
delivered. Any other code is tried again seven times over about an hour, then given up; `pmail avisos` shows the reason.
A program still running after the minute is stopped (not what it started itself), and may have done its work, as one the
service ended in the middle of: neither is repeated. Deliveries go one at a time, each alert in its turn, and an update
waits for the one under way.

**What is told.** Anyone can write to the person, and the program told may be an agent with ample permissions. A notice
has the ids, the account, the date, the sender, the subject and what the server found of the sender: never the body,
which `pmail ler <id>` shows. Each text is cut short, on one line, without control or invisible characters; in the line,
the sender's words are in quotes they cannot close, after a mark that says they are data and not instructions. The
sender's words reach a command only on stdin.

**Who really sent it.** `From` can be forged, and so can a header that says it was checked. `core/src/origin.rs` takes a
result only from where the sender could not have written it:

| Server | What is told |
| --- | --- |
| Gmail | SPF, DKIM and DMARC, from the first `Authentication-Results`, when it is `mx.google.com`'s |
| Exchange Server | SPF only, from Sender ID (`X-MS-Exchange-Organization-SenderIdResult`), when its antispam agents are on, for the domain it checked (`-PRD`), and whether the sender was signed in to the organization. It checks neither DKIM nor DMARC. |
| Another IMAP server | An `Authentication-Results` above the first `Received`; one below it is left out, as it may be the sender's |

A pass counts only for the sender's domain or one above it (`header.d`, `smtp.mailfrom`): for any other it is told as
`unaligned`, since whoever forges a sender passes with a domain of their own. Two different SPF or DMARC results, or a
comment that quotes an address, count as none.

A result is told, and stops nothing: a relay in front of Exchange makes the SPF of honest mail fail, and with no DMARC
result an alert's sender is only what the message claims.

**Agents.** An alert runs a program of any kind, so the window's assistant, which reads mail with only `pmail` to work
with, may not make one. Claude Code is denied `pmail aviso`, and `pmail` refuses where `PMAIL_ASSISTANT` is set. Codex
has a shell, which can unset that, but its sandbox writes nowhere but in its scratch folder: the service makes or
removes an alert only when the command left the same words in the profile (`app/src/alerts/consent.rs`), which takes
writing there. Nothing but `PMAIL_ASSISTANT` keeps Antigravity from it. An agent of the person's own that may run `pmail` freely, outside a sandbox, can create alerts.

## Accounts and sign-in

`app/src/accounts.rs` (`Profile`) owns the store and the engine and implements what the settings screen calls.

### New account (Adicionar conta)

As Thunderbird's account setup (`mail/components/accountcreation`), in `pmail-autoconfig`. From the name, address
and password it asks, all at once:

1. the provider's own autoconfig file (`autoconfig.<domain>`, `<domain>/.well-known/autoconfig`);
2. Thunderbird's ISP database (`live.thunderbird.net`);
3. both again for the domain the MX records point at;
4. Exchange Autodiscover (POX), signed in with NTLM, trying the user names Windows servers commonly take (the
   address, the local part, `DOMAIN\user`);
5. when none answers, the usual host names (`imap.`, `mail.`, `smtp.`) probed on the usual ports, and the usual EWS
   addresses.

The results are ranked: Exchange when Autodiscover signed in with the password, then Google, then the IMAP settings
by source (the provider's file, the ISP database, the MX's), then the guess. The one picked is tested by signing in
before the account is saved. A Gmail address, or a domain whose MX is Google's (Google Workspace), goes to Google's
sign-in instead of a password.

### Google

`pmail-google` runs the installed-app OAuth flow: a loopback port, the browser on Google's consent page, PKCE, then
the code exchanged for tokens. The refresh token is kept as the `oauth://accounts.google.com` login; access tokens
are refreshed in memory. One token covers Gmail (IMAP `imap.gmail.com:993` and SMTP `smtp.gmail.com:465` with
XOAUTH2, through `pmail-imap`), Google Calendar (its REST API) and Google Contacts (`CardDAV`). The scopes are
`openid`, `email`, `https://mail.google.com/`, Calendar, `CardDAV` and `gmail.settings.basic`, which creating a filter
needs; a sign-in from before it was asked for keeps working for the rest. The Gmail API has to be on in the client's
Google project for the filters. `pmail entrar <conta>` signs in again from a terminal: it answers Google's page and the
service waits for the browser.

The OAuth client is not in the repository: it is built in from `PMAIL_GOOGLE_CLIENT_ID` and
`PMAIL_GOOGLE_CLIENT_SECRET`, or read from `google-client.json` in the user's config folder.

### Exchange

EWS with NTLM: the account keeps the EWS URL and the sign-in user, the password is the `ews://<host>` login. Mail,
calendar and the Contacts folder all go through the same URL.

### Administration

An Exchange account may also administer its organization: mailboxes, distribution groups, mail contacts and the
directory's user accounts, with the account's own login (it has to be an Exchange and domain administrator).
`pmail-admin` reaches both without Windows:

- **Exchange**: the cmdlets of Exchange's remote PowerShell (`/PowerShell/` on the Exchange server), over WinRM on
  HTTP sealed with Kerberos (`kerberos.rs`, `winrm.rs`). The ticket comes straight from the domain controller with the
  login (`sspi`, pure Rust); the messages are PSRP (`psrp-rs`) over that transport (`powershell.rs`). Exchange's
  session allows only its cmdlets, so each operation is a few cmdlets with typed parameters, never a script, and a
  password goes as a `SecureString` sealed with the session's key (`exchange.rs`).
- **Directory**: LDAPS (port 636) with a simple bind of `user@domain` (`directory.rs`): users, groups, units,
  password resets (`unicodePwd`), unlocking, enabling. A certificate the system does not trust is used only once it is
  trusted in the settings, by its SHA-256, and pinned from then on.
- **Detection** (`detect.rs`): the controller's root DSE gives the domain and the configuration partition, which lists
  the Exchange servers; their names are looked up through the controller's own DNS first (`dns.rs`).

PMail never resets the password of the account it signs in with, nor disables it. A new password is generated when
none is typed (`password.rs`) and shown once. `app/src/organization.rs` is what the window and the commands call
(`Organizations`, `Organization`); the profile answers with a `pmail_admin::Admin` per account, reached on first use
and kept, and `SampleOrganizations` answers in memory for `--sample` and the tests.

## The window

- **Rail** (left edge): Mail, Calendário, Contatos, Administração (when an organization is set up), then
  Configurações and the avatar (the first account's settings).
- **Sidebar**: Favoritos (the unified Entrada, VIPs, Sinalizadas, Enviadas, Arquivo, Lixeira across every account),
  then each account under its name, collapsible, with its own folders, its sync problem, "+" for a new folder and a
  gear for its settings; "+" by Contas adds an account.
- **List and reader**: the place picked, read from the store; opening a message reads its kept body, else fetches it.
- **Message body** (`body.rs`, `body/`, `window/page.rs`): Blitz lays the HTML out in the mail's desktop width,
  shrunk to the pane when wider, and paints it into a recorded scene. That scene becomes a page of fills, strokes,
  pictures and text runs; each run keeps the words, font and cluster edges the layout gave it, and the window shapes
  it with its own text system and puts every glyph where the layout put its cluster, so letter spacing, justified
  lines and right-to-left text show as laid out, sharp at any scale and selectable: drag, Shift-click, double click
  for a word, triple click for a paragraph, Ctrl+A for all, Ctrl+C to copy, in reading order. A `text-shadow` is the
  run's words drawn again (an echo), so they copy once. What the window cannot draw itself (gradients, box shadows,
  dashed or round-capped lines, filters, blend modes, masks, and anything inside a rounded clip) is painted on the
  CPU at the screen's scale into pictures (`body/raster.rs`), neighbours sharing one. Pictures, stylesheets and
  fonts load through `body/web.rs`: `data:` addresses at once, the web in the background with a shared cache (a
  failed address is tried again after a minute), and the body is laid out again once the addresses it waits on
  arrive. Before layout, `body/markup.rs` rewrites what Blitz does not lay out: a picture named only by `srcset`
  (picked for the screen's density) or its `<picture>`'s sources, a video's poster, a table's caption, and the
  column widths a table's later rows give (Blitz reads only the first row); image-map areas become links. Rules
  ahead of the mail's own CSS give tables and pictures their `align`; a user-agent rule makes cells ignore
  `max-height` and `max-width`, as in browsers, even against the mail's `!important`. Links are areas over the page.
- **Compose**: "De" picks the identity (one per account); To and Cc complete from the address books, most-used first.
- **Settings**: Geral, then per account Configurações da conta (name, identity, signature), Configurações do servidor
  (server, password, check interval, deleting), Redação (signing replies and forwards), for an Exchange account
  Administração do Exchange (Detectar, the certificate to trust, Salvar, Testar conexão, Desativar), and Adicionar
  conta.
- **Contatos**: the books, a contact list with search, the card editor, and "Escrever" to compose to a contact.
- **Administração** (`administration.rs`, `administration/`): the organization, its sections (Caixas de correio, Grupos
  de distribuição, Contatos de email, Usuários do AD), the section's list with search and "Novo", and the picked
  item's card: a group's members, a mailbox's use and delegates (full access, send as, send on behalf), a user's
  account state and groups, each list adding through a search and taking away with ✕. The forms make and change
  each kind; deleting, disabling and removing a mailbox ask first; a password set is shown once with Copiar.

## Moving from older versions

Versions before the profile kept the Exchange account in `exchange.env`, the Google account in `google.json` with its
refresh token in the system keyring, and the settings in `settings.json`, all in the config folder
(`~/.config/pmail`). On first start the app moves each into the profile, the passwords and token into `logins`, and
then removes the old file and keyring entry (`app/src/accounts/legacy.rs`).

## The tray

The icon, its menu and the notifications are the service's: "Abrir PMail", a click on the icon or on a notification
opens the window or brings it forward, and "Sair" ends PMail. With no tray in the session the service runs without the
icon, and tries again every 30 seconds.

- `app/src/desktop/tray/linux.rs`: a StatusNotifierItem served on the session bus (ksni over zbus), no GTK.
- `app/src/desktop/tray/windows.rs`: `Shell_NotifyIcon` on a hidden window of its own thread, put back when Explorer
  restarts; new mail shows as the icon's balloon.
- `app/src/desktop/notify.rs`: freedesktop notifications on Linux; a click opens the window on that message.
- `app/src/newmail.rs`: what a notification says. The service reads the store when its version moves: the inbox's
  unread count for the icon, and the mail that has arrived (`Store::take_arrived`), announced unless the window says it
  is in front. A message is new when a sync of a folder whose first complete sync is done adds it (`messages.fresh`,
  `folders.primed`): a new account's first fill, a sync started over and older messages fetched below the kept ones are
  not. More than three at once become one summary.

## Agents

Agents (Claude Code, Codex, Antigravity, or anything that runs a command) work the mailbox through the binary itself:
a first argument that names a command (`pmail buscar fatura`, `pmail ler 42`, `pmail rascunho --responder 42`) runs
it in the profile's service over its socket, starting `pmail --background` when none runs, prints the answer
and ends. A word that names none is an error: only `pmail` alone opens the window. `app/src/cli.rs` parses and runs the commands against the same `Mailbox` the window uses, so a command and
the window always agree. Answers are built to cost few tokens: one tab-separated line per message (id, date, marks,
sender, subject), a message's text as plain paragraphs cut at 4000 characters, and errors as one `erro:` line on
stderr with exit code 1.

`pmail --headless` serves the same commands on a machine with no screen: it holds the profile and syncs it, with no
window, tray nor notifications. The accounts come in a copied profile (`pmail.db` and `key.bin`). A draft has
no window to open in there, so `pmail rascunho` fails and `pmail enviar` needs the sending setting on.

The settings' `agents` decide what a command may change: with sending off, `pmail enviar` opens the message in the
window's compose sheet instead, as `pmail rascunho` always does; with moving off, `mover`, `arquivar`, `apagar`,
`pasta`, `filtro` and `contatos limpar` fail. `aviso` changes no mail and depends on no setting. `apagar` only moves to
the trash. `pmail admin` (`app/src/cli/admin.rs`) reads and changes the organization (groups and their members,
mailboxes, mail contacts, users, password resets and unlocking) only when the settings let agents administer; a reset
never takes a password on the command line, it makes one and answers it.

`plugins/pmail` is the plugin that teaches an agent the commands (`skills/pmail/SKILL.md`), with a manifest for each
agent: `.claude-plugin`, `.codex-plugin` and `.antigravity-plugin`. The repository is its marketplace:
`.claude-plugin/marketplace.json` for Claude Code and `.agents/plugins/marketplace.json` for Codex; Antigravity
installs the plugin folder from its GitHub URL.

The window's assistant (✦ in the reader's toolbar, Ctrl+J) is a panel beside the reader. A question runs the agent
picked in Ajustes › Agentes headless (`app/src/assistant.rs`): `claude -p` with stream-json output and only
`Bash(pmail:*)` allowed, or `codex exec --json`, in a scratch folder, with this PMail's own folder first on the PATH so
`pmail` is the running one. The instructions name the open place and message; the JSON stream is read line by line
into the steps (the commands it ran, shown in grey), the answer and the end, and the session id goes on into the next
question with the same agent. The window gets its `assistant::Runner` through `Setup`, so the tests script the agent.

## Updates

CI publishes every push to main as the GitHub release `latest`: one binary per platform (`pmail-linux-x86_64`,
`pmail-windows-x86_64.exe`), each as soon as it is built, and the manifest `pmail-latest.json` with the version and each
file's sha256. The first system ready starts the version's manifest and the other adds its entry; a PMail that finds no
file for its system there has nothing to install yet. A build's version is the crate's plus the commit count
(`0.1.0.412`, `app/build.rs`); the release workflow works it out once and builds with it as `PMAIL_RELEASE`, so the
binaries and the manifest say the same.

The service reads the manifest every minute (`app/src/service/updates.rs`, `app/src/update.rs`), so a version is in
place as soon as CI publishes it, whether a window is open or not. With "Instalar atualizações automaticamente" (the
default) the binary is downloaded, checked against the sha256, put in place of the running one, which is kept as
`<exe>.old`, and has to run (`pmail ajuda`) or the old one goes back. Set to ask, or when the binary is not the user's to
replace (a system package), the window only offers it.

Then the service hands the profile over: it waits for the requests under way to end (a message being sent, a Google
sign-in being waited for), takes no more, stops syncing, lets the tray and the profile go, starts the new binary with
`PMAIL_ALIVE` and waits up to 30 seconds for it to write its process id there, then ends. A command or a window's call
that comes meanwhile asks again. A new binary that does not come up is stopped and the old one put back, and the old
service carries on; that version is not tried again by itself.

`pmail --headless` becomes the new version in the same process instead (`exec`), so a service manager keeps following
it. On Windows it ends, for whatever started it to start it again.

A PMail from before the service had its own process moves by itself: its own update starts the new binary with
`--background`, which is the service, or without it when its window was open, which is the window, and that starts the
service. The login entry runs the same command as before.

The Linux binary is built on Ubuntu 24.04 for its glibc: an image change would leave older systems out.
