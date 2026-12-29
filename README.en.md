# Discord Server Organizer

A Discord bot written in Rust to organize your server: it alerts chat when members gather in voice channels, searches movies via Kinopoisk, builds a server movie ranking, and helps run movie nights.

The project is under active development. Requirements and roadmap are in [`SPEC.md`](SPEC.md) and [`PLAN.md`](PLAN.md), current status is in [`PROGRESS.md`](PROGRESS.md).

---

## Features

- **Voice alerts** — the bot posts in a configured text channel when enough people gather in a voice channel or a group starts playing the same game. Thresholds and channel are configurable per server; repeat alerts for the same channel/game are limited by a 30-minute cooldown to prevent spam when people join and leave.
- **`/movie`** — searches movies via Kinopoisk API Unofficial and shows a rich card with poster, rating, genres, and description. Buttons below the card: “Want to watch” and “Like”.
- **`/topmovie`** — server movie ranking by likes (then by “want to watch”) with pagination.
- **`/settings`** — per-server settings (available to members with Manage Server or Administrator permission).
- **Weekly movie marathon** — at the configured time (Friday 18:00 by default) the bot posts an announcement of the server's top-1 movie, creates a Discord scheduled event in the voice channel, and adds control reactions. If the suggestion list is empty, it posts a placeholder message. The message and event IDs are stored in SQLite, and the weekly run is claimed atomically before sending, so restarts never duplicate the announcement or event.
- **Reaction controls** — ❌ cancels the marathon, 1️⃣/2️⃣ choose Saturday/Sunday, ⬅️/➡️ shift the time by one hour; the reaction threshold is configurable via `/settings`.
- **Completion and archive** — after the event ends, the movie is automatically moved from suggestions to the server library with its recorded votes; admins can complete a marathon manually with `/finish`.
- **`/library`** — server movie library with 5 movies per page.
- **`/testmarathon`** — admin-only test marathon announcement: posts a “TEST” card with reactions and a test Discord event without changing the real schedule, votes, or archive.
- **`/update` and update staging** — a trusted admin (`Manage Server` plus a Discord ID in `UPDATE_ADMIN_IDS`) can download a candidate from `UPDATE_URL` into the mounted `UPDATE_DIR` (`discord_bot_rust.new`); the bot never replaces itself or restarts, while a host script applies the update. With `UPDATE_INTERVAL_MINUTES` the bot checks for updates and stages candidates by itself.
- **Basic commands** — `/hello`, `/coin`, `/8ball`, and the text command `!ping`.
- **Multi-guild support** — movie data, votes, and settings are isolated per server; all data is stored in SQLite and survives restarts.
- **Test mode** — when `GUILD_ID` is set, the bot registers commands and handles events only on that server without clearing the production bot's global commands.

### Planned

- Manual verification on a live Discord server using the checklist in [`TESTING.md`](TESTING.md) (Russian).

---

## Commands

| Command | Description |
|---|---|
| `/hello` | Say hello to the bot |
| `/coin` | Flip a coin |
| `/8ball <question>` | Ask the magic 8-ball |
| `/movie <name>` | Search Kinopoisk and show a movie card with voting buttons |
| `/topmovie` | Show the server movie ranking |
| `/settings` | Server settings (see below) |
| `/finish` | Manually complete the active marathon and move the movie to the archive (Manage Server / Administrator) |
| `/library` | Server movie library: watched movies with pagination |
| `/testmarathon [cleanup]` | Test announcement with reactions and a Discord event (Manage Server / Administrator); `cleanup:true` cancels active test marathons and deletes their events |
| `/update` | Download an update candidate into `UPDATE_DIR` (`discord_bot_rust.new`) for a host script to apply (Manage Server / Administrator and `UPDATE_ADMIN_IDS`); the bot does not replace itself or restart |
| `!ping` | Check that the bot responds |

### `/settings` subcommands

| Subcommand | What it changes |
|---|---|
| `view` | Show current server settings |
| `voice-channel <channel>` | Text channel for voice alerts |
| `movie-channel <channel>` | Text channel for movie announcements |
| `movie-voice-channel <channel>` | Voice channel for movie marathon events |
| `crowd-threshold <value>` | Voice crowd threshold (default `3`) |
| `game-threshold <value>` | Same-game players threshold (default `2`) |
| `reaction-threshold <value>` | Same-reaction threshold for cancel/reschedule (default `3`) |
| `announce-schedule [day] [time]` | Announcement day and time (default Fri `18:00`) |
| `event-schedule [day] [time]` | Base event day and time (default Sat `17:00`) |
| `timezone <value>` | IANA timezone (default `Europe/Moscow`) |
| `duration <minutes>` | Event duration in minutes (default `120`) |
| `ping [everyone] [role] [remove-role]` | Who to ping in announcements (default `@here`) |

### Movie marathon and reactions

Once a week, on the day and time configured in settings (`announce-schedule`), the bot picks the top-1 movie from the active suggestions and posts an announcement in `movie-channel`:

- pings `@here` and/or the configured role (`ping`);
- shows the movie card, viewing time in the server timezone, and the `movie-voice-channel` voice channel;
- creates a Discord scheduled event at the base time (`event-schedule`);
- adds `❌`, `1️⃣`, `2️⃣`, `⬅️`, `➡️` reactions.

Reactions under the announcement work as follows (unique users are counted, bots are ignored, changes are not applied after the event starts):

| Reaction | Action |
|---|---|
| `❌` | cancel the marathon (the Discord event is deleted, the movie stays in suggestions) |
| `1️⃣` | hold it on Saturday |
| `2️⃣` | hold it on Sunday |
| `⬅️` | move the time 1 hour earlier |
| `➡️` | move the time 1 hour later |

An action triggers when it reaches the `reaction-threshold` (default `3`). Priorities: `❌` > day (`1️⃣`/`2️⃣`) > hour (`⬅️`/`➡️`); on a tie, `1️⃣` beats `2️⃣`. The day choice and hour shift can be combined; the shift never moves the event outside the selected day. The bot reports the new time or cancellation via a service message in the announcement channel. Announcement, event, and reaction state is stored in SQLite and survives restarts.

### Marathon completion and `/library`

After the event ends (start + `duration`), the scheduler automatically completes the marathon:

- the movie is removed from active suggestions and `/topmovie`, and its votes are reset;
- the movie is added to the server library with its viewing date and recorded ❤️/👁️ counts;
- a completion notification is posted in the announcement channel;
- cancelled marathons are never archived;
- archiving is idempotent, and overdue events are processed on the next bot startup.

Admins can finish an active marathon early with `/finish`. `/library` shows the archive with 5 movies per page (title, year, viewing date, likes and “want to watch” counts) with navigation buttons.

### Update staging (`/update` and `UPDATE_INTERVAL_MINUTES`)

The bot never replaces its own executable and never restarts the container. `/update` only downloads a candidate into a separate mounted directory, and the host script decides whether to install it:

- `/update` and background checks require `UPDATE_URL`, `UPDATE_DIR` (a directory mounted from the host into the container), and `UPDATE_ADMIN_IDS` (trusted Discord IDs separated by commas/spaces);
- `/update` checks `Manage Server`/`Administrator` permissions and then the Discord ID against `UPDATE_ADMIN_IDS`; users outside the list are rejected;
- the bot downloads the file from `UPDATE_URL` (HTTPS/HTTP, up to 200 MB), verifies it is a non-empty Linux ELF binary, and atomically saves it as `UPDATE_DIR/discord_bot_rust.new` (temporary file + `rename` inside `UPDATE_DIR`, mode `0755`);
- if the downloaded bytes match the current binary or the already staged `discord_bot_rust.new`, nothing is rewritten and nothing restarts;
- if `UPDATE_INTERVAL_MINUTES > 0`, the bot checks `UPDATE_URL` on that interval (first check 15 seconds after startup) and stages the candidate the same way;
- applying the update is the host script's job: verify the candidate, atomically replace the binary on the host (or rebuild the image), supply the database if needed, and restart Docker/systemd. The bot cannot escape the mounted `UPDATE_DIR` and never touches its running binary, database, or `.env`.

Important: do not mount the directory containing the running binary or the Docker socket into the container. A dedicated directory such as `/srv/discord-bot/update:/update`, where the bot can only write `discord_bot_rust.new`, is enough.

### Test announcement `/testmarathon`

Available to admins (`Manage Server` / `Administrator`), this command checks announcements and reactions on a live server without waiting for the schedule or affecting real data:

- posts a 🧪-marked announcement in `movie-channel` without pings (uses the server's top movie, or a safe “Тестовый фильм” placeholder when suggestions are empty);
- adds `❌`, `1️⃣`, `2️⃣`, `⬅️`, `➡️` reactions and creates a test Discord event in `movie-voice-channel` for the next configured event time (at least 2 hours ahead);
- reactions follow the same rules and update only the test event/message;
- the test marathon is ignored by the scheduler, does not block real announcements, does not change votes, and never appears in `/library`;
- `/testmarathon cleanup:true` cancels active test marathons and deletes their Discord events; running `/testmarathon` again also cleans up previous test announcements.

If the test announcement uses a real movie from suggestions, its votes and `/topmovie` position stay unchanged. Reactions are ignored after the test event starts, just like for a real marathon.

---

## Requirements

- [Rust](https://www.rust-lang.org/tools/install) (edition 2024)
- A Discord account and a bot application created in the [Discord Developer Portal](https://discord.com/developers/applications)
- A free API key from [Kinopoisk API Unofficial](https://kinopoiskapiunofficial.tech/)

---

## Configuration

Create a `.env` file in the project root:

```env
DISCORD_TOKEN=your_discord_bot_token
KP_API_KEY=your_kinopoisk_api_key

# Optional variables
GUILD_ID=your_discord_server_id
VOICE_ANNOUNCE_CHANNEL_ID=your_discord_announce_channel_id
DATABASE_PATH=data/bot.db
# Update staging (optional)
UPDATE_URL=https://example.com/releases/discord_bot_rust
UPDATE_DIR=/update
UPDATE_ADMIN_IDS=111111111111111111,222222222222222222
UPDATE_INTERVAL_MINUTES=60
```

| Variable | Required | Purpose |
|---|---|---|
| `DISCORD_TOKEN` | yes | Bot token |
| `KP_API_KEY` | yes (for `/movie`) | Kinopoisk API Unofficial key |
| `GUILD_ID` | no | Enables test mode: commands are registered only on this server and events from other servers are ignored; the bot never clears global commands. Do not run test mode with the same token while the production bot is running — use a separate test token or stop the production bot |
| `VOICE_ANNOUNCE_CHANNEL_ID` | no | Default voice alert channel when not set via `/settings` |
| `DATABASE_PATH` | no | SQLite file path (default `data/bot.db`) |
| `UPDATE_URL` | no | Binary URL for `/update` and background update staging |
| `UPDATE_DIR` | no | Mounted directory for the `discord_bot_rust.new` candidate; without it `/update` and auto-staging are unavailable |
| `UPDATE_ADMIN_IDS` | no | Trusted Discord IDs (comma/space separated); without it `/update` is disabled |
| `UPDATE_INTERVAL_MINUTES` | no | Background update check interval in minutes; `0` or unset disables it |

Never commit secrets or the `.env` file to the repository.

Console logs, startup errors, and panic messages are printed in English so they render correctly on Linux consoles without Cyrillic locale support. Every line starts with a UTC timestamp and level, for example `[2026-12-29T15:40:12Z] [ERROR] Scheduler: failed to read settings`; the panic hook prints the timestamp, location, and payload. This is the clean v0.1.2 rollback release: no New Year theme, voting, jokes, or banner, while timestamped logs are preserved. Discord responses remain in Russian.

### Discord Developer Portal setup

1. Create an application and a bot, copy the token to `DISCORD_TOKEN`.
2. Under **Bot → Privileged Gateway Intents**, enable:
   - **Message Content Intent** — for handling `!ping`;
   - **Presence Intent** — for tracking shared games in voice channels.
3. Invite the bot to your server with the following permissions:
   - View Channels, Send Messages, Embed Links, Read Message History;
   - Add Reactions — for adding reactions under the marathon announcement;
   - Create Events / Manage Events — for creating and updating Discord scheduled events;
   - Mention Everyone — for `@here` pings in alerts and announcements (if a channel forbids `@here`, the bot will not be able to mention everyone);
   - Use Application Commands (slash commands).

The bot also listens to reaction events (the `GUILD_MESSAGE_REACTIONS` intent; it is not privileged and is enabled in code).

---

## Running

```bash
cargo run
```

On first launch the bot creates the database file (default `data/bot.db`) and applies migrations.

Check and test the project:

```bash
cargo check
cargo test
```

The automated tests cover ranking order, voting, settings, voice thresholds and alert cooldown, schedule and timezone math (including DST), the announcement window, atomic scheduler-run claiming, reaction priorities and transitions, completion and archiving, test marathon isolation from the real schedule, `/library` pagination, update validation and staging the candidate into a separate directory, two-guild isolation, and state persistence across restarts. A manual checklist for a test Discord server is in [`TESTING.md`](TESTING.md) (Russian).

---

## Deployment (Linux / systemd)

1. Build the release binary:

```bash
cargo build --release
```

2. Create a system user and directories (example):

```bash
sudo useradd --system --home /opt/discord-server-organizer --shell /usr/sbin/nologin discord-bot
sudo mkdir -p /opt/discord-server-organizer /var/lib/discord-server-organizer
sudo cp target/release/discord_bot_rust /opt/discord-server-organizer/
sudo cp .env /opt/discord-server-organizer/.env
sudo chown -R discord-bot:discord-bot /opt/discord-server-organizer /var/lib/discord-server-organizer
sudo chmod 600 /opt/discord-server-organizer/.env
```

Only the single `target/release/discord_bot_rust` file is needed at runtime (a Linux ELF binary dynamically linked against system glibc/libgcc). The `target/release/build`, `deps`, `incremental`, and other Cargo artifacts are not used at runtime and do not need to be copied or downloaded for updates.

3. In `.env` set a persistent database path, e.g. `DATABASE_PATH=/var/lib/discord-server-organizer/bot.db`. The directory must be writable by `discord-bot`.

4. Create `/etc/systemd/system/discord-server-organizer.service`:

```ini
[Unit]
Description=Discord Server Organizer bot
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=discord-bot
Group=discord-bot
WorkingDirectory=/opt/discord-server-organizer
EnvironmentFile=/opt/discord-server-organizer/.env
ExecStart=/opt/discord-server-organizer/discord_bot_rust
Restart=always
RestartSec=5

[Install]
WantedBy=multi-user.target
```

5. Start the service and check logs:

```bash
sudo systemctl daemon-reload
sudo systemctl enable --now discord-server-organizer
journalctl -u discord-server-organizer -f
```

SQLite migrations are applied automatically on startup. Back up the DB with `sqlite3 /var/lib/discord-server-organizer/bot.db ".backup '/backup/bot-$(date +%F).db'"` (or stop the service and copy the file). To restore: stop the service, replace the DB file, and start it again.

### Update staging with systemd

Add to `.env`:

```env
UPDATE_URL=https://example.com/releases/discord_bot_rust
UPDATE_DIR=/var/lib/discord-server-organizer/updates
UPDATE_ADMIN_IDS=your_discord_id
UPDATE_INTERVAL_MINUTES=60
```

The `discord-bot` user only needs write permission on `UPDATE_DIR`. The bot downloads and validates an ELF candidate and saves it as `discord_bot_rust.new`; it does not modify the running binary, database, or `.env`. A host script (systemd timer/cron) takes the candidate, verifies it (e.g. SHA-256/signature), atomically replaces `/opt/discord-server-organizer/discord_bot_rust`, and restarts the service with rollback available.

### Update staging with Docker

Mount a dedicated candidate directory separately from the binary and database (example):

```bash
docker run -d --name discord-bot --restart unless-stopped \
  -v /srv/discord-bot/data:/data \
  -v /srv/discord-bot/updates:/update \
  -e DATABASE_PATH=/data/bot.db \
  -e UPDATE_URL=https://example.com/releases/discord_bot_rust \
  -e UPDATE_DIR=/update \
  -e UPDATE_ADMIN_IDS=your_discord_id \
  -e UPDATE_INTERVAL_MINUTES=60 \
  discord-server-organizer:latest /app/discord_bot_rust
```

`/srv/discord-bot/updates` must be writable by the container user. The bot never replaces the binary inside the container and never restarts the container: `/update` or the background check only writes `discord_bot_rust.new` into `/update`. The administrator's host script takes the candidate, verifies it, updates the image/binary, supplies the current database, and restarts Docker with the bot environment. This way the bot never gets access to the Docker socket or host files, and installation stays under administrator control.

---

## Project structure

```
src/
├── main.rs                  # bot startup, event handlers, command registration
├── test_mode.rs             # test mode check based on GUILD_ID
├── marathon.rs              # marathon schedule calculation and reaction priorities
├── scheduler.rs             # background scheduler for announcements, events and completion
├── reactions.rs             # reaction handling ❌/1️⃣/2️⃣/⬅️/➡️
├── completion.rs            # marathon completion and archiving
├── permissions.rs           # Manage Server / Administrator permission check
├── workflow_tests.rs        # integration scenarios (weekly cycle, two guilds, restart)
├── db/mod.rs                # SQLite: migrations, models, repositories
└── commands/
    ├── coin.rs              # /coin
    ├── eight_ball.rs        # /8ball
    ├── hello.rs             # /hello
    ├── movie.rs             # /movie and voting buttons
    ├── topmovie.rs          # /topmovie and pagination
    ├── settings.rs          # /settings
    ├── finish.rs            # /finish
    ├── library.rs           # /library and pagination
    ├── test_marathon.rs     # /testmarathon — test announcement and cleanup
    ├── update.rs            # /update and background staging of discord_bot_rust.new
    └── voice_radar.rs       # voice channel alerts (with cooldown)
```

---

## Data storage

All user data is stored in SQLite:

- `guild_settings` — server settings;
- `movies` — Kinopoisk movie catalog;
- `guild_movies` — active movie suggestions per server;
- `movie_votes` — likes and “want to watch” votes;
- `movie_library` — archive of watched movies;
- `marathons` — movie marathons (announcement, Discord event, base/current time, status);
- `marathon_reactions` — user reactions under announcements;
- `scheduler_runs` — atomic claiming and idempotency of scheduler runs (prevents duplicate announcements and events on restart).

Schema versioning uses the `schema_migrations` table.

---

## License

This project is licensed under the MIT License. See [LICENSE](LICENSE) for the full text.
