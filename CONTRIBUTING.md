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

## Релизы (владелец)

Релиз собирается workflow `.github/workflows/release.yml` при push аннотированного тега `vX.Y.Z` (тег должен указывать на коммит из `main`). Workflow ничего не публикует сам: он создаёт **черновик** GitHub Release с файлами `ZapretDeck.exe`, `latest.json` и `ZapretDeck.exe.sha256`; публикация — вручную кнопкой **Publish release** в GitHub (оставьте «Set as latest release»). Пока релиз в черновике, автообновление у пользователей его не видит.

1. Сделать PR с версией: `Cargo.toml` (`version = "X.Y.Z"`), обновить `Cargo.lock` (`cargo check --release --locked`), добавить `release-notes/vX.Y.Z.md`, после зелёных проверок смержить в `main`. Версия в `Cargo.toml`, `Cargo.lock` и теге должна совпадать (`vX.Y.Z`).
   - Формат заметок: первая строка `# ZapretDeck X.Y.Z — YYYY-MM-DD`, затем краткое описание, разделы `## Заголовок` и пункты `- текст`. Английский перевод — `release-notes/vX.Y.Z.en.md` (необязательно; без него в EN-интерфейсе показывается русский текст). Эти же файлы встраиваются в exe (`build.rs`) как история «Что нового», идут в тело GitHub Release и в `latest.json.notes`. Без `release-notes/vX.Y.Z.md` релизный preflight упадёт, а тест `current_app_version_has_release_notes` не пройдёт после бампа версии.
2. Заметки релиза обязательны: `release-notes/vX.Y.Z.md` (и при желании `release-notes/vX.Y.Z.en.md`) — см. формат выше.
3. Поставить и запушить аннотированный тег:

```powershell
git tag -a vX.Y.Z -m "ZapretDeck X.Y.Z"
git push origin vX.Y.Z
```

4. Workflow `Release`: `preflight` (версия, тег, коммит в `main`) → `build` (`cargo check/test/build --release --locked`, `verify-artifact.ps1`, повторная сборка в отдельном каталоге и сравнение SHA-256, генерация `latest.json` скриптом `scripts\make-release-manifest.ps1`) → `release` (`gh release create --draft`, загрузка файлов, проверка размеров; без публикации).
5. Проверка без создания релиза: Actions → **Release** → **Run workflow**, поле `tag` оставить пустым (`create_draft` выключен) — workflow соберёт и проверит файлы в артефакте `release-dist`, ничего не меняя на GitHub. С существующим тегом: указать `tag` и включить `create_draft` (создаст/обновит черновик; уже опубликованный релиз workflow не трогает и завершается ошибкой).

В обычных PR не меняйте версию проекта без необходимости.

## Лицензия

Отправляя изменения, вы соглашаетесь, что они распространяются по лицензии MIT (см. [`LICENSE`](LICENSE)).
