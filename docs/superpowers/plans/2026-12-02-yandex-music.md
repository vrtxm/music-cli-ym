# интеграция яндекс музыки. план реализации

> **Для исполнителя:** следовать `superpowers:executing-plans`; выполнять задачи по одной, использовать TDD и отмечать завершённое в этом файле.

**Цель:** добавить Яндекс Музыку как полноценный независимый источник в существующий TUI, аудиодвижок, очередь и Linux MPRIS.

**Архитектура:** адаптер над `yamuse` запускается в ленивом Tokio worker и отправляет типизированные события главному циклу через crossbeam. UI и queue переводят элементы провайдера в существующий `TrackMeta`/`Playable`; ссылки аудио разрешаются асинхронно и обновляются после истечения. Защищённое расшифрованное аудио не используется.

**Стек:** существующие Rust/ratatui/ureq/crossbeam/Symphonia компоненты, `yamuse` без `download`, Tokio, Linux session D-Bus/MPRIS.

**Спецификация:** `docs/superpowers/specs/2026-12-02-yandex-music-design.md`.

## глобальные ограничения

- Не удалять и не ломать Local, YouTube Music и Radio.
- Не выполнять сетевой запрос в TUI/audio callback и не блокировать рендер.
- Не включать endpoint расшифровки `encraw`, не обходить права подписки.
- Не писать токены в логи или Git; хранение Unix-файла только с mode `0600`.
- Yandex API worker запускается при первом открытии вкладки; Linux MPRIS worker запускается при старте приложения.
- MPRIS работает только на Linux; существующий UI остаётся прежним.
- `yamuse` обязательна в сборке; `mpris-server` подключён только для Linux.

## review focus

- Устаревший ответ старого поиска/аккаунта не должен менять активную страницу или очередь.
- Ошибка авторизации/API не должна очищать ранее подтверждённую сессию и не должна раскрывать секрет.
- Ссылка 403/410 должна однократно пере-разрешаться с сохранением позиции воспроизведения.
- My Wave не должна терять уже проигранный префикс очереди или отправлять feedback повторно после смены трека.
- Отключённый Cargo feature не должен оставлять типы/модули, которые ломают сборку.

---

### задача 1: API зависимость, модель провайдера и безопасная сессия

**Файлы:**
- Изменить: `Cargo.toml`, `Cargo.lock`, `src/core/mod.rs`, `src/core/types.rs`, `src/config.rs`.
- Создать: `src/core/yandex/` с model/session/worker модулями и offline fixture tests.

**Интерфейс:**
- `YandexCommand` представляет login/poll/search/browse/resolve/feedback/mutation/cancel.
- `YandexEvent` несёт `request_id`, `session_generation` и `Result` доменного DTO.
- `YandexItem` содержит id, вид сущности, title/artist, duration, artwork и provider reference.

- [ ] Написать unit tests для модели track/album/artist/playlist, нормализации `cover_uri`, ошибки unauthorized и безопасного debug-redaction.
- [ ] Выполнить `cargo test yandex::model` и убедиться, что новые tests падают до реализации.
- [ ] Добавить optional `yamuse` без `download`, Tokio multi-thread feature только если нужна; feature `yandex-music` default on. Добавить стандартные типы и модели.
- [ ] Добавить UI-independent OAuth device flow с отменой и токен-хранилищем `XDG_STATE_HOME/term-player/yandex-session`, атомарной записью 0600.
- [ ] Запустить `cargo test yandex::model` и `cargo check --locked`.

### задача 2: библиотека, поиск, mutations и аудиоразрешение

**Файлы:**
- Создать: `src/core/yandex/api.rs`, `src/core/yandex/worker.rs`, `src/core/yandex/thumbnails.rs`.
- Изменить: `src/core/queue.rs`, `src/core/stream/http_source.rs`, `src/core/types.rs`, `src/app.rs`, `src/app/yandex.rs`.

**Интерфейс:**
- `YandexWorker::spawn() -> (Sender<YandexCommand>, Receiver<YandexEvent>)`.
- API adapter предоставляет account/library/search/entity/lyrics/stream/like/dislike операции.
- `QueueSource::Yandex(YandexTrackRef)` сохраняет стабильную provider-ссылку для повторного resolve.

- [ ] Написать fixture tests для поиска всех 4 типов, коллекции с пагинацией, понравившихся треков, дислайков, адаптации текста и выбора обычного unencrypted аудиоформата.
- [ ] Выполнить точечные tests до кода и проверить ожидаемое RED.
- [ ] Реализовать API адаптер на подтверждённых yamuse методах; неизвестный/недоступный endpoint возвращает видимую capability error.
- [ ] Реализовать worker с отменой, generation guards, ограниченными каналами и ленивым runtime.
- [ ] Добавить Yandex queue source и refresh ссылок по 403/410 без потери позиции; не использовать `encraw`.
- [ ] Ограничить кэш миниатюр/метаданных; переиспользовать арт и lyrics pipeline.
- [ ] Запустить соответствующие API, worker, queue и stream tests.

### задача 3: TUI и бесконечная «моя волна»

**Файлы:**
- Создать: `src/app/yandex_wave.rs`, `src/ui/yandex_view.rs`.
- Изменить: `src/app.rs`, `src/ui/mod.rs`, `src/ui/input.rs`, `src/ui/keymap.rs`, `src/ui/hitboxes.rs`, `src/core/queue.rs`.

**Интерфейс:**
- `SourceTab::Yandex` открывает provider view на клавише `4`.
- Yandex browser state хранит страницы/поиск/выбор/пагинацию и текущую Wave сессию.

- [ ] Написать render/input tests для вкладки, поиска, карточек, лайк-статуса, библиотечных коллекций и ошибок.
- [ ] Написать wave tests для prefetch, append, event feedback (started/finished/skipped), like/dislike и сброса generation.
- [ ] Подключить вкладку с теми же стилями, фокусом, обложками и кликами, что и текущий YouTube Music browser.
- [ ] Подключить библиотеки, альбомы, артистов/дискографии, плейлисты и синхронизацию мутаций.
- [ ] Реализовать загрузку следующей My Wave партии до исчерпания очереди; отправлять feedback ровно один раз для каждого события.
- [x] Показывать и менять настройки My Wave только после чтения подтверждённого endpoint; API ошибки остаются видимыми.
- [ ] Запустить Yandex UI/wave tests и полный `cargo test`.

### задача 4: MPRIS, packaging, документация и замеры

**Файлы:**
- Изменить: `Cargo.toml`, `packaging/arch/PKGBUILD`, `README.md`, `src/app.rs`, `src/main.rs`.
- Создать: `src/platform/mpris.rs` и performance measurement notes.

- [ ] Написать тесты capability/metadata mapping и управления transport для MPRIS адаптера.
- [ ] Реализовать Linux session-bus MPRIS Player с Play/Pause/Stop/Next/Previous/Seek, metadata и URI локально кэшированной обложки.
- [ ] Обновить Arch package/runtime dependency только если выбранная D-Bus реализация требует системного пакета; установить через доступный пакетный менеджер, а при невозможности попросить пользователя о точной команде и продолжить независимую работу.
- [ ] Проверить `playerctl metadata`, `playerctl play/pause/next` в доступной session D-Bus среде.
- [ ] Проверить `cargo test --locked`, `cargo build --release --locked` и `cargo check --no-default-features --locked`.
- [ ] Снять RSS/CPU для исходной сборки и новой сборки при одинаковых playback/cache условиях на CachyOS; зафиксировать метод и результаты в документации.
- [ ] Обновить README с флагом сборки, настройкой аккаунта, ограничениями API и управлением.

## принятые решения

- Используется `yamuse`, выбранный пользователем; если библиотека не предоставляет нужного метода, использовать только подтверждённый endpoint через её адаптер либо явно показать недоступность, не подменять стек.
- API зависимость обязательна; Linux MPRIS компилируется автоматически через target-specific dependency.
- Первичная ручная проверка API/MPRIS ограничена доступом к аккаунту пользователя; при необходимости тестового входа попросить пользователя выполнить вход локально.
