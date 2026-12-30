# Участие в разработке

Спасибо за интерес к ZapretDeck! Принимаются сообщения об ошибках, идеи и pull request'ы.

## Куда что писать

- **Ошибки** — через [шаблон «Сообщение об ошибке»](https://github.com/thanxme/zapretdeck/issues/new?template=bug_report.yml): версия ZapretDeck, версия Windows, шаги воспроизведения и логи из `%APPDATA%\ZapretDeck\logs` (без личных данных).
- **Идеи и предложения** — через [шаблон «Предложение по улучшению»](https://github.com/thanxme/zapretdeck/issues/new?template=feature_request.yml).
- **Уязвимости** — приватно, как описано в [`SECURITY.md`](SECURITY.md). Не публикуйте детали в открытых issue.

## Сборка и проверки

Требования и команды описаны в README → [«Сборка»](README.md#сборка): Rust 1.101.0 с GNU-тулчейном `x86_64-pc-windows-gnu` (закреплён в `rust-toolchain.toml`) и MinGW-w64 из MSYS2 UCRT64 (`gcc`, `windres`).

Перед отправкой изменений:

```powershell
$env:RUSTFLAGS = "-D warnings"
cargo check --release --locked
cargo test --release --locked -- --test-threads=1
cargo build --release --locked
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\verify-artifact.ps1
```

- `RUSTFLAGS="-D warnings"` обязателен: CI собирает с ним, предупреждение = ошибка.
- Для изменений в сборке/ресурсах пригодятся `ZAPRETDECK_STRICT_BUILD=1` и проверка воспроизводимости (см. `.github/workflows/ci.yml`, шаг «Configure reproducible build flags»).

## Pull request'ы

- Прямой push в `main` заблокирован ruleset'ом — изменения попадают в `main` только через PR после зелёных проверок **Build, test and verify** и **Reproducible build (R2)**. PR должен быть на актуальном `main`.
- Делайте PR сфокусированными: одна задача — один PR; не смешивайте рефакторинг с изменением поведения.
- Соблюдайте стиль окружающего кода; комментарии — по делу; новые зависимости — только при необходимости (обоснуйте в PR).
- Строки интерфейса добавляйте на русском и английском (см. `lv`/`self.lv`), неблокирующие операции — в фоне, без зависания UI.
- Если меняете поведение или настройки — обновите README и встроенную справку (`src/help.rs`).
- Не коммитьте `target/`, `dist/`, временные файлы и личные данные (логи, домены, IP).

## Релизы

Релизы выпускает владелец репозитория по тегу `vX.Y.Z` (workflow `.github/workflows/release.yml`): PR с версией в `Cargo.toml`/`Cargo.lock` → тег → черновик релиза → проверка → публикация. Подробности — в README → «Как выпустить релиз». В PR не меняйте версию проекта без необходимости.

## Лицензия

Отправляя изменения, вы соглашаетесь, что они распространяются по лицензии MIT (см. [`LICENSE`](LICENSE)).
