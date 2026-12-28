# {session::browser} [R] — Rust + Chromium

Новая самостоятельная версия {session::browser} [R] на Rust и Chromium Embedded Framework (CEF). Electron-версия остаётся в отдельном репозитории: [tethranialn/Browser](https://github.com/tethranialn/Browser).

## Сайт и загрузка

Страница проекта: [{session::browser} [R]](https://tethranialn.github.io/Session-Browser-Rust/).

Сайт автоматически находит самый новый GitHub Release, в котором есть Windows-установщик `Session-Browser-Rust-setup.exe). Пока такой файл не опубликован, кнопка загрузки остаётся выключенной.

## Текущий статус разработки

В репозитории есть:
- независимое ядро Rust с правилами идентификации профилей и изоляции сессий;
- политика навигации для обычных и изолированных групп;
- первый нативный CEF/Chromium shell для Windows на основе официального `cefsimple` примера;
- проверка GitHub Releases на наличие более новой версии при запуске, скачивание установщика и сверка SHA-256;
- Windows pipeline, который собирает CEF runtime, готовит установщик, устанавливает и запускает его в smoke-тесте.

**Первый Windows EXE пока не подтверждён успешной сборкой.** Пререлиз появится только после прохождения сборки, создания установщика и проверки запуска установленного приложения. Пока приложение — технический Chromium shell, а не полный функциональный порт Electron-версии: вкладки, адресная строка, группы и управление профилями ещё предстоит перенести.

## Автоматические сборки

Каждый push в `main` запускает Windows x64 pipeline. Он публикует prerelease с установщиком и SHA-256 только после успешных проверок и smoke-теста. Сборки библиотеки без установщика не публикуются как prerelease.

## Структура

- `rust-core/` — ядро доменных правил, не зависящее от браузерного движка;
- `session-browser-app/` — Windows-прототип приложения с CEF и проверкой обновлений;
- `packaging/SessionBrowser.iss` — Inno Setup установщик Windows;
- `docs/RUST_CEF_ARCHITECTURE.md` — аудит архитектуры и целевая архитектура Rust + CEF;
- `docs/RUST_CEF_MIGRATION.md` — план переноса и этапы миграции;
- `.github/workflows/rust-core.yml` — проверки Rust core на Linux и Windows;
- `.github/workflows/windows-app.yml` — Windows сборка, установщик и prerelease;
- `website/` — сайт проекта с динамической ссылкой на опубликованный установщик.

## Проверка Rust core локально

Из корня репозитория:

```bash
cargo generate-lockfile --manifest-path rust-core/Cargo.toml
cargo fmt --manifest-path rust-core/Cargo.toml --all -- --check
cargo clippy --manifest-path rust-core/Cargo.toml --all-targets --locked -- -D warnings
cargo test --manifest-path rust-core/Cargo.toml --locked
```

## Лицензия

MIT. См. [LICENSE](LICENSE).
