# DiscordServerOrganizer

**Discord-бот на Rust для организации жизни сервера:** он помогает планировать события, собирать участников в голосовых каналах и выбирать фильм для совместного просмотра.

**A Discord bot written in Rust to help organize your server:** schedule events, gather members in voice channels, and pick a movie to watch together.

---

## Возможности · Features

### В процессе · In process
- Создание и планирование событий · Create and schedule events
- Приглашение участников в голосовые каналы · Invite members to voice channels
- Предложения фильмов для совместного вечера · Suggest movies for a movie night
- Автоматизация повседневной организации сервера · Automate everyday server organizing

> Проект находится в разработке. Возможности могут меняться.  
> This project is under development. Features may change.

---

## Требования · Requirements

- [Rust](https://www.rust-lang.org/tools/install)
- Аккаунт Discord и приложение-бот, созданное в [Discord Developer Portal](https://discord.com/developers/applications)
- API-ключ Кинопоиска от [Kinopoisk API Unofficial](https://kinopoiskapiunofficial.tech/)

- [Rust](https://www.rust-lang.org/tools/install)
- A Discord account and a bot application created in the [Discord Developer Portal](https://discord.com/developers/applications)
- A Kinopoisk API key from [Kinopoisk API Unofficial](https://kinopoiskapiunofficial.tech/)

## Настройка · Configuration

Создайте в корне проекта файл `.env` и добавьте в него необходимые переменные:

Create a `.env` file in the project root and add the required variables:

```env
DISCORD_TOKEN=your\_discord\_bot\_token
KP_API_KEY=your\_kinopoisk\_api\_key
GUILD_ID=your\_discord\_server\_id
```

## Установка и запуск · Installation and usage

1. Склонируйте репозиторий · Clone the repository:

   ```bash
   git clone https://github.com/USERNAME/discord-server-organizer.git
   cd discord-server-organizer
   ```

2. Настройте переменные окружения, необходимые боту. Не добавляйте токен Discord в исходный код или Git.
Set the environment variables required by the bot. Never commit your Discord token or put it in source code.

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
