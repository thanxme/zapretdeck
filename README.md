# ZapretDeck

[![CI](https://github.com/thanxme/zapretdeck/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/thanxme/zapretdeck/actions/workflows/ci.yml)

Менеджер для Windows, объединяющий управление обходом DPI-блокировок через zapret, локальный Telegram-прокси и DPI-детектор в одном интерфейсе. Проект написан с помощью нейросети («вайбкод»), изначально — для себя; открыт к предложениям по улучшению функционала и исправлению ошибок.

## Быстрый старт

1. Скачайте `ZapretDeck.exe` со страницы [Releases](https://github.com/thanxme/zapretdeck/releases) (прямая ссылка: `https://github.com/thanxme/zapretdeck/releases/latest/download/ZapretDeck.exe`).
2. Положите файл в папку с zapret (рядом с `service.bat` и папкой `bin`). Если zapret ещё нет, при первом запуске ZapretDeck предложит скачать и установить последнюю версию — нажмите «Скачать».
3. Запустите `ZapretDeck.exe` и подтвердите запрос прав администратора (нужны для службы Windows и драйвера WinDivert).
4. На вкладке «Стратегии» выберите стратегию и запустите её вручную или службой Windows. Если обход не работает, откройте «Подбор стратегии» и запустите тесты.
5. При желании проверьте SHA-256 скачанного файла (см. [«Как проверить скачанный файл»](#как-проверить-скачанный-файл)) и загляните в [«Безопасность и проверка перед скачиванием»](#безопасность-и-проверка-перед-скачиванием).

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
- Подбор стратегий и тесты, которые используются в самом zapret, пользовательские списки доменов и IP-исключений.
- Обновления и резервные копии zapret, проверка целостности файлов, скрытие WinDivert.
- Telegram-прокси: встроенный нативный движок и официальный клиент tg-ws-proxy от Flowseal.
- DPI-детектор: встроенный нативный движок и модуль из репозитория Runnin4ik/dpi-detector.
- Отдельные журналы для приложения, zapret, Telegram-прокси и DPI-детектора.
- Встроенная справка (F1), русский и английский интерфейс, светлая и тёмная темы.
- Автообновление с GitHub: проверка `latest.json`, SHA-256, резервные копии, автоматический перезапуск и откат при ошибке запуска.
- Проверка целостности файлов zapret (проверяется папка, где лежит ZapretDeck) с возможностью полной переустановки и исключения отдельных файлов из проверки.

## Безопасность и проверка перед скачиванием

ZapretDeck — открытый проект с исходным кодом на Rust. В приложении нет телеметрии, рекламных модулей и скрытых сетевых запросов; учётная запись не требуется. При этом `ZapretDeck.exe` сейчас не имеет цифровой подписи, а для работы обхода используются драйвер WinDivert и служба Windows, поэтому SmartScreen и антивирусы могут показывать предупреждения. Скачивайте программу только из этого репозитория и проверяйте SHA-256.

### Что важно знать перед запуском

- **Открытый исходный код.** Код приложения находится в папке [`src`](src), зависимости перечислены в [`Cargo.toml`](Cargo.toml) (`eframe`, `png`, `raw-window-handle`), сборка описана в [`build.rs`](build.rs). Проект распространяется по лицензии MIT — исходники можно проверить и собрать самостоятельно (см. [«Сборка»](#сборка)).
- **Нет цифровой подписи.** `ZapretDeck.exe` не подписан сертификатом разработчика, поэтому SmartScreen при первом запуске может показать «Неизвестный издатель». Это ожидаемо для неподписанной сборки. Не отключайте защиту Windows ради запуска; если не доверяете неподписанным программам — не запускайте приложение либо соберите exe из исходников.
- **WinDivert и антивирусы.** Для обхода DPI используется драйвер перехвата пакетов WinDivert из состава zapret (`WinDivert.dll`, `WinDivert64.sys`). Опция «Скрывать WinDivert от античитов» заменяет их файлами `windivert-hide` (`WinDivert.dll`, `Monkey64.sys`) из [`bol-van/zapret-win-bundle`](https://github.com/bol-van/zapret-win-bundle/tree/master/windivert-hide); они встроены в приложение в `assets\windivert-hide` и при необходимости сверяются с GitHub по SHA-256. Драйверы такого типа часто вызывают ложные срабатывания антивирусов, а скрытие WinDivert не гарантирует защиту от античитов. Добавляйте папку zapret в исключения антивируса только если доверяете файлам zapret от Flowseal и bol-van.
- **Права администратора.** Приложение запрашивает повышение прав через UAC при запуске: они нужны для установки и управления службой Windows «zapret» и файлами WinDivert. Запускайте только тот exe, который скачан из официального релиза.
- **Что изменяется в системе.** ZapretDeck работает с папкой zapret, рядом с которой лежит (стратегии, списки, служба, драйвер, резервные копии), и хранит настройки и журналы в `%APPDATA%\ZapretDeck`. Автозапуск и ярлык на рабочем столе создаются только по явному действию пользователя (переключатель в настройках и кнопка «Создать ярлык»). Перед обновлением создаётся резервная копия в `%APPDATA%\ZapretDeck\backups\manager`. Установка не требуется: приложение запускается из папки с zapret.
- **Телеметрии нет.** Приложение не отправляет статистику, не требует аккаунта и не содержит встроенной аналитики. Сетевые запросы выполняются только для работы функций:
  - GitHub (`github.com`, `api.github.com`, `raw.githubusercontent.com`): проверка обновлений и загрузка `ZapretDeck.exe` и `latest.json`, списки и архивы zapret (`Flowseal/zapret-discord-youtube`), `windivert-hide` (`bol-van/zapret-win-bundle`), релизы `tg-ws-proxy` и `dpi-detector`; скачанные файлы сверяются по SHA-256/размеру;
  - DPI-детектор: проверка DNS через публичные резолверы (UDP, DoT и DoH — `cloudflare-dns.com`, `dns.google`, `dns.adguard-dns.com`, `dns.quad9.net`, `common.dot.dns.yandex.net`, `dns.sb`, `dns.nextdns.io`, `doh.opendns.com` и IP-адреса резолверов), определение внешнего IP (`api.ipify.org`, `api4.ipify.org`, `api64.ipify.org`, `icanhazip.com`, `ident.me`, `v4.ident.me`, `v6.ident.me`), HTTP/HTTPS-запросы к проверяемым сайтам и загрузка тестового файла с `telegram.org` для замера скорости;
  - Telegram-прокси: подключения к серверам Telegram и загрузка списка доменов `cfproxy-domains.txt` из репозитория `Flowseal/tg-ws-proxy`.
  
  Полный список адресов виден в исходниках: [`src/update.rs`](src/update.rs), [`src/core/lists_sync.rs`](src/core/lists_sync.rs), [`src/core/hide.rs`](src/core/hide.rs), [`src/dpi_native.rs`](src/dpi_native.rs), [`src/nativeproxy.rs`](src/nativeproxy.rs), [`src/tgproxy.rs`](src/tgproxy.rs), [`src/dpi.rs`](src/dpi.rs).
- **Сторонние компоненты.** ZapretDeck не заменяет zapret и не меняет его логику. Клиент `tg-ws-proxy` и модуль `dpi-detector` скачиваются только по выбору пользователя с GitHub и проверяются по SHA-256. Файлы zapret и `windivert-hide` также скачиваются с GitHub и проверяются по хешу.
- **Локальные данные и приватность.** Настройки, журналы, история обновлений, резервные копии списков и скачанные компоненты хранятся локально в `%APPDATA%\ZapretDeck`. Журналы могут содержать домены, IP-адреса и другие сетевые данные — не публикуйте их без необходимости.
- **Ограничения.** Обход DPI не является VPN, не шифрует трафик и не скрывает IP-адрес. Используйте программу в соответствии с законом и правилами вашего интернет-провайдера, на свой риск.

### Почему антивирус может ругаться

Ложные срабатывания на `ZapretDeck.exe` — известная проблема неподписанных утилит обхода DPI. Основные причины:

- **Нет цифровой подписи.** SmartScreen показывает «Неизвестный издатель», а антивирусы с репутационной проверкой относятся к новому неподписанному exe настороженно. Подпись кода (Authenticode) пока не настроена.
- **WinDivert и скрытие WinDivert.** Приложение работает с драйвером перехвата пакетов (`WinDivert.dll`, `WinDivert64.sys`), а в `assets\windivert-hide` хранит его подмену (`WinDivert.dll`, `Monkey64.sys`), которую копирует в папку zapret при включении опции «Скрывать WinDivert от античитов». Запись `.sys`/`.dll` рядом с чужим exe и подмена драйвера — типичный триггер эвристик.
- **Служба Windows и вспомогательные процессы.** Приложение устанавливает и запускает службу «zapret», создаёт резервные копии и helper-копии себя в `%APPDATA%\ZapretDeck`, запускает штатные `service.bat` и `.bat`-стратегии zapret, а также системные утилиты (`cmd.exe`, `powershell.exe`, `sc.exe`/`net.exe`, `curl.exe`, `tar.exe` и др.) — в том числе при скачивании, распаковке и обновлении.
- **Загрузка и запуск сторонних файлов.** `tg-ws-proxy` и `dpi-detector` скачиваются с GitHub и запускаются из `%APPDATA%\ZapretDeck` (с проверкой SHA-256); антивирус может реагировать на них отдельно от ZapretDeck.

Что с этим делать:

- скачивайте exe только со страницы [Releases](https://github.com/thanxme/zapretdeck/releases) и сверяйте SHA-256 с `latest.json`/описанием релиза;
- при желании проверьте файл на VirusTotal и соберите проект из исходников — сборка воспроизводима (см. [«Воспроизводимость»](#воспроизводимость));
- при явном ложном срабатывании на чистый exe из релиза сообщите о нём в [Issues](https://github.com/thanxme/zapretdeck/issues) (приложите версию, SHA-256 и название антивируса) и/или отправьте файл вендору как false positive;
- не отключайте защиту Windows целиком; добавляйте папку zapret в исключения только если доверяете файлам zapret и понимаете риск.

Сообщения об **уязвимостях** (а не о ложных срабатываниях) отправляйте приватно — см. [`SECURITY.md`](SECURITY.md).

### Как проверить скачанный файл

1. Скачивайте `ZapretDeck.exe` только со страницы [Releases](https://github.com/thanxme/zapretdeck/releases) или по ссылке `https://github.com/thanxme/zapretdeck/releases/latest/download/ZapretDeck.exe`. Не доверяйте сторонним зеркалам, форкам и пересобранным exe.
2. Сверьте SHA-256 файла с хэшем в описании релиза, в `latest.json` или в файле `ZapretDeck.exe.sha256` из релиза:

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

Результат сборки: `target\release\ZapretDeck.exe`. Чтобы SHA-256 совпал с релизным exe, нужны те же версии Rust и MinGW-w64 и те же `RUSTFLAGS` с `--remap-path-prefix`, что в CI (см. раздел [«Воспроизводимость»](#воспроизводимость)).

> Приложение предоставляется «как есть», без гарантий. Если вы не доверяете неподписанным сборкам или драйверу WinDivert, не запускайте программу либо предварительно проверьте исходный код и соберите её самостоятельно.

## Установка

1. Скачайте `ZapretDeck.exe` из раздела [Releases](https://github.com/thanxme/zapretdeck/releases).
2. Поместите файл в папку с zapret (рядом с `service.bat` и папкой `bin`). Если zapret не найден, приложение предложит скачать и установить последний архив zapret (кнопка «Скачать»); без него вкладки zapret будут недоступны.
3. Запустите `ZapretDeck.exe`. Для работы службы Windows и драйвера WinDivert требуются права администратора.

Установщик не нужен — программа портативная. Поддерживаются 64-битные Windows 10 и 11; на Windows 7/8.1 запуск не проверялся (сборка использует UCRT и может не запуститься без обновления ОС).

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

Строгая сборка ресурсов: в `release` и при `ZAPRETDECK_STRICT_BUILD=1` (используется в CI) ошибка `windres` или отсутствие иконки/версии останавливают сборку с понятным сообщением; в `debug` без флага выводится предупреждение, и exe собирается без ресурсов. Включить строгий режим принудительно:

```powershell
$env:ZAPRETDECK_STRICT_BUILD = "1"; cargo build --locked
```

CI (`.github/workflows/ci.yml`, `windows-latest`, GNU-тулчейн, UCRT64) выполняет `cargo check`, `cargo test` и `cargo build` с `RUSTFLAGS="-D warnings"`, проверяет артефакт скриптом, загружает exe и отдельным заданием собирает проект заново в другом каталоге `target` для сравнения SHA-256. Прямой push в `main` защищён обязательными проверками: изменения вносятся через PR после зелёных `Build, test and verify` и `Reproducible build (R2)`.

### Воспроизводимость

Exe собирается байт-в-байт при одинаковых версиях `rustc` и MinGW-w64 (`gcc`/binutils), если заданы `-Wl,--no-insert-timestamp` (уже в `build.rs`) и `--remap-path-prefix` для каталогов репозитория, `target`, `.cargo` и `.rustup` в одинаковые виртуальные пути (как в `ci.yml`). Без `--remap-path-prefix` хеш зависит от абсолютного пути сборки. Ту же схему использует релизный workflow (`release.yml`): сборка в `target` и повторная сборка в отдельном `CARGO_TARGET_DIR` сравниваются по SHA-256.

## Обновления

Приложение проверяет файл:

```text
https://github.com/thanxme/zapretdeck/releases/latest/download/latest.json
```

В каждом релизе должны быть прикреплены `ZapretDeck.exe` и `latest.json` (версия, ссылка на exe, размер, SHA-256, заметки), а также `ZapretDeck.exe.sha256` для ручной проверки. Перед установкой создаётся резервная копия в `%APPDATA%\ZapretDeck\backups\manager`; после замены приложение автоматически запускается снова, а при ошибке запуска восстанавливается предыдущая версия.

## Как выпустить релиз

Релиз собирается workflow `.github/workflows/release.yml` при push аннотированного тега `vX.Y.Z` (тег должен указывать на коммит из `main`). Workflow ничего не публикует сам: он создаёт **черновик** GitHub Release с файлами `ZapretDeck.exe`, `latest.json` и `ZapretDeck.exe.sha256`; публикация — вручную кнопкой **Publish release** в GitHub (оставьте «Set as latest release»). Пока релиз в черновике, автообновление у пользователей его не видит.

1. Поднять версию в `Cargo.toml` (`version = "X.Y.Z"`) и обновить `Cargo.lock` (`cargo check --release --locked`), закоммитить в `main` через PR. Версия в `Cargo.toml`, `Cargo.lock` и теге должна совпадать (`vX.Y.Z`).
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
- [tg-ws-proxy (Flowseal)](https://github.com/Flowseal/tg-ws-proxy) — клиент Telegram-прокси (MIT).
- [dpi-detector (Runnin4ik)](https://github.com/Runnin4ik/dpi-detector) — модуль DPI-детектора (MIT).

ZapretDeck не заменяет zapret и не изменяет его логику: приложение управляет установленными файлами и службами.

## Участие в разработке

- Нашли ошибку или есть идея — создайте issue через [шаблоны](https://github.com/thanxme/zapretdeck/issues/new/choose).
- Нашли уязвимость — сообщите приватно, как описано в [`SECURITY.md`](SECURITY.md).
- Как собрать, протестировать и отправить PR — см. [`CONTRIBUTING.md`](CONTRIBUTING.md).

## Лицензия

MIT. См. [LICENSE](LICENSE).
