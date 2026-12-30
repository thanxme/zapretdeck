# ZapretDeck

[![CI](https://github.com/thanxme/zapretdeck/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/thanxme/zapretdeck/actions/workflows/ci.yml)

Менеджер для Windows, объединяющий управление обходом DPI-блокировок через zapret, локальный Telegram-прокси, DPI-детектор, это по своей сути обычный UI. Cделан через нейросеть, вайбкод в истинном понимании. Изначально писался для себя, но может кому-то пригодиться и будет интересно. Проект открыт к предложениям по улучшению функционала и исправлению ошибок.

## Скриншоты

| Главное | Стратегии |
|---|---|
| ![Главное](docs/screenshots/01-overview.png) | ![Стратегии](docs/screenshots/02-strategies.png) |
| **Подбор стратегии** | **Списки** |
| ![Подбор стратегии](docs/screenshots/03-strategy-finder.png) | ![Списки](docs/screenshots/04-lists.png) |
| **Настройки zapret** | **Telegram-прокси** |
| ![Настройки zapret](docs/screenshots/05-zapret-settings.png) | ![Telegram-прокси](docs/screenshots/06-telegram-proxy.png) |
| **DPI-детектор** | **Настройки приложения** |
| ![DPI-детектор](docs/screenshots/07-dpi-detector.png) | ![Настройки приложения](docs/screenshots/08-app-settings.png) |

## Возможности

- Управление стратегиями zapret: запуск вручную, установка службой Windows, остановка. Стратегии перезапускаются сами при изменении фильтров и прочих настроек.
- Подбор стратегий и тесты, которые используются в самом запрете, пользовательские списки доменов и IP-исключений.
- Обновления и резервные копии zapret, проверка целостности файлов, скрытие WinDivert.
- Telegram-прокси: встроенный нативный движок и клиент tg-ws-proxy от того же FlowSeal.
- DPI-детектор: нативный движок и модуль из репозитрия Runnin4ik/dpi-detector.
- Отдельные журналы для приложения, zapret, Telegram-прокси и DPI-детектора.
- Встроенная справка (F1), русский и английский интерфейс, светлая и тёмная темы.
- Автообновление с GitHub: проверка `latest.json`, SHA-256, резервные копии, автоматический перезапуск и откат при ошибке запуска.
- Проверка целостности файлов zapret (проверяется только папка, где лежит ZapretDeck) с возможностью полной переустановки, также можно исключать файлы из проверки.

## Безопасность и проверка перед скачиванием

ZapretDeck — открытый проект с исходным кодом на Rust. В коде приложения нет телеметрии, рекламных модулей и скрытых сетевых запросов; учётная запись не требуется. При этом `ZapretDeck.exe` не имеет цифровой подписи, а для работы обхода используются драйвер WinDivert и служба Windows, поэтому SmartScreen и антивирусы могут показывать предупреждения. Скачивайте программу только из этого репозитория и проверяйте SHA-256.

### Что важно знать перед запуском

- **Открытый исходный код.** Код приложения находится в папке [`src`](src), зависимости перечислены в [`Cargo.toml`](Cargo.toml) (`eframe`, `png`, `raw-window-handle`), сборка описана в [`build.rs`](build.rs). Проект распространяется по лицензии MIT — исходники можно проверить и собрать самостоятельно.
- **Нет цифровой подписи.** `ZapretDeck.exe` не подписан сертификатом разработчика, поэтому SmartScreen при первом запуске может показать «Неизвестный издатель». Это ожидаемо для неподписанной сборки. Не отключайте защиту Windows ради запуска; если не доверяете неподписанным программам — не запускайте её либо соберите exe из исходников.
- **WinDivert и антивирусы.** Для обхода DPI используется драйвер перехвата пакетов WinDivert из состава zapret (`WinDivert.dll`, `WinDivert64.sys`). Опция «Скрыть WinDivert» заменяет их файлами `windivert-hide` (`WinDivert.dll`, `Monkey64.sys`) из [`bol-van/zapret-win-bundle`](https://github.com/bol-van/zapret-win-bundle/tree/master/windivert-hide); они встроены в приложение в `assets\windivert-hide` и при необходимости сверяются с GitHub по SHA-256. Драйверы такого типа часто вызывают ложные срабатывания антивирусов, а скрытие WinDivert не гарантирует защиту от античитов. Добавляйте папку zapret в исключения антивируса только если доверяете файлам zapret от Flowseal и bol-van.
- **Права администратора.** Приложение запрашивает повышение прав через UAC при запуске: они нужны для установки и управления службой Windows «zapret» и файлами WinDivert. Запускайте только тот exe, который скачали из официального релиза.
- **Что изменяется в системе.** ZapretDeck работает с папкой zapret, рядом с которой лежит (стратегии, списки, служба, драйвер, резервные копии), и хранит настройки и журналы в `%APPDATA%\ZapretDeck`. Автозапуск и ярлык на рабочем столе создаются только по явному действию пользователя. Перед обновлением создаётся резервная копия в `%APPDATA%\ZapretDeck\backups\manager`.
- **Телеметрии нет.** Приложение не отправляет статистику, не требует аккаунта и не содержит встроенной аналитики. Сетевые запросы выполняются только для работы функций:
  - проверка обновлений и загрузка `ZapretDeck.exe` и `latest.json` с GitHub, а также официальных `tg-ws-proxy` и `dpi-detector` (с проверкой SHA-256);
  - загрузка и сверка списков, архивов zapret и `windivert-hide` из GitHub (`Flowseal/zapret-discord-youtube`, `bol-van/zapret-win-bundle`);
  - DPI-детектор: DNS-over-HTTPS и проверка IP через публичные сервисы (`cloudflare-dns.com`, `dns.google`, `dns.quad9.net`, `api.ipify.org`, `ident.me` и другие), а также HTTP/HTTPS-запросы к проверяемым сайтам;
  - Telegram-прокси: подключения к серверам Telegram и загрузка списка доменов `cfproxy-domains.txt` из репозитория `Flowseal/tg-ws-proxy`.

  Полный список адресов виден в исходниках: [`src/update.rs`](src/update.rs), [`src/core/lists_sync.rs`](src/core/lists_sync.rs), [`src/dpi_native.rs`](src/dpi_native.rs), [`src/dpi_report.rs`](src/dpi_report.rs), [`src/nativeproxy.rs`](src/nativeproxy.rs).
- **Сторонние компоненты.** ZapretDeck не заменяет zapret и не меняет его логику. Клиент `tg-ws-proxy` и модуль `dpi-detector` скачиваются только по выбору пользователя с GitHub и проверяются по SHA-256. Файлы zapret и `windivert-hide` — также скачиваются с GitHub и проверяются по хешу.
- **Локальные данные и приватность.** Настройки, журналы, история обновлений, резервные копии списков и скачанные компоненты хранятся локально в `%APPDATA%\ZapretDeck`. Журналы могут содержать домены, IP-адреса и другие сетевые данные — не публикуйте их без необходимости.
- **Ограничения.** Обход DPI не является VPN, не шифрует трафик и не скрывает IP-адрес. Используйте программу в соответствии с законом и правилами вашего интернет-провайдера, на свой риск.

### Как проверить скачанный файл

1. Скачивайте `ZapretDeck.exe` только со страницы [Releases](https://github.com/thanxme/zapretdeck/releases) или по ссылке `https://github.com/thanxme/zapretdeck/releases/latest/download/ZapretDeck.exe`. Не доверяйте сторонним зеркалам, форкам и пересобранным exe.
2. Сверьте SHA-256 файла с хэшем в описании релиза или в `latest.json`:

```powershell
Get-FileHash .\ZapretDeck.exe -Algorithm SHA256
# или
certutil -hashfile .\ZapretDeck.exe SHA256
```

3. При желании проверьте файл антивирусом или на VirusTotal и соберите проект из исходников:

```powershell
cargo check --release --locked
cargo test --release --locked -- --test-threads=1
cargo build --release --locked
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\verify-artifact.ps1
```

Результат сборки: `target\release\ZapretDeck.exe`.

> Приложение предоставляется «как есть», без гарантий. Если вы не доверяете неподписанным сборкам или драйверу WinDivert, не запускайте программу либо предварительно проверьте исходный код и соберите её самостоятельно.

## Установка

1. Скачайте `ZapretDeck.exe` из раздела [Releases](https://github.com/thanxme/zapretdeck/releases).
2. Поместите файл в папку с zapret (рядом с `service.bat` и папкой `bin`). Если zapret не был обнаружен, программа сама его скачает из репозитория.
3. Запустите `ZapretDeck.exe`. Для работы службы Windows и драйвера WinDivert требуются права администратора.

## Сборка

Требования:

- Rust **1.101.0** с GNU-тулчейном `x86_64-pc-windows-gnu` (версия закреплена в `rust-toolchain.toml`; хост задаётся командой `rustup set default-host x86_64-pc-windows-gnu`, MSVC Build Tools не нужны);
- MinGW-w64 из MSYS2 **UCRT64**: `gcc` и `windres` (`pacman -S mingw-w64-ucrt-x86_64-gcc`), каталог `C:\msys64\ucrt64\bin` в `PATH` или переменная `WINDRES` с путём к `windres.exe`.

```powershell
cargo check --release --locked
cargo test --release --locked -- --test-threads=1
cargo build --release --locked
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\verify-artifact.ps1
```

Результат: `target\release\ZapretDeck.exe`. Скрипт `scripts\verify-artifact.ps1` проверяет размер файла, версию из `Cargo.toml` в VersionInfo (`FileVersion`, `ProductVersion`, `OriginalFilename`, `ProductName`, `FileDescription`, `InternalName`) и печатает SHA-256. Коды выхода: `0` — проверка пройдена, `1` — артефакт не прошёл проверку, `2` — не удалось прочитать `Cargo.toml`.

Строгая сборка ресурсов: в `release` и при `ZAPRETDECK_STRICT_BUILD=1` (используется в CI) ошибка `windres` или отсутствие иконки/версии останавливают сборку с понятным сообщением; в `debug` без флага выводится предупреждение, и exe собирается без ресурсов.

CI (`.github/workflows/ci.yml`, `windows-latest`, GNU-тулчейн) выполняет `cargo check`, `cargo test` и `cargo build` с `RUSTFLAGS="-D warnings"`, проверяет артефакт скриптом, загружает exe и отдельным заданием собирает проект заново в другом каталоге `target` для сравнения SHA-256.

Воспроизводимость: exe собирается байт-в-байт при одинаковых версиях `rustc` и MinGW-w64 (`gcc`/binutils), если заданы `-Wl,--no-insert-timestamp` (уже в `build.rs`) и `--remap-path-prefix` для каталогов репозитория, `target`, `.cargo` и `.rustup` в одинаковые виртуальные пути (как в `ci.yml`). Без `--remap-path-prefix` хеш зависит от абсолютного пути сборки.

## Обновления

Приложение проверяет файл:

```text
https://github.com/thanxme/zapretdeck/releases/latest/download/latest.json
```

В каждом релизе должны быть прикреплены `ZapretDeck.exe` и `latest.json` с версией, ссылкой, размером и SHA-256. Перед установкой создаётся резервная копия в `%APPDATA%\ZapretDeck\backups\manager`; после замены приложение автоматически запускается снова, а при ошибке запуска восстанавливается предыдущая версия.

## Как выпустить релиз

Релиз собирается workflow `.github/workflows/release.yml` при push аннотированного тега `vX.Y.Z` (тег должен указывать на коммит из `main`). Workflow ничего не публикует сам: он создаёт **черновик** GitHub Release с файлами `ZapretDeck.exe`, `latest.json` и `ZapretDeck.exe.sha256`; публикация — вручную кнопкой **Publish release** в GitHub (оставьте «Set as latest release»). Пока релиз в черновике, автообновление у пользователей его не видит.

1. Поднять версию в `Cargo.toml` (`version = "X.Y.Z"`) и обновить `Cargo.lock` (`cargo check --release --locked`), закоммитить в `main`. Версия в `Cargo.toml`, `Cargo.lock` и теге должна совпадать (`vX.Y.Z`).
2. При желании написать заметки релиза в `release-notes/vX.Y.Z.md`; иначе они будут собраны из сообщений коммитов с предыдущего тега.
3. Поставить и запушить аннотированный тег:

```powershell
git tag -a vX.Y.Z -m "ZapretDeck X.Y.Z"
git push origin vX.Y.Z
```

4. Workflow `Release`: `preflight` (версия, тег, коммит в `main`) → `build` (`cargo check/test/build --release --locked`, `verify-artifact.ps1`, повторная сборка в отдельном каталоге и сравнение SHA-256, генерация `latest.json` скриптом `scripts\make-release-manifest.ps1`) → `release` (`gh release create --draft`, загрузка файлов, проверка размеров; без публикации).
5. Проверка без создания релиза: Actions → **Release** → **Run workflow**, поле `tag` оставить пустым (тогда `create_draft` не срабатывает) — workflow соберёт и проверит файлы в артефакте `release-dist`, ничего не меняя на GitHub. Вариант с существующим тегом: указать `tag` и включить `create_draft` (создаст/обновит черновик; уже опубликованный релиз workflow не трогает и завершается ошибкой).

## Сторонние компоненты

- [zapret (bol-van)](https://github.com/bol-van/zapret) — оригинальный проект zapret, на котором основан используемый форк.
- [zapret-discord-youtube (Flowseal)](https://github.com/Flowseal/zapret-discord-youtube) — форк zapret с утилитами обхода DPI и официальными списками, которыми управляет ZapretDeck.
- [zapret-win-bundle (bol-van)](https://github.com/bol-van/zapret-win-bundle) — источник файлов `windivert-hide` (`WinDivert.dll`, `Monkey64.sys`) для скрытия WinDivert от античитов. Встроенная копия в `assets\windivert-hide` и загрузка для сверки SHA-256 берутся из ветки `master`, папка [`windivert-hide`](https://github.com/bol-van/zapret-win-bundle/tree/master/windivert-hide); ZapretDeck эти файлы не изменяет.
- [tg-ws-proxy](https://github.com/Flowseal/tg-ws-proxy) — клиент Telegram-прокси (MIT).
- [dpi-detector](https://github.com/Runnin4ik/dpi-detector) — модуль DPI-детектора (MIT).

ZapretDeck не заменяет zapret и не изменяет его логику: приложение управляет установленными файлами и службами.

## Лицензия

MIT. См. [LICENSE](LICENSE).
