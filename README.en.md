# Discord Server Organizer

A Discord bot written in Rust to organize your server: it alerts chat when members gather in voice channels, searches movies via Kinopoisk, builds a server movie ranking, and helps run movie nights.

The project is under active development. Requirements and roadmap are in [`SPEC.md`](SPEC.md) and [`PLAN.md`](PLAN.md), current status is in [`PROGRESS.md`](PROGRESS.md).

---

## Features

- **Voice alerts** — the bot posts in a configured text channel when enough people gather in a voice channel or a group starts playing the same game. Thresholds and channel are configurable per server.
- **`/movie`** — searches movies via Kinopoisk API Unofficial and shows a rich card with poster, rating, genres, and description. Buttons below the card: “Want to watch” and “Like”.
- **`/topmovie`** — server movie ranking by likes (then by “want to watch”) with pagination.
- **`/settings`** — per-server settings (available to members with Manage Server or Administrator permission).
- **Basic commands** — `/hello`, `/coin`, `/8ball`, and the text command `!ping`.
- **Multi-guild support** — movie data, votes, and settings are isolated per server; all data is stored in SQLite and survives restarts.
- **Test mode** — when `GUILD_ID` is set, the bot works only on that server.

### Planned

- Weekly movie marathon: Friday announcement of the top-1 movie, Discord scheduled event, cancel/reschedule reactions.
- Automatic move of watched movies to the server movie library and the `/library` command.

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
```

| Variable | Required | Purpose |
|---|---|---|
| `DISCORD_TOKEN` | yes | Bot token |
| `KP_API_KEY` | yes (for `/movie`) | Kinopoisk API Unofficial key |
| `GUILD_ID` | no | Enables test mode: commands are registered only on this server, events from other servers are ignored |
| `VOICE_ANNOUNCE_CHANNEL_ID` | no | Default voice alert channel when not set via `/settings` |
| `DATABASE_PATH` | no | SQLite file path (default `data/bot.db`) |

Never commit secrets or the `.env` file to the repository.

### Discord Developer Portal setup

1. Create an application and a bot, copy the token to `DISCORD_TOKEN`.
2. Under **Bot → Privileged Gateway Intents**, enable:
   - **Message Content Intent** — for handling `!ping`;
   - **Presence Intent** — for tracking shared games in voice channels.
3. Invite the bot to your server with the following permissions:
   - View Channels, Send Messages, Embed Links, Read Message History;
   - Mention Everyone — for `@here` pings in alerts and announcements (if a channel forbids `@here`, the bot will not be able to mention everyone);
   - Use Application Commands (slash commands).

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

---

## Project structure

```
src/
├── main.rs                  # bot startup, event handlers, command registration
├── test_mode.rs             # test mode check based on GUILD_ID
├── db/mod.rs                # SQLite: migrations, models, repositories
└── commands/
    ├── coin.rs              # /coin
    ├── eight_ball.rs        # /8ball
    ├── hello.rs             # /hello
    ├── movie.rs             # /movie and voting buttons
    ├── topmovie.rs          # /topmovie and pagination
    ├── settings.rs          # /settings
    └── voice_radar.rs       # voice channel alerts
```

---

## Data storage

All user data is stored in SQLite:

- `guild_settings` — server settings;
- `movies` — Kinopoisk movie catalog;
- `guild_movies` — active movie suggestions per server;
- `movie_votes` — likes and “want to watch” votes;
- `movie_library` — archive of watched movies (future use);
- `marathons`, `marathon_reactions` — movie marathons and reactions (future use).

Schema versioning uses the `schema_migrations` table.

---

## License

This project is licensed under the MIT License. See [LICENSE](LICENSE) for the full text.
