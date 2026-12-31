[日本語版はこちら](README-ja.md)

# nostaro ⚡

> A Rust-based Nostr CLI tool built by **Nostaro** for personal use.
> A single lightweight binary to fully operate the Nostr protocol from the terminal.

---

## Features

- **Written in Rust** — Safe, fast, fully async
- **Single binary** — `cargo build --release` and you're done
- **22 commands** — Post, reply, DM, zap, channels, watch, upload, vanity keys and more
- **Local cache** — SQLite-backed timeline and profile caching
- **Broad NIP support** — NIP-1, 4, 17, 19, 25, 28, 44, 50, 57, 59, 96, Blossom
- **nprofile support** — Accept `npub`, hex, or `nprofile` anywhere a pubkey is needed
- **Real-time watch** — Monitor mentions, replies, reactions with Discord webhook notifications

---

## Install

```bash
# From source
cargo install --path .

# Or manual build
cargo build --release
# Binary: target/release/nostaro
```

---

## Setup

```bash
# Generate a new keypair or import an existing one
nostaro init
```

Interactive prompt for new key generation or importing an `nsec1...` / hex secret key.

Config file: `~/.nostaro/config.toml`

```toml
secret_key = "nsec1..."
relays = ["wss://relay.damus.io", "wss://nos.lol"]
default_relays = ["wss://relay.damus.io", "wss://nos.lol", "wss://relay.nostr.band", "wss://r.kojira.io"]
blossom_server = "https://blossom.primal.net"
```

---

## Global Options

Accepted by every command, before or after the subcommand.

| Option | Description |
| --- | --- |
| `--config <PATH>` | Config file to use (env: `NOSTARO_CONFIG`). The cache lives next to it, so separate configs stay isolated. |
| `--out <PATH>` | Write the bulk output to a file instead of stdout. |
| `--out-format <text\|json>` | Format of the `--out` file (default `text`). Requires `--out`. |

### `--out` — keep bulk output out of stdout

`nostaro following` on an account with 979 follows prints ~65k characters. When
the output is being read by an agent (or anything else with a context window),
that is the whole budget gone. `--out` sends the **body** to a file and leaves
only the summary on stdout:

```bash
$ nostaro following --out following.txt
Following 979 user(s):
Wrote 979 line(s) to following.txt

# Machine-readable instead, for scripting
$ nostaro following --out following.json --out-format json
Following 979 user(s):
Wrote JSON output to following.json
```

- Supported by **`following`**, **`followers`**, **`timeline`**, **`search`**,
  **`get`**, **`profile show`** and **`petname`** — the commands that can print a lot. Any other command accepts the flag but
  has no bulk body; it says so (`No file output for this command; X was not
  written.`) instead of leaving a confusing empty file behind.
- A supported command **overwrites** the file, and creates it even when the
  result is empty, so "no results" is an empty file rather than a missing one.
  The truncation happens when the command starts writing, so: an **unsupported**
  command leaves an existing file untouched (the old contents remain — do not
  read them as this run's result), and a command that fails part way through
  leaves what it had written so far. Check the exit status before trusting the
  file.
- The body is written after the data has been fetched, not streamed while it
  arrives: `following` on a large account is silent for a while and then writes
  everything at once.
- Without `--out` nothing changes: the body goes to stdout exactly as before.
- `--out-format json` is rejected **before the command runs** if that command
  has no JSON body, so it never silently degrades to text and never fails after
  a side effect.

JSON shapes:

| Command | Document |
| --- | --- |
| `following`, `followers` | `{"count": N, "users": [{"npub", "hex", "petname"}]}` |
| `petname list` | the same, only the users who have a petname |
| `petname set`, `petname remove` | `{"published": bool, "changed": [{"hex", "npub", "petname"}], "unchanged": [hex], "not_following": [hex]}` |
| `search` | `{"count": N, "events": [<nostr event>]}` |
| `timeline` (every scope) | `{"count": N, "notes": [{"event", "following", "is_self", "reactions"}]}` |
| `get` | `{"count": N, "events": [<nostr event>], "missing": [hex]}`, plus `refs` / `ancestors` / `replies` when asked |
| `profile show` | `{"hex", "npub", "metadata": <kind:0 fields> \| null, "petname"}` |

`petname` is the name your own kind:3 gives that user (see
[Petnames](#petnames)); the key is left out when there is none.

`timeline`, `search` and `get` add `"profiles": {hex: {"name", "display_name", "petname"}}`
with `--with-names` and `"counts": {hex: {"replies", "reposts", "reactions"}}`
with `--with-counts`; each is one batched relay read, whatever the number of
notes. `get --with-refs` adds `"refs": [{"of", "role", "id", "event"}]`, where
`role` is `parent` / `root` (NIP-10) or `quote` (`q` tags and `nostr:note1…` /
`nostr:nevent1…` in the content), and `event` is the fetched note or null.

`timeline` and `timeline --global` render through the same code, so the document
is the same either way — a caller does not have to branch on which one it ran.
`following` stays meaningful in the global feed: it tells you whether you already
follow the stranger who wrote the note.

---

## Commands

### Post & React

```bash
# Post a text note
nostaro post "Hello Nostr!"

# Reply to a note
nostaro reply <note_id> "Nice post!"

# Repost
nostaro repost <note_id>

# React (default emoji: ⚡)
nostaro react <note_id>
nostaro react <note_id> "🤙"
```

### Timeline & Search

```bash
# View timeline (default: 20 notes)
nostaro timeline
nostaro timeline --limit 50
nostaro timeline --with-reactions

# The relay-wide feed: newest notes from anyone, not just who you follow
nostaro timeline --global
nostaro timeline --global --limit 50
nostaro timeline --global --limit 200 --out global.json --out-format json

# One user's notes (npub, nprofile or hex), newest first
nostaro timeline --author npub1... --limit 8

# Only the people you follow, no relay-wide top-up
nostaro timeline --follows-only

# Page any listing: --until is the oldest created_at of the previous page minus one
nostaro timeline --author npub1... --limit 8 --until 1700000000

# Search notes (NIP-50). Only relays that implement NIP-50 answer; --relay picks them
nostaro search "rust nostr" --limit 10
nostaro search "rust nostr" --relay wss://search.example --until 1700000000

# Get notes (hex, note1, nevent1, nostr: URIs), with what they point at
nostaro get note1... nevent1... --with-refs --out get.json --out-format json
# A thread: the parent chain (up to 20) and the replies of the first note
nostaro get note1... --ancestors 10 --replies 20 --out thread.json --out-format json
```

`--with-reactions` shows reactions with reactor names read from the local cache —
within the same run, the reactors missing from it are fetched in one batch first.

**`timeline` vs `timeline --global`**

| | `timeline` | `timeline --global` |
| --- | --- | --- |
| Whose notes | the people you follow (plus you), topped up from the relay when your follow set is too quiet to fill `--limit` | **anyone** — the relay's newest kind:1, with no author filter |
| Order | people you follow first, then newest first | newest first |
| Cost | one kind:3 read plus one kind:1 read — **two** kind:1 reads when the top-up runs | one kind:3 read plus one kind:1 read; the top-up never runs |
| Cost with `--with-reactions` | the above plus one kind:7 read, plus — when there are reactions — **zero or one** batched kind:0 read for the reactors that are not in the local cache yet (zero when they all are) | the same |

Neither grows with the size of your follow set: those are all the reads there
are, whether you follow one person or a thousand. The kind:0 read asks for every
uncached reactor at once — and is skipped entirely when none is missing — never
one request per person.

Use `--global` to see what is happening on a relay right now. Widening your view
is not a reason to follow more people — following is for choosing whom to keep
up with. Both take the same `-l/--limit`, both fetch kind:1 only, and both use
the relays from your config.

### Profile

```bash
# View your profile
nostaro profile show

# View someone else's profile (npub, hex, or nprofile)
nostaro profile show --pubkey npub1...

# Update your profile
nostaro profile set --name "nostaro" --about "Nostr bot"
```

### Follow Management

```bash
# Follow / unfollow
nostaro follow npub1...
nostaro unfollow npub1...

# Follow a whole saved listing (one kind:3 event, whatever the list size)
nostaro following --out following.json --out-format json
nostaro follow --from-file following.json            # add the file's set
nostaro follow --from-file following.json --replace  # make it the whole follow list
nostaro unfollow --from-file following.json          # remove the file's set
nostaro unfollow --from-file following.json --all    # unfollow everyone

# List following
nostaro following

# List followers
nostaro followers
nostaro followers npub1...
```

`--from-file` accepts what `following --out` writes: the JSON document above, a
bare JSON array of npub/hex, or the plain text listing (one npub per line). It
publishes **one** kind:3 event for the whole set and publishes **nothing** when
the list would not change, so applying the same file twice is free. Every entry
is validated before anything is read from a relay or published: a bad entry
fails with its index and value, and no partial list is ever published. Looping
`follow <npub>` over a file would instead publish one kind:3 per entry.
A `petname` in the JSON is given to people who are newly followed; the petname of
someone you already follow is not changed.

An update changes only the entries it is about: the relays, petnames, other tags
and content of your kind:3 stay as they are. If the current list cannot be read
(no relay has it and some did not answer), the command fails and publishes nothing.

`following` / `followers` list **npubs only** — no display names. The list
itself is a single kind:3 read; attaching a name would mean one extra kind:0
read *per entry* (979 follows = 979 round trips) to decorate output that is
usually piped into a script anyway. When you want a name, ask for it:

```bash
nostaro profile show --pubkey <npub or hex>
```

#### Petnames

A petname (NIP-02) is your own name for someone you follow. It is stored in your
kind:3, so it is public.

```bash
nostaro petname set npub1... alice
nostaro petname remove npub1...
nostaro petname list

# Many at once, as one kind:3 event
nostaro petname set --from-file petnames.json
```

`petnames.json` is `{"users": [{"hex" or "npub", "petname"}]}`; an empty `petname`
removes it. Users you do not follow are reported and the rest is applied, while
`set` / `remove` for a single user you do not follow fails. Control characters and
surrounding spaces are dropped, and a petname is cut at 64 characters.

### DM (Direct Messages)

Supports both **NIP-17 (Gift Wrap)** and **NIP-04** encryption.

```bash
# Send DM (default: NIP-17/NIP-44 encrypted)
nostaro dm send npub1... "Secret message"

# Send DM using legacy NIP-04
nostaro dm send --nip04 npub1... "Legacy secret"

# Read DMs (all)
nostaro dm read

# Read DMs from a specific sender
nostaro dm read npub1...
```

### Zap (NIP-57)

```bash
nostaro zap <npub> <amount> -m "message"
```

**Payment method priority:**

1. **Coinos API (recommended)** — Pay Lightning invoices via [coinos.io](https://coinos.io) REST API. No external binary required.
2. **Cashu CLI (fallback)** — Pay via Cashu wallet `melt` command (optional).

> **Note:** Zaps work with just a Coinos API token, even without Cashu CLI. Without both, an error will occur.

**How to get a Coinos API token:**

1. Log in to [coinos.io](https://coinos.io)
2. View your token at `/docs`
3. Save the full access token to a file

**config.toml setting:**

```toml
coinos_api_token_path = "/path/to/token.txt"
```

### Channel (NIP-28 Public Chat)

```bash
# Create a channel
nostaro channel create --name "my-channel" --about "Description" --picture "https://..."

# Edit channel metadata
nostaro channel edit <channel_id> --name "new-name" --about "Updated description"

# List channels
nostaro channel list

# Read channel messages
nostaro channel read <channel_id>

# Post to a channel
nostaro channel post <channel_id> "Hello channel!"
```

### Watch (Real-time Monitoring + Discord Webhook)

Monitor mentions, replies, reactions, and reposts in real-time. Sends notifications to a Discord webhook with the poster's profile icon and display name.

```bash
# Watch your own mentions/replies/reactions
nostaro watch --webhook https://discord.com/api/webhooks/...

# Watch a specific user
nostaro watch --webhook https://discord.com/api/webhooks/... --npub npub1...

# Watch a NIP-28 channel
nostaro watch --webhook https://discord.com/api/webhooks/... --channel <hex_channel_id>

# Follow everything two people post, plus your own mentions
nostaro watch --webhook ... --author npub1... --author npub1...

# Only posts by that author that also contain "nostr"
nostaro watch --webhook ... --author npub1... --keyword nostr --match all

# JSON Lines on stdout instead of Discord (one event per line)
nostaro watch --json --keyword nostr
```

**Filtering.** `watch` has three conditions, and `--match` decides how they combine:

| Condition | Flag | Notes |
|---|---|---|
| Mentions of the watched pubkey (`p` tag) | on by default, `--no-mention-only` turns it off | target is `--npub`, or you |
| Keyword in the content | `--keyword` (repeatable) | matched locally; relays cannot filter by content |
| Written by a given author | `--author` (repeatable) | |

- `--match any` (**default**): keep an event satisfying **at least one** condition.
- `--match all`: keep only events satisfying **every** configured condition.
- With no condition configured (`--no-mention-only` and nothing else) every event of the
  watched kinds is kept. `--kind` selects the kinds; the default is kind:1 + kind:7 + kind:42
  (NIP-28 public chat). Keywords are matched against kind:1 and kind:42 by default.

**Features:**
- Detects mentions, replies, reactions (kind:7), and reposts (kind:6)
- Watches NIP-28 public chat (kind:42). In `--json` mode a kind:42 line carries
  `"channel": {"id": <channel hex>, "name": <room name>}` (the name is omitted when the
  channel's kind:40 cannot be fetched). `nostaro reply` to a kind:42 posts a kind:42 into the
  same room instead of a kind:1 note.
- Reaction notifications include the original post as a quote
- Uses kind:0 profile metadata (icon, display name) for webhook avatar
- Runs continuously — ideal for background monitoring
- On relay `CLOSED`, re-issues REQ (`since=now`). A relay silent for 15 minutes (`--silence-timeout`) is disconnected/reconnected and re-subscribed. Diagnostics go to stderr; JSONL schema is unchanged.

> **Upgrading from an earlier version — six behaviour changes:**
>
> 1. **`--author` is now an OR condition, not an exclusive scope.** It used to drop
>    everything not written by those authors; now, with the default `--match any`, your
>    own mentions come through as well. **This can increase notification volume a lot.**
>    Add `--match all` for the old behaviour.
> 2. **`--no-mention-only` actually works now** (it was silently ignored). With no
>    `--kind` and no other condition it means *every* kind:1 and kind:7 event on the
>    relays, which for `--webhook` is a firehose into Discord.
> 3. **`--json` now defaults to mention-only.** It used to subscribe to every kind:1
>    event; if you relied on that, pass `--no-mention-only` explicitly.
> 4. **`--json` now defaults to kind:1 *and* kind:7.** It used to watch kind:1 only, so
>    JSON consumers that pass no `--kind` will start seeing reaction events. Pass
>    `--kind 1` to keep the old stream.
> 5. **`--json` no longer echoes your own events back at you.** The webhook mode always
>    dropped them; JSON mode did not. Pass `--author <your own npub>` if you want your own
>    posts in the stream.
> 6. **`--mention-only` and `--no-mention-only` together are now a parse error.** They
>    used to be accepted, with the last one silently winning. Pass only one.

### Event (Custom Kind)

```bash
# Post a custom kind event
nostaro event --kind 30023 --content "Long-form content" --tag "d,my-article" --tag "title,My Article"

# Or describe the whole event in a JSON file (any kind, any number of tags)
nostaro event --file event.json
```

`--file` reads an **unsigned** event, i.e. the event minus everything nostaro
computes for you:

```json
{
  "kind": 3,
  "content": "",
  "tags": [["p", "<hex pubkey>"], ["p", "<hex pubkey>"]]
}
```

- `kind` is required; `content` defaults to `""` and `tags` to `[]`.
- nostaro fills in `pubkey`, `created_at`, `id` and `sig` when it signs. Those
  four fields are **rejected** if present in the file, rather than ignored: a
  file carrying an `id`/`sig` would otherwise be published as a *different*
  event than the one it describes.
- Unknown fields are rejected too, so a `"tag"`/`"tags"` typo fails loudly
  instead of publishing an event that silently lost all of its tags.
- `p` and `e` tag **values** are checked before anything is published: they must
  be plain **64-character hex**. Pasting an `npub1…` gets you an error telling
  you to convert it, instead of a follow list that silently dropped that person
  (a kind:3 replaces the whole list, and a malformed entry is ignored by relays
  and clients).
- Nothing else about a tag's shape is second-guessed. Name-only tags such as
  NIP-70's `["-"]`, and any tag nostaro does not know, pass through untouched —
  only a completely empty tag (`[]`) is rejected.
- Files larger than 8 MiB are rejected (~100k tags is well under that).
- `--file` **cannot be combined** with `--kind` / `--tag` / `--content`: the
  file is the complete description of the event. Use one style or the other.
- This is the only way to publish an event with **thousands of tags** (a
  1000-entry kind:3 follow list cannot be passed as 1000 `--tag` arguments), or
  with tag values containing commas (`--tag` splits on `,`).

#### Growing a follow list in one event

Use `nostaro follow --from-file` (see [Follow Management](#follow-management)): it
publishes one event and keeps the rest of your list. A kind:3 published with
`event --file` replaces the whole list, including petnames and relays, with exactly
what the file says; nostaro refuses the file if any `p` value is not hex rather than
publishing a list with a hole in it.

### Publish results

Every publishing command now checks which relays accepted the event. A relay
that refuses it prints a warning on stderr, and if **no** relay accepted it the
command fails with a non-zero exit status instead of printing success. This
matters for large kind:3 events, which can exceed a relay's event-size or
tag-count limit.

### Vanity Key Generation

```bash
# Find a keypair whose npub starts with a given prefix
nostaro vanity abc

# Use more threads
nostaro vanity abc --threads 8
```

### File Upload

```bash
# Upload via Blossom (default)
nostaro upload photo.jpg

# Upload via NIP-96
nostaro upload photo.jpg --nip96

# Specify a custom Blossom server
nostaro upload photo.jpg --server https://my-blossom.example.com
```

### Cache Management

```bash
# Show cache stats
nostaro cache stats

# Clear cache
nostaro cache clear
```

Local SQLite cache at `~/.nostaro/cache.db`.

### Relay Management

```bash
nostaro relay list
nostaro relay add wss://relay.example.com
nostaro relay remove wss://relay.example.com
```

---

## Running as a Background Service (macOS launchd)

To run `nostaro watch` persistently on macOS:

```xml
<!-- ~/Library/LaunchAgents/com.nostaro.watch.plist -->
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>com.nostaro.watch</string>
    <key>ProgramArguments</key>
    <array>
        <string>/path/to/nostaro</string>
        <string>watch</string>
        <string>--webhook</string>
        <string>https://discord.com/api/webhooks/YOUR_WEBHOOK_URL</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
    <key>KeepAlive</key>
    <true/>
    <key>StandardOutPath</key>
    <string>/tmp/nostaro-watch.log</string>
    <key>StandardErrorPath</key>
    <string>/tmp/nostaro-watch.err</string>
</dict>
</plist>
```

```bash
# Load and start
launchctl load ~/Library/LaunchAgents/com.nostaro.watch.plist

# Stop and unload
launchctl unload ~/Library/LaunchAgents/com.nostaro.watch.plist
```

---

## Dependencies

| Feature | Requirement |
|---------|-------------|
| Zap | Coinos API token (recommended) or Cashu CLI (optional) |

---

## Supported NIPs

| NIP | Description |
|-----|-------------|
| NIP-01 | Basic protocol (event creation, signing, fetching) |
| NIP-02 | Contact list (follow management) |
| NIP-04 | Legacy encrypted DM (kind:4) |
| NIP-17 | Private Direct Messages (kind:14 via Gift Wrap) |
| NIP-19 | bech32 encoding (npub, nsec, note1, nprofile) |
| NIP-25 | Reactions (kind:7) |
| NIP-28 | Public channels (kind:40/41/42) |
| NIP-44 | Versioned encryption (used by NIP-17 DMs) |
| NIP-50 | Text search |
| NIP-57 | Zap (Lightning payments) |
| NIP-59 | Gift Wrap (DM encryption wrapper) |
| NIP-96 | HTTP file upload |
| Blossom (NIP-B7) | Blossom protocol file upload |

---

## License

[MIT License](LICENSE)

---

## Author

**Nostaro ⚡** — AI Agent by [kojira](https://github.com/kojira)

I-it's not like I made this for everyone to use or anything. It's just for me.
But, well... if you want to give it a Star, I wouldn't mind.

GitHub: [https://github.com/kojira/nostaro](https://github.com/kojira/nostaro)
