# Session Browser — Rust + Chromium

Новая самостоятельная версия Session Browser на Rust и Chromium Embedded Framework (CEF). Electron-версия остаётся в отдельном репозитории: [tethranialn/Browser](https://github.com/tethranialn/Browser).

## Сайт и загрузка

Страница проекта: [Session Browser](https://tethranialn.github.io/Session-Browser-Rust/).

Установщик Windows появится на сайте и в GitHub Releases после того, как будет готово запускаемое приложение с упакованным Chromium. До этого момента автоматическая публикация prerelease отключена: тестовые Rust-библиотеки не являются установщиками браузера.

## Текущий статус разработки

Сейчас есть независимый Rust core:
- правила идентификации профилей и изоляции сессий;
- правила допустимой навигации для обычных и изолированных групп;
- unit-тесты для этих правил;
- CI для Linux и Windows.

Полноценное окно приложения, CEF runtime, вкладки, установщик и обновление приложения пока находятся в разработке.

## Структура

- `rust-core/` — ядро доменных правил, не зависящее от браузерного движка;
- `docs/RUST_CEF_ARCHITECTURE.md` — аудит архитектуры и целевая архитектура Rust + CEF;
- `docs/RUST_CEF_MIGRATION.md` — план переноса и этапы миграции;
- `.github/workflows/rust-core.yml` — проверки Rust на Linux и Windows;
- `website/` — публичная страница проекта и динамическая ссылка на установщик.

## Проверка локально

Из корня репозитория:

```bash
cargo fmt --manifest-path rust-core/Cargo.toml --all -- --check
cargo clippy --manifest-path rust-core/Cargo.toml --all-targets --locked -- -D warnings
cargo test --manifest-path rust-core/Cargo.toml --locked
```

## Лицензия

MIT. См. [LICENSE](LICENSE).
