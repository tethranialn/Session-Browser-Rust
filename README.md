# {session::browser} [R] — Rust + Chromium

Самостоятельная Rust-версия браузера на Chromium Embedded Framework (CEF). Оригинальный Electron-браузер остаётся в отдельном репозитории: [tethranialn/Browser](https://github.com/tethranialn/Browser).

Основная ветка разработки — **`main`**. CI проверяет изменения на Linux и Windows; публикация Windows prerelease выполняется только вручную.

## Что уже реализовано

- Разделённое Rust-ядро: сессии и профили, группы и вкладки, настройки, безопасность, состояние, разрешения, аккаунты, закладки, история, загрузки и backup-модели.
- Библиотечные операции в ядре: редактирование и перестановка закладок, объединённые подсказки из закладок и истории, удаление отдельных записей истории, очистка истории по времени, удаление завершённых загрузок из списка без удаления файлов. Эти операции доступны через SessionContext; графическая панель библиотеки ещё не подключена.
- Отдельные слои приложения: `application`, `engine/cef`, `sessions`, `storage`, `features`, `data` и `ui`.
- Сохранение и восстановление workspace, вкладок, настроек, разрешений, аккаунтов и библиотечных метаданных. Некорректный state-файл не затирается пустым состоянием; используется проверка резервных копий.
- Шифрованный экспорт/импорт состояния и метаданных аккаунтов. Парольные ciphertext включаются только по отдельному флагу. Данные профилей Chromium пока не входят в этот backup.
- Раздельные CEF request contexts для изолированных профилей, общий контекст для обычной группы и непостоянный контекст для анонимных вкладок.
- Навигационная политика HTTP(S), запрет URL credentials и ограничение изолированных групп по домену.
- `Ctrl+D` (на macOS — `Cmd+D`) переключает текущую HTTP(S)-страницу в постоянных закладках; `Alt+←/→` переходит назад/вперёд; `Ctrl/Cmd+R` обновляет страницу (с Shift — без кеша); `Ctrl/Cmd++/−/0` меняет или сбрасывает масштаб; `Ctrl/Cmd+P` открывает печать; `Alt+Home` возвращает на домашнюю страницу; `Ctrl/Cmd+H` открывает историю; `Ctrl/Cmd+Shift+O` — менеджер закладок; `Ctrl/Cmd+J` — встроенную страницу загрузок, `Ctrl/Cmd+Shift+J` — папку загрузок. В анонимной вкладке история и список загрузок скрыты, изменение закладок запрещено.
- История посещений обновляется по CEF-событиям адресной строки, включая same-document SPA-навигацию; смена заголовка обновляет название существующей записи, не меняя время посещения. Анонимные вкладки не сохраняют историю и не показывают её на стартовой странице.
- Стартовая страница показывает сохранённые закладки и последние посещения; в анонимной вкладке история не выводится. Переходы по ссылкам проходят общую навигационную проверку. Также есть каталог AI-сервисов и модели полосы вкладок, адресной строки, контекстных меню, боковой панели и медиаплеера.
- Отдельная визуальная идентичность Rust-сборки: другая иконка и суффикс `{session::browser} [R]` в названии окна и Windows-метаданных.

## Что ещё не достигло паритета

Сохранение модели вкладок и групп уже реализовано, но полноценная интерактивная полоса вкладок с несколькими одновременно созданными CEF BrowserView ещё не подключена. CEF BrowserView использует встроенную навигационную панель; её поведение нужно подтвердить на реальном Windows runtime.

Модель разрешений реализована с default-deny, но запросы разрешений ещё не связаны с полноценными диалогами пользователя. CEF download handler уже сохраняет HTTP(S)-загрузки в отдельную папку Rust-профиля, резервирует безопасные имена без коллизий и обновляет записи в библиотеке; список загрузок и команды паузы/возобновления/отмены/открытия ещё не подключены к UI. Backup пока сохраняет состояние и аккаунты, но не копирует live Chromium profile directories. OS-backed vault для секретов, полный AI Assistant, расширения и медиаплеер также остаются дальнейшими этапами.

## Проверки и сборки

`rust-core` проверяется на Linux и Windows: rustfmt, Clippy и unit tests. Windows app pipeline собирает CEF, запускает app unit tests, готовит установщик, устанавливает его и выполняет smoke test запуска.

**Успешная сборка и запуск установщика считаются подтверждёнными только после зелёного Windows Actions run со всеми этими шагами.** До этого установщик не публикуется. Windows prerelease создаётся только при ручном запуске workflow.

## Структура

- `rust-core/src/core/` — настройки, безопасность, persistence и versioned application state;
- `rust-core/src/sessions/` — идентификаторы профилей, cookies и site permissions;
- `rust-core/src/tabs/` — группы, вкладки, snapshots, layout, shortcuts и context-menu models;
- `rust-core/src/data/` — accounts, bookmarks, history, downloads и backup packages;
- `rust-core/src/features/` — AI, sidebar, player и extension manifest models;
- `session-browser-app/src/shared/application.rs` — composition root и lifecycle приложения;
- `session-browser-app/src/shared/engine/cef/` — CEF clients, callbacks и платформенные адаптеры;
- `session-browser-app/src/shared/sessions/` — CEF contexts и профили;
- `session-browser-app/src/shared/storage/` — файловое состояние и backup import/export;
- `session-browser-app/src/shared/ui/` — UI-модели и брендированные ресурсы;
- `packaging/SessionBrowser.iss` — Inno Setup;
- `docs/RUST_CEF_ARCHITECTURE.md` — сравнение архитектуры с Electron и границы текущего порта.

## Проверка Rust core локально

Из корня репозитория:

```bash
cargo generate-lockfile --manifest-path rust-core/Cargo.toml
cargo fmt --manifest-path rust-core/Cargo.toml --all -- --check
cargo clippy --manifest-path rust-core/Cargo.toml --all-targets --locked -- -D warnings
cargo test --manifest-path rust-core/Cargo.toml --locked
```

MIT. См. [LICENSE](LICENSE).
