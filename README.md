# ZapretManager

Менеджер для Windows, объединяющий управление обходом DPI-блокировок через zapret, локальный Telegram-прокси, DPI-детектор и самообновление приложения.

## Возможности

- Управление стратегиями zapret: запуск вручную, установка службой Windows, остановка.
- Подбор стратегий и тесты, пользовательские списки доменов и IP-исключений.
- Обновления и резервные копии zapret, проверка целостности файлов, скрытие WinDivert.
- Telegram-прокси: встроенный нативный движок и официальный клиент tg-ws-proxy.
- DPI-детектор: нативный движок и официальный модуль Runnin4ik/dpi-detector.
- Отдельные журналы для приложения, zapret, Telegram-прокси и DPI-детектора.
- Встроенная справка (F1), русский и английский интерфейс, светлая и тёмная темы.
- Самообновление с GitHub: проверка `latest.json`, SHA-256, резервные копии, автоматический перезапуск и откат при ошибке запуска.

## Установка

1. Скачайте `ZapretManager.exe` из раздела [Releases](https://github.com/thanxme/zapret-manager/releases).
2. Поместите файл в папку с zapret (рядом с `service.bat` и папкой `bin`).
3. Запустите `ZapretManager.exe`. Для работы службы Windows и драйвера WinDivert требуются права администратора.

## Сборка

Требования: Rust (edition 2021) и `windres` из MinGW в `PATH` (или переменная окружения `WINDRES`).

```powershell
cargo check --release
cargo test --release -- --test-threads=1
cargo build --release
```

Результат: `target\release\ZapretManager.exe`.

## Обновления

Приложение проверяет файл:

```text
https://github.com/thanxme/zapret-manager/releases/latest/download/latest.json
```

В каждом релизе должны быть прикреплены `ZapretManager.exe` и `latest.json` с версией, ссылкой, размером и SHA-256. Перед установкой создаётся резервная копия в `%APPDATA%\ZapretManager\backups\manager`; после замены приложение автоматически запускается снова, а при ошибке запуска восстанавливается предыдущая версия.

## Сторонние компоненты

- [zapret](https://github.com/Flowseal/zapret-discord-youtube) — утилиты обхода DPI и официальные списки.
- [tg-ws-proxy](https://github.com/Flowseal/tg-ws-proxy) — официальный клиент Telegram-прокси (MIT).
- [dpi-detector](https://github.com/Runnin4ik/dpi-detector) — официальный модуль DPI-детектора (MIT).

ZapretManager не заменяет zapret и не изменяет его логику: приложение управляет установленными файлами и службами.

## Лицензия

MIT. См. [LICENSE](LICENSE).
