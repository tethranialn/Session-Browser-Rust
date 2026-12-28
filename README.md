# Session Browser — Rust + Chromium

Отдельная Rust-линейка Session Browser. Этот репозиторий предназначен для разработки новой версии на Rust с Chromium Embedded Framework (CEF). Electron-версия продолжает жить отдельно в [tethranialn/Browser](https://github.com/tethranialn/Browser).

## Текущий статус

Пока перенесён и проверяется независимый Rust core:
- правила идентификации профилей и изоляции сессий;
- правила допустимой навигации для обычных и изолированных групп;
- unit-тесты для этих правил;
- CI для Linux и Windows.

**Важно:** полноценное окно Chromium через CEF, вкладки, UI и интеграция CEF runtime ещё не реализованы. Этот репозиторий пока не является готовым браузером.

## Структура

- `rust-core/` — ядро доменных правил, не зависящее от браузерного движка;
- `docs/RUST_CEF_ARCHITECTURE.md` — аудит архитектуры и целевая архитектура Rust + CEF;
- `docs/RUST_CEF_MIGRATION.md` — план переноса и этапы миграции;
- `.github/workflows/rust-core.yml` — проверки Rust на Linux и Windows.

## Проверка локально

Из корня репозитория:

```bash
cargo fmt --manifest-path rust-core/Cargo.toml --all -- --check
cargo clippy --manifest-path rust-core/Cargo.toml --all-targets --locked -- -D warnings
cargo test --manifest-path rust-core/Cargo.toml --locked
```

## Лицензия

MIT. См. [LICENSE](LICENSE).
