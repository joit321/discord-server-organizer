# DiscordServerOrganizer

**Discord-бот на Rust для организации жизни сервера:** он помогает планировать события о совместном просмотре фильма, вести подсчёт участников в голосовых каналах и уведомлять об этом в чат, когда происходит тусовка. А также выбирать фильм для совместного просмотра и ставить реакции фильму, составляя личную медиатеку сервера.

**A Discord bot written in Rust to help organize your server:** schedule movie watch events, track voice channel activity and send chat alerts when people hang out, pick movies for group viewing, and react to titles to build a personal server media library.

---

## Возможности · Features

- Создание и планирование событий · Create and schedule events
- Уведомление о тусовке в голосовом канале · Voice channel activity alerts when people gather
- Предложения фильмов для совместного вечера · Suggest movies for a movie night and rate/react to build a server media library
- Парсинг фильмов через Kinopoisk с красивыми карточками · Fetch and display movie details with rich cards via Kinopoisk
- Автоматизация повседневной организации сервера · Automate everyday server organization

> Проект находится в разработке. Возможности могут меняться.  
> This project is under development. Features may change.

---

## Требования · Requirements

- [Rust](https://www.rust-lang.org/tools/install)
- Аккаунт Discord и приложение-бот, созданное в [Discord Developer Portal](https://discord.com/developers/applications)
- API-ключ Кинопоиска от [Kinopoisk API Unofficial](https://kinopoiskapiunofficial.tech/) (он бесплатный)

- [Rust](https://www.rust-lang.org/tools/install)
- A Discord account and a bot application created in the [Discord Developer Portal](https://discord.com/developers/applications)
- A free Kinopoisk API key from [Kinopoisk API Unofficial](https://kinopoiskapiunofficial.tech/)

## Настройка · Configuration

Создайте в корне проекта файл `.env` и добавьте в него необходимые переменные:

Create a `.env` file in the project root and add the required variables:

```env
DISCORD_TOKEN=your_discord_bot_token
KP_API_KEY=your_kinopoisk_api_key
GUILD_ID=your_discord_server_id
VOICE_ANNOUNCE_CHANNEL_ID=your_discord_announce_channel_id
```

## Установка и запуск · Installation and usage

1. Склонируйте репозиторий · Clone the repository:

   ```bash
   git clone https://github.com/USERNAME/discord-server-organizer.git
   cd discord-server-organizer
   ```

2. Настройте переменные окружения (файл .env), необходимые боту (см. выше «Настройка»). Не добавляйте токен Discord в исходный код или Git.
Configure the required environment variables in a .env file (see Configuration above). Never commit your Discord token or put it in source code.

3. Запустите проект · Run the project:

    ```bash
    cargo run
    ```

Перед запуском проверьте инструкции в проекте: способ настройки токена и необходимые переменные окружения зависят от реализации бота.
Check the project instructions before running: token setup and required environment variables depend on the bot implementation.

## Настройка Discord-бота · Discord bot setup

Создайте приложение в Discord Developer Portal, добавьте к нему бота и пригласите его на сервер с необходимыми разрешениями. Выдавайте только те разрешения, которые действительно нужны функциям бота.

Create an application in the Discord Developer Portal, add a bot to it, and invite it to your server with the permissions it needs. Grant only the permissions required for its features.

## Разработка · Development

Проверить проект и запустить тесты · Check the project and run tests:

    ```bash
    cargo check
    cargo test
    ```
    
## Лицензия · License

Проект распространяется под лицензией MIT. Полный текст см. в файле [LICENSE](LICENSE).

This project is licensed under the MIT License. See the [LICENSE](LICENSE) file for the full text.
