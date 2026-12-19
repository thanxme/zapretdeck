# ZapretDeck

Менеджер для Windows, объединяющий управление обходом DPI-блокировок через zapret, локальный Telegram-прокси, DPI-детектор и автообновление приложения. Cделан через нейросеть, вайбкод в истинном понимании. 

> Проект ранее назывался ZapretManager. Начиная с версии 0.9.1 приложение называется ZapretDeck: данные из `%APPDATA%\ZapretManager` при первом запуске копируются в `%APPDATA%\ZapretDeck` (старая папка сохраняется как резервная копия), ярлык и автозапуск переводятся на новое имя, а в релизе временно сохраняется совместимый файл `ZapretManager.exe` для обновления старых версий. Изначально писался для себя, но может кому-то пригодиться и будет интересно. Проект открыт к предложениям по улучшению функционала и исправлению ошибок.

## Возможности

- Управление стратегиями zapret: запуск вручную, установка службой Windows, остановка.
- Подбор стратегий и тесты, пользовательские списки доменов и IP-исключений.
- Обновления и резервные копии zapret, проверка целостности файлов, скрытие WinDivert.
- Telegram-прокси: встроенный нативный движок и официальный клиент tg-ws-proxy.
- DPI-детектор: нативный движок и официальный модуль Runnin4ik/dpi-detector.
- Отдельные журналы для приложения, zapret, Telegram-прокси и DPI-детектора.
- Встроенная справка (F1), русский и английский интерфейс, светлая и тёмная темы.
- Автообновление с GitHub: проверка `latest.json`, SHA-256, резервные копии, автоматический перезапуск и откат при ошибке запуска.

## Установка

1. Скачайте `ZapretDeck.exe` из раздела [Releases](https://github.com/thanxme/zapretdeck/releases).
2. Поместите файл в папку с zapret (рядом с `service.bat` и папкой `bin`); если там остался старый `ZapretManager.exe`, его можно удалить после первого запуска нового файла.
3. Запустите `ZapretDeck.exe`. Для работы службы Windows и драйвера WinDivert требуются права администратора.

## Сборка

Требования: Rust (edition 2021) и `windres` из MinGW в `PATH` (или переменная окружения `WINDRES`).

```powershell
cargo check --release
cargo test --release -- --test-threads=1
cargo build --release
```

Результат: `target\release\ZapretDeck.exe`.

## Обновления

Приложение проверяет файл:

```text
https://github.com/thanxme/zapretdeck/releases/latest/download/latest.json
```

В каждом релизе должны быть прикреплены `ZapretDeck.exe` и `latest.json` с версией, ссылкой, размером и SHA-256. В релизах 0.9.1 и 1.0.0 дополнительно прикладывается `ZapretManager.exe` (та же сборка), а ссылка в `latest.json` допускает старое имя репозитория, чтобы версии 0.9.0 могли обновиться штатным помощником. Перед установкой создаётся резервная копия в `%APPDATA%\ZapretDeck\backups\manager`; после замены приложение автоматически запускается снова, а при ошибке запуска восстанавливается предыдущая версия.

## Сторонние компоненты

- [zapret (bol-van)](https://github.com/bol-van/zapret) — оригинальный проект zapret, на котором основан используемый форк.
- [zapret-discord-youtube (Flowseal)](https://github.com/Flowseal/zapret-discord-youtube) — форк zapret с утилитами обхода DPI и официальными списками, которыми управляет ZapretDeck.
- [zapret-win-bundle (bol-van)](https://github.com/bol-van/zapret-win-bundle) — источник файлов `windivert-hide` (`WinDivert.dll`, `Monkey64.sys`) для скрытия WinDivert от античитов. Встроенная копия в `assets\windivert-hide` и загрузка для сверки SHA-256 берутся из ветки `master`, папка [`windivert-hide`](https://github.com/bol-van/zapret-win-bundle/tree/master/windivert-hide); ZapretDeck эти файлы не изменяет.
- [tg-ws-proxy](https://github.com/Flowseal/tg-ws-proxy) — официальный клиент Telegram-прокси (MIT).
- [dpi-detector](https://github.com/Runnin4ik/dpi-detector) — официальный модуль DPI-детектора (MIT).

ZapretDeck не заменяет zapret и не изменяет его логику: приложение управляет установленными файлами и службами.

## Лицензия

MIT. См. [LICENSE](LICENSE).
