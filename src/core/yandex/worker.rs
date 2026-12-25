use super::api::{YandexQuality, YandexStream, resolve_playable_track};
use super::model::{
    YandexCollection, YandexCollectionKind, YandexItem, YandexPage, YandexTrack,
    yandex_items_from_search, yandex_track_from_api,
};
use super::secrets::{YandexTokenStore, YandexTokens};
use super::wave::{WaveBatch, WaveFeedback, WaveSessionApi, WaveSessionController};
use crate::core::types::RequestId;
use crossbeam_channel::{Receiver, Sender, bounded};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use yamuse::Client;

const PAGE_SIZE: usize = 50;
const WAVE_STATION: &str = "user:onyourwave";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum YandexTarget {
    Home,
    Search { query: String, page: u32 },
    Likes { page: usize },
    Playlists,
    Album(String),
    Artist(String),
    Playlist { uid: i64, kind: i64 },
}

pub enum YandexCommand {
    Login,
    Logout,
    Load {
        request_id: RequestId,
        generation: u64,
        target: YandexTarget,
    },
    Resolve {
        request_id: RequestId,
        generation: u64,
        track: YandexTrack,
        quality: YandexQuality,
    },
    Prefetch {
        request_id: RequestId,
        generation: u64,
        track: YandexTrack,
        quality: YandexQuality,
    },
    Lyrics {
        track_id: crate::core::types::TrackId,
        provider_id: String,
    },
    Rate {
        request_id: RequestId,
        track_id: String,
        liked: Option<bool>,
        disliked: Option<bool>,
    },
    StartWave {
        generation: u64,
    },
    ShakeWave {
        generation: u64,
    },
    ContinueWave {
        generation: u64,
    },
    LoadWaveSettings,
    SetWaveSettings(YandexWaveSettings),
    WaveFeedback(WaveFeedback),
    Shutdown,
}

pub enum YandexEvent {
    LoginCode {
        verification_url: String,
        user_code: String,
    },
    LoginPending,
    Account {
        display_name: String,
    },
    LoggedOut,
    Page {
        request_id: RequestId,
        generation: u64,
        page: Result<YandexPage, String>,
    },
    Resolved {
        request_id: RequestId,
        generation: u64,
        stream: Result<YandexStream, String>,
    },
    Lyrics {
        track_id: crate::core::types::TrackId,
        text: Option<String>,
    },
    Mutation {
        request_id: RequestId,
        result: Result<(), String>,
    },
    WaveBatch {
        generation: u64,
        batch: Result<YandexWaveBatch, String>,
    },
    WaveSettings(Result<YandexWaveSettings, String>),
    WaveSettingsChanged(Result<(), String>),
    Error(String),
}

#[derive(Clone, Copy, Debug, Default)]
pub struct YandexWaveSettings {
    pub mood_energy: yamuse::MoodEnergy,
    pub diversity: yamuse::Diversity,
    pub language: yamuse::StationLanguage,
    pub station_type: yamuse::StationType,
}

pub struct YandexWaveBatch {
    pub tracks: Vec<YandexTrack>,
    pub batch_id: Option<String>,
}

struct PendingLogin {
    device_code: String,
    options: yamuse::DeviceAuthOptions,
    interval: Duration,
    expires_at: Instant,
    next_poll: Instant,
}

pub fn spawn() -> (Sender<YandexCommand>, Receiver<YandexEvent>) {
    let (commands, command_rx) = bounded(64);
    let (event_tx, events) = bounded(64);
    std::thread::Builder::new()
        .name("yandex-music-api".into())
        .spawn(move || run(command_rx, event_tx))
        .expect("Не удалось запустить worker Яндекс Музыки");
    (commands, events)
}

fn run(commands: Receiver<YandexCommand>, events: Sender<YandexEvent>) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(_) => {
            let _ = events.send(YandexEvent::Error(
                "Не удалось запустить сетевой runtime Яндекс Музыки".into(),
            ));
            return;
        }
    };
    let store = YandexTokenStore::new();
    let mut client: Option<Client> = None;
    let mut tokens: Option<YandexTokens> = None;
    let mut wave_session: Option<WaveSessionController> = None;
    let mut pending_login: Option<PendingLogin> = None;

    if let Ok(Some(stored)) = store.load() {
        match runtime.block_on(restore_client(&stored, &store)) {
            Ok((restored, restored_tokens, name)) => {
                client = Some(restored);
                tokens = Some(restored_tokens);
                let _ = events.send(YandexEvent::Account { display_name: name });
            }
            Err(message) => {
                let _ = events.send(YandexEvent::Error(message));
            }
        }
    }

    loop {
        let timeout = pending_login
            .as_ref()
            .map(|login| {
                login
                    .next_poll
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(100))
            })
            .unwrap_or(Duration::from_millis(100));
        match commands.recv_timeout(timeout) {
            Ok(YandexCommand::Shutdown)
            | Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
            Ok(command) => {
                let result = handle_command(
                    command,
                    &runtime,
                    &events,
                    &store,
                    &mut client,
                    &mut tokens,
                    &mut wave_session,
                    &mut pending_login,
                );
                if let Err(message) = result {
                    let _ = events.send(YandexEvent::Error(message));
                }
            }
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
        }
        if pending_login
            .as_ref()
            .is_some_and(|login| Instant::now() >= login.next_poll)
        {
            poll_login(
                &runtime,
                &events,
                &store,
                &mut client,
                &mut tokens,
                &mut pending_login,
            );
        }
    }
}

fn handle_command(
    command: YandexCommand,
    runtime: &tokio::runtime::Runtime,
    events: &Sender<YandexEvent>,
    store: &YandexTokenStore,
    client: &mut Option<Client>,
    tokens: &mut Option<YandexTokens>,
    wave_session: &mut Option<WaveSessionController>,
    pending_login: &mut Option<PendingLogin>,
) -> Result<(), String> {
    match command {
        YandexCommand::Shutdown => return Ok(()),
        YandexCommand::Login => {
            // A new device flow may replace the active account. Never carry
            // its radio session (and OAuth token) into the newly authorized account.
            *wave_session = None;
            let anonymous = Client::anonymous()
                .map_err(|_| "Не удалось начать вход в Яндекс Музыку".to_owned())?;
            let options = yamuse::DeviceAuthOptions::default();
            let code = runtime
                .block_on(anonymous.request_device_code(&options))
                .map_err(|_| "Не удалось получить код авторизации Яндекса".to_owned())?;
            let device_code = code
                .device_code
                .ok_or_else(|| "Яндекс не вернул код авторизации".to_owned())?;
            let interval = Duration::from_secs(code.interval.unwrap_or(5).max(3));
            let expires_at = Instant::now() + Duration::from_secs(code.expires_in.unwrap_or(300));
            let next_poll = Instant::now() + interval;
            let _ = events.send(YandexEvent::LoginCode {
                verification_url: code
                    .verification_url
                    .unwrap_or_else(|| "https://ya.ru/device".into()),
                user_code: code.user_code.unwrap_or_else(|| "код отсутствует".into()),
            });
            *pending_login = Some(PendingLogin {
                device_code,
                options,
                interval,
                expires_at,
                next_poll,
            });
        }
        YandexCommand::Logout => {
            *pending_login = None;
            *client = None;
            *tokens = None;
            if let Some(session) = wave_session.as_mut() {
                session.clear();
            }
            *wave_session = None;
            store
                .clear()
                .map_err(|_| "Не удалось удалить локальную сессию Яндекс Музыки".to_owned())?;
            let _ = events.send(YandexEvent::LoggedOut);
        }
        YandexCommand::Load {
            request_id,
            generation,
            target,
        } => {
            let active = client
                .as_ref()
                .ok_or_else(|| "Подключи аккаунт Яндекс Музыки в настройках".to_owned())?;
            let page = runtime.block_on(load_page(active, target));
            let _ = events.send(YandexEvent::Page {
                request_id,
                generation,
                page,
            });
        }
        YandexCommand::Resolve {
            request_id,
            generation,
            track,
            quality,
        } => {
            let active = client
                .as_ref()
                .ok_or_else(|| "Подключи аккаунт Яндекс Музыки в настройках".to_owned())?;
            let stream = runtime.block_on(resolve_playable_track(active, track, quality));
            let _ = events.send(YandexEvent::Resolved {
                request_id,
                generation,
                stream,
            });
        }
        YandexCommand::Prefetch {
            request_id,
            generation,
            track,
            quality,
        } => {
            if let Some(active) = client.as_ref().cloned() {
                let events = events.clone();
                std::thread::spawn(move || {
                    let stream = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .map_err(|_| "Не удалось запустить предзагрузку".to_owned())
                        .and_then(|runtime| {
                            runtime.block_on(resolve_playable_track(&active, track, quality))
                        });
                    if let Ok(ref resolved) = stream {
                        let _ =
                            crate::core::stream::http_source::prefetch_http_prefix(&resolved.url);
                    }
                    let _ = events.send(YandexEvent::Resolved {
                        request_id,
                        generation,
                        stream,
                    });
                });
            } else {
                let _ = events.send(YandexEvent::Resolved {
                    request_id,
                    generation,
                    stream: Err("Подключи аккаунт Яндекс Музыки".into()),
                });
            }
        }
        YandexCommand::Lyrics {
            track_id,
            provider_id,
        } => {
            let active = client
                .as_ref()
                .ok_or_else(|| "Подключи аккаунт Яндекс Музыки в настройках".to_owned())?;
            let text = runtime.block_on(async {
                if let Ok(lyrics) = active
                    .track_lyrics(&provider_id, yamuse::LyricsFormat::Lrc)
                    .await
                    && let Ok(text) = lyrics.text(active.transport()).await
                {
                    return Some(text);
                }
                if let Ok(lyrics) = active
                    .track_lyrics(&provider_id, yamuse::LyricsFormat::Text)
                    .await
                {
                    return lyrics.text(active.transport()).await.ok();
                }
                None
            });
            let _ = events.send(YandexEvent::Lyrics { track_id, text });
        }
        YandexCommand::Rate {
            request_id,
            track_id,
            liked,
            disliked,
        } => {
            let active = client
                .as_ref()
                .ok_or_else(|| "Подключи аккаунт Яндекс Музыки в настройках".to_owned())?;
            let numeric_id = track_id
                .split(':')
                .next()
                .and_then(|id| id.parse::<i64>().ok())
                .ok_or_else(|| "Некорректный ID трека Яндекс Музыки".to_owned())?;
            let result = runtime.block_on(async {
                if let Some(liked) = liked {
                    active
                        .set_liked(yamuse::Likeable::Track, [numeric_id], liked, None)
                        .await
                        .map_err(|_| "Не удалось изменить лайк".to_owned())?;
                }
                if let Some(disliked) = disliked {
                    active
                        .set_disliked(yamuse::Dislikeable::Track, [numeric_id], disliked, None)
                        .await
                        .map_err(|_| "Не удалось изменить дизлайк".to_owned())?;
                }
                Ok::<_, String>(())
            });
            let _ = events.send(YandexEvent::Mutation { request_id, result });
        }
        YandexCommand::StartWave { generation } => {
            let batch = match client
                .as_ref()
                .and_then(|active| active.token().map(|token| (active.base_url(), token)))
            {
                Some((api_base, token)) => {
                    let session = wave_session
                        .get_or_insert_with(|| WaveSessionController::new(api_base, token));
                    runtime
                        .block_on(session.start())
                        .map(session_batch)
                        .map_err(|error| error.to_string())
                }
                None => Err("Подключи аккаунт Яндекс Музыки в настройках".to_owned()),
            };
            let _ = events.send(YandexEvent::WaveBatch { generation, batch });
        }
        YandexCommand::ShakeWave { generation } => {
            let batch = match client
                .as_ref()
                .and_then(|active| active.token().map(|token| (active.base_url(), token)))
            {
                Some((api_base, token)) => {
                    let session = wave_session
                        .get_or_insert_with(|| WaveSessionController::new(api_base, token));
                    runtime
                        .block_on(async {
                            let batch = session.shake().await?;
                            let _ = session
                                .feedback(&WaveFeedback::RadioStarted {
                                    batch_id: batch.batch_id.clone(),
                                })
                                .await;
                            Ok::<_, super::wave::WaveApiError>(batch)
                        })
                        .map(session_batch)
                        .map_err(|error| error.to_string())
                }
                None => Err("Подключи аккаунт Яндекс Музыки в настройках".to_owned()),
            };
            let _ = events.send(YandexEvent::WaveBatch { generation, batch });
        }
        YandexCommand::ContinueWave { generation } => {
            let batch = match client
                .as_ref()
                .and_then(|active| active.token().map(|token| (active.base_url(), token)))
            {
                Some((api_base, token)) => {
                    let session = wave_session
                        .get_or_insert_with(|| WaveSessionController::new(api_base, token));
                    runtime
                        .block_on(session.next())
                        .map(session_batch)
                        .map_err(|error| error.to_string())
                }
                None => Err("Подключи аккаунт Яндекс Музыки в настройках".to_owned()),
            };
            let _ = events.send(YandexEvent::WaveBatch { generation, batch });
        }
        YandexCommand::LoadWaveSettings => {
            let result = if let Some(active) = client.as_ref() {
                runtime.block_on(async {
                    let stations = active
                        .rotor_station_info(WAVE_STATION)
                        .await
                        .map_err(|_| "Не удалось загрузить настройки «Моей волны»".to_owned())?;
                    let selected = stations
                        .first()
                        .and_then(|station| {
                            station.settings2.as_ref().or(station.settings.as_ref())
                        })
                        .ok_or_else(|| {
                            "Яндекс не вернул настройки «Моей волны» для этого аккаунта".to_owned()
                        })?;
                    let mood_energy = match selected.mood_energy.as_deref().unwrap_or("all") {
                        "all" => yamuse::MoodEnergy::All,
                        "fun" => yamuse::MoodEnergy::Fun,
                        "active" => yamuse::MoodEnergy::Active,
                        "calm" => yamuse::MoodEnergy::Calm,
                        "sad" => yamuse::MoodEnergy::Sad,
                        _ => return Err("Яндекс вернул неизвестную настройку настроения".into()),
                    };
                    let diversity = match selected.diversity.as_deref().unwrap_or("default") {
                        "default" => yamuse::Diversity::Default,
                        "favorite" => yamuse::Diversity::Favorite,
                        "popular" => yamuse::Diversity::Popular,
                        "discover" => yamuse::Diversity::Discover,
                        _ => return Err("Яндекс вернул неизвестную настройку разнообразия".into()),
                    };
                    let language = match selected.language.as_deref().unwrap_or("not-russian") {
                        "any" => yamuse::StationLanguage::Any,
                        "russian" => yamuse::StationLanguage::Russian,
                        "not-russian" => yamuse::StationLanguage::NotRussian,
                        _ => return Err("Яндекс вернул неизвестную языковую настройку".into()),
                    };
                    let station_type = yamuse::StationType::Rotor;
                    Ok::<_, String>(YandexWaveSettings {
                        mood_energy,
                        diversity,
                        language,
                        station_type,
                    })
                })
            } else {
                Err("Подключи аккаунт Яндекс Музыки в настройках".to_owned())
            };
            let _ = events.send(YandexEvent::WaveSettings(result));
        }
        YandexCommand::SetWaveSettings(settings) => {
            let result = match client
                .as_ref()
                .and_then(|active| active.token().map(|token| (active.base_url(), token)))
            {
                Some((api_base, token)) => runtime
                    .block_on(WaveSessionApi::new(api_base, token).set_station_settings(
                        WAVE_STATION,
                        settings.mood_energy,
                        settings.diversity,
                        settings.language,
                        settings.station_type,
                    ))
                    .map(|_| ())
                    .map_err(|error| error.to_string()),
                None => Err("Подключи аккаунт Яндекс Музыки в настройках".to_owned()),
            };
            let _ = events.send(YandexEvent::WaveSettingsChanged(result));
        }
        YandexCommand::WaveFeedback(event) => {
            let Some(session) = wave_session.as_mut() else {
                return Ok(());
            };
            if let WaveFeedback::TrackStarted { track_id, .. } = &event {
                session.note_track_started(track_id);
            }
            runtime
                .block_on(session.feedback(&event))
                .map_err(|_| "Не удалось отправить событие в «Мою волну»".to_owned())?;
        }
    }
    let _ = tokens;
    Ok(())
}

fn poll_login(
    runtime: &tokio::runtime::Runtime,
    events: &Sender<YandexEvent>,
    store: &YandexTokenStore,
    client: &mut Option<Client>,
    tokens: &mut Option<YandexTokens>,
    pending_login: &mut Option<PendingLogin>,
) {
    let Some(login) = pending_login.as_mut() else {
        return;
    };
    if Instant::now() >= login.expires_at {
        *pending_login = None;
        let _ = events.send(YandexEvent::Error(
            "Истёк срок кода входа в Яндекс Музыку".into(),
        ));
        return;
    }
    let anonymous = match Client::anonymous() {
        Ok(client) => client,
        Err(_) => return,
    };
    let result = runtime.block_on(anonymous.poll_device_token(&login.device_code, &login.options));
    match result {
        Ok(None) => {
            login.next_poll = Instant::now() + login.interval;
            let _ = events.try_send(YandexEvent::LoginPending);
        }
        Ok(Some(token)) => {
            let Some(access) = token.access_token else {
                *pending_login = None;
                let _ = events.send(YandexEvent::Error("Яндекс не вернул токен доступа".into()));
                return;
            };
            let refresh = token.refresh_token.unwrap_or_default();
            let expiry = unix_now().saturating_add(token.expires_in.unwrap_or(3600));
            let new_tokens = YandexTokens::new(access, refresh, expiry);
            match runtime.block_on(client_for_tokens(&new_tokens)) {
                Ok((new_client, name)) => match store.save(&new_tokens) {
                    Ok(()) => {
                        *client = Some(new_client);
                        *tokens = Some(new_tokens);
                        *pending_login = None;
                        let _ = events.send(YandexEvent::Account { display_name: name });
                    }
                    Err(_) => {
                        *pending_login = None;
                        let _ = events.send(YandexEvent::Error(
                            "Вход выполнен, но безопасно сохранить сессию не удалось".into(),
                        ));
                    }
                },
                Err(message) => {
                    *pending_login = None;
                    let _ = events.send(YandexEvent::Error(message));
                }
            }
        }
        Err(_) => {
            *pending_login = None;
            let _ = events.send(YandexEvent::Error(
                "Яндекс отклонил авторизацию или код истёк".into(),
            ));
        }
    }
}

async fn restore_client(
    store: &YandexTokens,
    token_store: &YandexTokenStore,
) -> Result<(Client, YandexTokens, String), String> {
    let result = client_for_tokens(store).await;
    match result {
        Ok((client, name)) => Ok((client, store.clone(), name)),
        Err(_) if !store.refresh_token().is_empty() => {
            let anonymous = Client::anonymous()
                .map_err(|_| "Не удалось обновить сессию Яндекс Музыки".to_owned())?;
            let options = yamuse::DeviceAuthOptions::default();
            let refreshed = anonymous
                .refresh_token(store.refresh_token(), &options)
                .await
                .map_err(|_| "Сессия Яндекс Музыки истекла. Выполни вход заново".to_owned())?;
            let access = refreshed
                .access_token
                .ok_or_else(|| "Яндекс не вернул токен доступа".to_owned())?;
            let refresh = refreshed
                .refresh_token
                .unwrap_or_else(|| store.refresh_token().to_owned());
            let tokens = YandexTokens::new(
                access,
                refresh,
                unix_now().saturating_add(refreshed.expires_in.unwrap_or(3600)),
            );
            let (client, name) = client_for_tokens(&tokens).await?;
            token_store
                .save(&tokens)
                .map_err(|_| "Не удалось безопасно сохранить обновлённую сессию".to_owned())?;
            Ok((client, tokens, name))
        }
        Err(message) => Err(message),
    }
}

async fn client_for_tokens(tokens: &YandexTokens) -> Result<(Client, String), String> {
    let client = Client::builder()
        .token(tokens.access_token())
        .build()
        .map_err(|_| "Не удалось создать клиент Яндекс Музыки".to_owned())?;
    let _ = client
        .init()
        .await
        .map_err(|_| "Не удалось подтвердить сессию Яндекс Музыки".to_owned())?;
    let name = client
        .me()
        .and_then(|status| status.account.and_then(|account| account.login))
        .unwrap_or_else(|| "аккаунт подключён".into());
    Ok((client, name))
}

async fn load_page(client: &Client, target: YandexTarget) -> Result<YandexPage, String> {
    match target {
        YandexTarget::Search { query, page } => {
            let results = client
                .search(&query, yamuse::SearchQuery::default().page(page))
                .await
                .map_err(|_| "Поиск Яндекс Музыки завершился ошибкой".to_owned())?;
            let items = yandex_items_from_search(&results);
            let has_more = results
                .tracks
                .as_ref()
                .is_some_and(|block| block.has_more(page))
                || results
                    .albums
                    .as_ref()
                    .is_some_and(|block| block.has_more(page))
                || results
                    .artists
                    .as_ref()
                    .is_some_and(|block| block.has_more(page))
                || results
                    .playlists
                    .as_ref()
                    .is_some_and(|block| block.has_more(page));
            Ok(YandexPage {
                title: format!("Поиск: {query}"),
                items,
                has_more,
            })
        }
        YandexTarget::Home => {
            let mut items = Vec::new();
            let playlists = client
                .user_playlists_list(None)
                .await
                .map_err(|_| "Не удалось загрузить плейлисты".to_owned())?;
            items.extend(playlists.iter().filter_map(playlist_collection));
            Ok(YandexPage {
                title: "Моя библиотека".into(),
                items,
                has_more: false,
            })
        }
        YandexTarget::Likes { page } => {
            let library = client
                .liked_tracks(None)
                .await
                .map_err(|_| "Не удалось загрузить любимые треки".to_owned())?;
            let ids = library
                .tracks
                .iter()
                .skip(page * PAGE_SIZE)
                .take(PAGE_SIZE)
                .filter_map(|track| track.id.as_ref().map(ToString::to_string))
                .collect::<Vec<_>>();
            let tracks = client
                .tracks(ids)
                .await
                .map_err(|_| "Не удалось загрузить любимые треки".to_owned())?;
            let items = tracks
                .iter()
                .filter_map(|track| {
                    yandex_track_from_api(track).ok().map(|mut track| {
                        track.liked = Some(true);
                        YandexItem::Track(track)
                    })
                })
                .collect();
            Ok(YandexPage {
                title: "Мне нравится".into(),
                items,
                has_more: (page + 1) * PAGE_SIZE < library.tracks.len(),
            })
        }
        YandexTarget::Playlists => {
            let playlists = client
                .user_playlists_list(None)
                .await
                .map_err(|_| "Не удалось загрузить плейлисты".to_owned())?;
            Ok(YandexPage {
                title: "Плейлисты".into(),
                items: playlists.iter().filter_map(playlist_collection).collect(),
                has_more: false,
            })
        }
        YandexTarget::Album(id) => {
            let album = client
                .album_with_tracks(id)
                .await
                .map_err(|_| "Не удалось открыть альбом".to_owned())?;
            let items = album
                .tracks()
                .iter()
                .filter_map(|track| yandex_track_from_api(track).ok().map(YandexItem::Track))
                .collect();
            Ok(YandexPage {
                title: album.title.unwrap_or_else(|| "Альбом".into()),
                items,
                has_more: false,
            })
        }
        YandexTarget::Artist(id) => {
            let brief = client
                .artist_brief_info(&id)
                .await
                .map_err(|_| "Не удалось открыть исполнителя".to_owned())?;
            let mut items = brief
                .popular_tracks
                .iter()
                .filter_map(|track| yandex_track_from_api(track).ok().map(YandexItem::Track))
                .collect::<Vec<_>>();
            let mut albums = Vec::new();
            for page in 0..10 {
                let query = yamuse::ArtistAlbumsQuery::default()
                    .page(page)
                    .page_size(50);
                let listing = client
                    .artist_discography_albums(&id, query)
                    .await
                    .map_err(|_| "Не удалось загрузить дискографию исполнителя".to_owned())?;
                let has_next = listing.pager.as_ref().is_some_and(|pager| pager.has_next());
                albums.extend(listing.albums);
                if !has_next {
                    break;
                }
            }
            if albums.is_empty() {
                albums.extend(brief.albums);
            }
            items.extend(albums.iter().filter_map(album_collection));
            let title = brief
                .artist
                .and_then(|artist| artist.name)
                .unwrap_or_else(|| "Исполнитель".into());
            Ok(YandexPage {
                title,
                items,
                has_more: false,
            })
        }
        YandexTarget::Playlist { uid, kind } => {
            let playlist = client
                .user_playlist(kind, Some(uid))
                .await
                .map_err(|_| "Не удалось открыть плейлист".to_owned())?;
            let tracks = playlist
                .tracks
                .iter()
                .filter_map(|entry| entry.track.as_ref())
                .filter_map(|track| yandex_track_from_api(track).ok().map(YandexItem::Track))
                .collect();
            Ok(YandexPage {
                title: playlist.title.unwrap_or_else(|| "Плейлист".into()),
                items: tracks,
                has_more: false,
            })
        }
    }
}

fn album_collection(album: &yamuse::models::Album) -> Option<YandexItem> {
    Some(YandexItem::Collection(YandexCollection {
        kind: YandexCollectionKind::Album,
        id: album.id?.to_string(),
        title: album.title.clone().unwrap_or_else(|| "Альбом".into()),
        subtitle: album.artists_name(),
        cover_url: album.cover_url("400x400"),
    }))
}

fn playlist_collection(playlist: &yamuse::models::Playlist) -> Option<YandexItem> {
    let uid = playlist.uid?;
    let kind = playlist.kind?;
    Some(YandexItem::Collection(YandexCollection {
        kind: YandexCollectionKind::Playlist,
        id: format!("{uid}:{kind}"),
        title: playlist.title.clone().unwrap_or_else(|| "Плейлист".into()),
        subtitle: playlist
            .owner
            .as_ref()
            .and_then(|owner| owner.name.clone())
            .unwrap_or_default(),
        cover_url: playlist
            .cover
            .as_ref()
            .and_then(|cover| cover.uri.as_deref())
            .map(|uri| uri.replace("%%", "400x400"))
            .map(|uri| {
                if uri.starts_with("http") {
                    uri
                } else {
                    format!("https://{uri}")
                }
            }),
    }))
}

fn session_batch(batch: WaveBatch) -> YandexWaveBatch {
    YandexWaveBatch {
        tracks: batch.tracks,
        batch_id: batch.batch_id,
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod wave_worker_tests {
    use super::*;

    #[test]
    fn unauthenticated_wave_request_returns_batch_error_with_generation() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let store = YandexTokenStore::new();
        let (events, rx) = bounded(2);
        let mut client = None;
        let mut tokens = None;
        let mut session = None;
        let mut pending_login = None;

        handle_command(
            YandexCommand::StartWave { generation: 7 },
            &runtime,
            &events,
            &store,
            &mut client,
            &mut tokens,
            &mut session,
            &mut pending_login,
        )
        .unwrap();

        assert!(matches!(
            rx.try_recv(),
            Ok(YandexEvent::WaveBatch {
                generation: 7,
                batch: Err(_),
            })
        ));
    }
}
