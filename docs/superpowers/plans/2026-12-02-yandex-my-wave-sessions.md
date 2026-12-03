# «Моя волна» через rotor sessions: план реализации

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Перевести «Мою волну» на radio sessions и передавать Яндексу историю уже сыгранных треков.

**Architecture:** Сохранить UI, audio engine, очередь и существующий API-клиент для каталога и авторизации. Session endpoints добавить отдельным асинхронным JSON-адаптером в worker; worker владеет `radioSessionId`, `batchId` и списком сыгранных ID, поэтому переключение на пользовательский плейлист не теряет состояние волны.

**Tech Stack:** Rust, `yamuse 0.3.2`, существующий `reqwest 0.12.28` transport dependency, `serde_json`, Tokio current-thread runtime, crossbeam channels.

**Spec:** `docs/superpowers/specs/2026-12-02-yandex-my-wave-sessions-design.md`

## Global Constraints

- Сохранить существующие очередь, UI и аудиодвижок.
- Не выводить OAuth-токен в логи.
- Не обходить ограничения подписки или доступа к контенту.
- При неизвестной сессии создавать новую с сохранённой очередью сыгранных ID; прочие API ошибки показывать в статусе.

## Review Focus

- Ответ новой сессии без `radioSessionId`, без `batchId` или с пустой `sequence`: разобрать безопасно и выдать понятную ошибку, а не запускать пустую очередь.
- Истечение/неизвестная radio session после переключения на плейлист: создать сессию заново, передав уже сыгранные ID.
- Трек с составным ID `track:album`: передавать полный ID в `queue` и feedback, не теряя album ID.
- Очень длинное прослушивание: хранить историю ID компактно и исключать дубли, сохраняя все сыгранные ID текущей сессии.
- Повторное нажатие волны при уже ожидающем запросе: не запускать дублирующий запрос и не менять активную очередь устаревшим ответом.
- Поздний ответ партии после выбора обычного плейлиста: не заменять им пользовательскую очередь.

---

### Task 1: Асинхронный адаптер Rotor Session API

**Files:**
- Create: `src/core/yandex/wave.rs`
- Modify: `src/core/yandex/mod.rs`
- Modify: `Cargo.toml`
- Modify: `Cargo.lock`
- Test: `src/core/yandex/wave.rs`

**Interfaces:**
- Produces `WaveSessionApi::new(api_base: &str, oauth_token: &str)`, `create(queue: &[String])`, `next(session_id: &str, queue: &[String])`, and `feedback(session_id: &str, event: &WaveFeedback)`. Methods are async and return typed `WaveSession` / `WaveBatch` values or safe string errors.
- Creates requests with `Authorization: OAuth …`, `X-Yandex-Music-Client: YandexMusicAndroid/24023621`, and JSON bodies. Use reqwest 0.12 already in the dependency graph with rustls and json features.

- [x] **Step 1: Write failing tests** `create_sends_wave_seed_and_queue`, `next_sends_session_id_and_played_queue`, `session_response_parses_batch_and_compound_track_ids`, `feedback_uses_session_event_shape`, `missing_session_id_is_rejected`, `played_queue_dedupes_ids_without_truncating_session`.
- [x] **Step 2: Run** `cargo test --locked core::yandex::wave`; expected RED on missing adapter types.
- [x] **Step 3: Implement** a small reqwest wrapper and serde wire models. New session body uses `seeds: ["user:onyourwave"]`, `includeTracksInResponse: true`, and the saved queue. Next batch is `POST /rotor/session/{id}/tracks` with `queue` and optional feedback list. Feedback is JSON scoped to `/rotor/session/{id}/feedback` and carries `batchId`.
- [x] **Step 4: Run** the focused tests; result: 6 passed, errors contain only safe API messages.

### Task 2: Worker-owned session lifecycle and batch loading

**Files:**
- Modify: `src/core/yandex/worker.rs`
- Modify: `src/core/yandex/wave.rs`
- Test: `src/core/yandex/wave.rs`

**Interfaces:**
- Worker retains one optional `WaveSession` containing the session ID, current batch ID, and an insertion-ordered set of played track IDs.
- `YandexCommand::StartWave` creates a session on first use and requests the next batch from the retained session on later use. `ContinueWave` requests the next batch. `WaveFeedback` sends feedback against the retained session and records a full track ID on `TrackStarted`.
- `YandexEvent::WaveBatch` supplies tracks and batch ID to the app; worker retains session identity.

- [x] **Step 1: Write failing tests** `unknown_session_restarts_with_played_queue`, `start_wave_reuses_retained_session`, `track_started_is_added_once_to_queue`, `logout_clears_worker_session_state`.
- [x] **Step 2: Run** focused session-controller tests; expected RED on missing controller type.
- [x] **Step 3: Implement** session creation/continuation and feedback. If the API explicitly marks a session `unknownSession`, start a new session with the saved played queue; do not silently fall back to the legacy station endpoint. Clear worker session only on logout.
- [x] **Step 4: Run** `cargo test --locked core::yandex::wave` (10 passed) and `cargo test --locked` (157 passed).

### Task 3: Connect app playback events and playlist switching to the session worker

**Files:**
- Modify: `src/app/yandex.rs`
- Modify: `src/app/transport.rs`
- Modify: `src/core/yandex/worker.rs`
- Test: `src/app/yandex.rs`

**Interfaces:**
- Keep `wave_started` and `wave_pending` for UI/queue coordination. Remove station-only `wave_cursor` usage. A `TrackStarted` command carries the full Yandex track ID and batch ID.
- Starting a wave when no request is pending asks the worker to create or continue its retained session. Normal playlist queue replacement stops app-side continuation but does not discard worker session/history.
- Track start/finish/skip feedback goes to the active session. Account likes/dislikes remain synchronized through existing mutation commands and additionally send `like`, `unlike`, `dislike`, or `undislike` session feedback when the current track belongs to the active wave.

- [x] **Step 1: Write failing tests** for duplicate start, stale playlist/logout responses, current-track rating, unplayed suggestions, and duplicate tracks already in the queue. The focused duplicate-start and queued-duplicate tests were run RED before implementation; playlist-to-wave history reuse is covered jointly by app history and controller session-reuse tests.
- [x] **Step 2: Run** focused app tests; duplicate start and queued duplicate failed before their guards were implemented.
- [x] **Step 3: Implement** app-to-worker event flow, keep the full compound track ID, and preserve session across non-wave queues. Guard repeated start while pending.
- [x] **Step 4: Run** focused app, worker, and session-controller tests; all pass. Session response validation also rejects missing batch IDs and empty track lists.

### Task 4: Verification and release binary

**Files:**
- No further source changes unless verification exposes a regression.

- [x] Run `cargo fmt --check`.
- [x] Run `cargo test --locked`; 166 passed, including wave queue and playlist regression tests.
- [x] Run `cargo check --locked` and `cargo build --release --locked`.
- [x] Run `git diff --check`; no whitespace errors found. Auth token remains in a sensitive Authorization header and is not included in API error strings.
- [ ] Report that real account personalization still needs a playback check after restarting the app.
