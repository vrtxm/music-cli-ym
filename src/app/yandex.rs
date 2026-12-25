use super::App;
use crate::core::queue::{QueueSource, yandex_track_id};
use crate::core::types::RequestId;
use crate::core::yandex::api::YandexQuality;
use crate::core::yandex::api::YandexStream;
use crate::core::yandex::model::{YandexCollectionKind, YandexItem, YandexPage, YandexTrack};
use crate::core::yandex::wave::WaveFeedback;
use crate::core::yandex::worker::{
    YandexCommand, YandexEvent, YandexTarget, YandexWaveBatch, YandexWaveSettings,
};
use crate::core::ytm::thumbnails::ThumbnailLoader;
use crate::ui::text_input::TextField;
use crossbeam_channel::{Receiver, Sender};
use std::collections::{HashMap, HashSet, VecDeque};

#[derive(Default)]
struct WaveTrackHistory {
    ids: HashSet<String>,
    order: VecDeque<String>,
}

impl WaveTrackHistory {
    const CAPACITY: usize = 256;

    fn key(track_id: &str) -> String {
        track_id
            .split(':')
            .next()
            .filter(|id| !id.is_empty())
            .unwrap_or(track_id)
            .to_owned()
    }

    fn contains(&self, track_id: &str) -> bool {
        self.ids.contains(&Self::key(track_id))
    }

    fn insert(&mut self, track_id: &str) -> bool {
        let key = Self::key(track_id);
        if !self.ids.insert(key.clone()) {
            return false;
        }
        self.order.push_back(key);
        if self.order.len() > Self::CAPACITY
            && let Some(expired) = self.order.pop_front()
        {
            self.ids.remove(&expired);
        }
        true
    }

    fn clear(&mut self) {
        self.ids.clear();
        self.order.clear();
    }
}

#[derive(Clone, Copy)]
enum PendingWaveSetting {
    Mood,
    Diversity,
}

struct PendingYandexMutation {
    track_id: String,
    liked: Option<bool>,
    disliked: bool,
    skip_after_success: bool,
}

pub struct YandexState {
    pub search: TextField,
    pub page: YandexPage,
    pub selected: usize,
    pub scroll: usize,
    pub target: YandexTarget,
    pub account_name: Option<String>,
    pub login_code: Option<(String, String)>,
    pub status: Option<String>,
    pub generation: u64,
    pub wave_pending: bool,
    pub wave_started: bool,
    wave_generation: u64,
    pub quality: YandexQuality,
    pub thumbnails: ThumbnailLoader,
    pub wave_settings: Option<YandexWaveSettings>,
    pub wave_settings_loading: bool,
    pending_wave_setting: Option<PendingWaveSetting>,
    wave_history: WaveTrackHistory,
    command_tx: Option<Sender<YandexCommand>>,
    event_rx: Option<Receiver<YandexEvent>>,
    next_request: RequestId,
    pending_page: Option<(RequestId, u64)>,
    append_page: bool,
    pending_mutations: HashMap<RequestId, PendingYandexMutation>,
}

impl Default for YandexState {
    fn default() -> Self {
        Self {
            search: TextField::default(),
            page: YandexPage::default(),
            selected: 0,
            scroll: 0,
            target: YandexTarget::Likes { page: 0 },
            account_name: None,
            login_code: None,
            status: None,
            generation: 1,
            wave_pending: false,
            wave_started: false,
            wave_generation: 0,
            quality: YandexQuality::High,
            thumbnails: ThumbnailLoader::default(),
            wave_settings: None,
            wave_settings_loading: false,
            pending_wave_setting: None,
            wave_history: WaveTrackHistory::default(),
            command_tx: None,
            event_rx: None,
            next_request: 1,
            pending_page: None,
            append_page: false,
            pending_mutations: HashMap::new(),
        }
    }
}

impl Drop for YandexState {
    fn drop(&mut self) {
        if let Some(tx) = &self.command_tx {
            let _ = tx.try_send(YandexCommand::Shutdown);
        }
    }
}

impl YandexState {
    pub fn open_wave_menu(&mut self) {
        if self.wave_settings.is_none() {
            self.load_wave_settings();
        }
    }

    fn ensure_worker(&mut self) {
        if self.command_tx.is_none() {
            let (commands, events) = crate::core::yandex::worker::spawn();
            self.command_tx = Some(commands);
            self.event_rx = Some(events);
        }
    }

    pub(super) fn send(&mut self, command: YandexCommand) -> bool {
        self.ensure_worker();
        self.command_tx
            .as_ref()
            .is_some_and(|tx| tx.try_send(command).is_ok())
    }

    fn request_page(&mut self, target: YandexTarget) {
        self.generation = self.generation.wrapping_add(1);
        self.target = target.clone();
        self.page = YandexPage::default();
        self.selected = 0;
        self.scroll = 0;
        let request_id = self.next_request;
        self.next_request = self.next_request.wrapping_add(1).max(1);
        let generation = self.generation;
        self.pending_page = Some((request_id, generation));
        self.append_page = false;
        if !self.send(YandexCommand::Load {
            request_id,
            generation,
            target,
        }) {
            self.status = Some("Очередь запросов Яндекс Музыки занята".into());
            self.pending_page = None;
        } else {
            self.status = Some("Загрузка…".into());
        }
    }

    pub fn login(&mut self) {
        self.cancel_wave();
        self.wave_history.clear();
        self.status = Some("Открой код входа Яндекса в браузере".into());
        if !self.send(YandexCommand::Login) {
            self.status = Some("Не удалось отправить запрос входа".into());
        }
    }

    pub fn logout(&mut self) {
        self.cancel_wave();
        if !self.send(YandexCommand::Logout) {
            self.status = Some("Не удалось отправить запрос выхода".into());
        }
    }

    pub fn load_home(&mut self) {
        self.request_page(YandexTarget::Home);
    }

    pub fn submit_search(&mut self) {
        let query = self.search.as_str().trim().to_owned();
        if !query.is_empty() {
            self.request_page(YandexTarget::Search { query, page: 0 });
        }
    }

    pub fn load_likes(&mut self) {
        self.request_page(YandexTarget::Likes { page: 0 });
    }

    pub fn load_playlists(&mut self) {
        self.request_page(YandexTarget::Playlists);
    }

    pub fn load_more(&mut self) {
        if self.pending_page.is_some() || !self.page.has_more {
            return;
        }
        let target = match self.target.clone() {
            YandexTarget::Search { query, page } => YandexTarget::Search {
                query,
                page: page + 1,
            },
            YandexTarget::Likes { page } => YandexTarget::Likes { page: page + 1 },
            _ => return,
        };
        self.generation = self.generation.wrapping_add(1);
        self.target = target.clone();
        let request_id = self.next_request;
        self.next_request = self.next_request.wrapping_add(1).max(1);
        let generation = self.generation;
        self.pending_page = Some((request_id, generation));
        self.append_page = true;
        self.status = Some("Загрузка следующей страницы…".into());
        if !self.send(YandexCommand::Load {
            request_id,
            generation,
            target,
        }) {
            self.status = Some("Очередь запросов Яндекс Музыки занята".into());
            self.pending_page = None;
        }
    }

    pub fn activate_selected(&mut self) -> Option<YandexTrack> {
        match self.page.items.get(self.selected)?.clone() {
            YandexItem::Track(track) => Some(track),
            YandexItem::Collection(item) => {
                let target = match item.kind {
                    YandexCollectionKind::Album => YandexTarget::Album(item.id),
                    YandexCollectionKind::Artist => YandexTarget::Artist(item.id),
                    YandexCollectionKind::Playlist => {
                        let (uid, kind) = item.id.split_once(':')?;
                        YandexTarget::Playlist {
                            uid: uid.parse().ok()?,
                            kind: kind.parse().ok()?,
                        }
                    }
                };
                self.request_page(target);
                None
            }
        }
    }

    pub fn move_selection(&mut self, delta: isize) {
        if !self.page.items.is_empty() {
            self.selected = self
                .selected
                .saturating_add_signed(delta)
                .min(self.page.items.len() - 1);
        }
    }

    pub fn play_wave(&mut self) {
        if self.wave_pending {
            return;
        }
        self.wave_generation = self.wave_generation.wrapping_add(1);
        let generation = self.wave_generation;
        let command = YandexCommand::StartWave { generation };
        if !self.send(command) {
            self.status = Some("Не удалось отправить запрос «Моей волны»".into());
            return;
        }
        self.wave_pending = true;
        self.wave_started = true;
    }

    pub(super) fn cancel_wave(&mut self) {
        self.wave_generation = self.wave_generation.wrapping_add(1);
        self.wave_pending = false;
        self.wave_started = false;
    }

    pub fn toggle_quality(&mut self) {
        self.quality = match self.quality {
            YandexQuality::High => YandexQuality::DataSaver,
            YandexQuality::DataSaver => YandexQuality::High,
        };
        self.status = Some(match self.quality {
            YandexQuality::High => "Качество: высокое".into(),
            YandexQuality::DataSaver => "Качество: экономное".into(),
        });
    }

    pub fn load_wave_settings(&mut self) {
        if self.wave_settings_loading {
            return;
        }
        self.wave_settings_loading = true;
        if !self.send(YandexCommand::LoadWaveSettings) {
            self.wave_settings_loading = false;
            self.pending_wave_setting = None;
            self.status = Some("Не удалось отправить запрос настроек «Моей волны»".into());
        }
    }

    pub fn cycle_wave_mood(&mut self) {
        let Some(mut settings) = self.wave_settings else {
            self.pending_wave_setting = Some(PendingWaveSetting::Mood);
            self.load_wave_settings();
            return;
        };
        let previous = settings;
        settings.mood_energy = match settings.mood_energy {
            yamuse::MoodEnergy::All => yamuse::MoodEnergy::Fun,
            yamuse::MoodEnergy::Fun => yamuse::MoodEnergy::Active,
            yamuse::MoodEnergy::Active => yamuse::MoodEnergy::Calm,
            yamuse::MoodEnergy::Calm => yamuse::MoodEnergy::Sad,
            yamuse::MoodEnergy::Sad => yamuse::MoodEnergy::All,
        };
        self.wave_settings = Some(settings);
        if !self.send(YandexCommand::SetWaveSettings(settings)) {
            self.wave_settings = Some(previous);
            self.status = Some("Сервис Яндекс Музыки занят".into());
        }
    }

    pub fn set_wave_mood(&mut self, mood_energy: yamuse::MoodEnergy) {
        let Some(mut settings) = self.wave_settings else {
            self.status = Some("Сначала дождись загрузки настроек «Моей волны»".into());
            return;
        };
        if settings.mood_energy == mood_energy {
            return;
        }
        let previous = settings;
        settings.mood_energy = mood_energy;
        self.wave_settings = Some(settings);
        if !self.send(YandexCommand::SetWaveSettings(settings)) {
            self.wave_settings = Some(previous);
            self.status = Some("Сервис Яндекс Музыки занят".into());
        }
    }

    pub fn cycle_wave_diversity(&mut self) {
        let Some(mut settings) = self.wave_settings else {
            self.pending_wave_setting = Some(PendingWaveSetting::Diversity);
            self.load_wave_settings();
            return;
        };
        let previous = settings;
        settings.diversity = match settings.diversity {
            yamuse::Diversity::Default => yamuse::Diversity::Favorite,
            yamuse::Diversity::Favorite => yamuse::Diversity::Popular,
            yamuse::Diversity::Popular => yamuse::Diversity::Discover,
            yamuse::Diversity::Discover => yamuse::Diversity::Default,
        };
        self.wave_settings = Some(settings);
        if !self.send(YandexCommand::SetWaveSettings(settings)) {
            self.wave_settings = Some(previous);
            self.status = Some("Сервис Яндекс Музыки занят".into());
        }
    }

    pub fn set_wave_diversity(&mut self, diversity: yamuse::Diversity) {
        let Some(mut settings) = self.wave_settings else {
            self.status = Some("Сначала дождись загрузки настроек «Моей волны»".into());
            return;
        };
        if settings.diversity == diversity {
            return;
        }
        let previous = settings;
        settings.diversity = diversity;
        self.wave_settings = Some(settings);
        if !self.send(YandexCommand::SetWaveSettings(settings)) {
            self.wave_settings = Some(previous);
            self.status = Some("Сервис Яндекс Музыки занят".into());
        }
    }

    pub fn shake_wave(&mut self) {
        if self.wave_pending {
            return;
        }
        self.wave_generation = self.wave_generation.wrapping_add(1);
        let generation = self.wave_generation;
        if !self.send(YandexCommand::ShakeWave { generation }) {
            self.status = Some("Не удалось встряхнуть «Мою волну»".into());
            return;
        }
        self.wave_pending = true;
        self.wave_started = true;
        self.status = Some("Обновляю рекомендации «Моей волны»…".into());
    }

    fn request_next_wave(&mut self) {
        if !self.wave_pending && self.wave_started {
            self.wave_generation = self.wave_generation.wrapping_add(1);
            let generation = self.wave_generation;
            if !self.send(YandexCommand::ContinueWave { generation }) {
                self.status = Some("Не удалось запросить продолжение «Моей волны»".into());
                return;
            }
            self.wave_pending = true;
        }
    }
}

impl App {
    pub(super) fn wave_feedback_current(
        &mut self,
        event: yamuse::RotorFeedback,
        seconds: Option<f64>,
    ) {
        if !self.queue.is_mix || !self.yandex.wave_started {
            return;
        }
        let Some(crate::core::queue::QueueSource::Yandex(track)) =
            self.queue.current().map(|entry| &entry.source)
        else {
            return;
        };
        let (track_id, batch_id) = (track.id.clone(), track.radio_batch_id.clone());
        if matches!(event, yamuse::RotorFeedback::TrackStarted) {
            self.yandex.wave_history.insert(&track_id);
        }
        let feedback = match event {
            yamuse::RotorFeedback::RadioStarted => WaveFeedback::RadioStarted { batch_id },
            yamuse::RotorFeedback::TrackStarted => {
                WaveFeedback::TrackStarted { track_id, batch_id }
            }
            yamuse::RotorFeedback::TrackFinished => WaveFeedback::TrackFinished {
                track_id,
                seconds: seconds.unwrap_or_default(),
                batch_id,
            },
            yamuse::RotorFeedback::Skip => WaveFeedback::Skip {
                track_id,
                seconds: seconds.unwrap_or_default(),
                batch_id,
            },
        };
        let _ = self.yandex.send(YandexCommand::WaveFeedback(feedback));
    }

    pub fn yandex_switch(&mut self) {
        self.yandex.ensure_worker();
        if self.yandex.page.items.is_empty() && self.yandex.pending_page.is_none() {
            self.yandex.load_likes();
        }
    }

    pub fn yandex_login(&mut self) {
        self.yandex.login();
    }

    pub fn yandex_logout(&mut self) {
        self.yandex.logout();
    }

    pub fn yandex_submit_search(&mut self) {
        self.yandex.submit_search();
    }

    pub fn yandex_activate(&mut self) {
        if let Some(track) = self.yandex.activate_selected() {
            let (tracks, start) = yandex_tracks_for_queue(&self.yandex.page.items, &track.id)
                .unwrap_or_else(|| (vec![track], 0));
            self.start_queue(
                tracks
                    .into_iter()
                    .map(|track| (yandex_track_id(&track.id), QueueSource::Yandex(track)))
                    .collect(),
                start,
                true,
                None,
                false,
            );
        }
    }

    pub fn yandex_enqueue(&mut self) {
        let Some(YandexItem::Track(track)) =
            self.yandex.page.items.get(self.yandex.selected).cloned()
        else {
            return;
        };
        if self.queue.current().is_none() {
            self.start_queue(
                vec![(yandex_track_id(&track.id), QueueSource::Yandex(track))],
                0,
                true,
                None,
                false,
            );
        } else {
            self.queue.append(vec![(
                yandex_track_id(&track.id),
                QueueSource::Yandex(track),
            )]);
            self.audio.set_queue_revision(self.queue.revision);
            self.yandex.status = Some("Трек добавлен в очередь".into());
        }
    }

    pub fn yandex_like_selected(&mut self, disliked: bool) {
        let Some(YandexItem::Track(track)) =
            self.yandex.page.items.get(self.yandex.selected).cloned()
        else {
            return;
        };
        self.rate_yandex_track(track, disliked);
    }

    pub fn yandex_like_current(&mut self, disliked: bool) {
        let Some(QueueSource::Yandex(track)) = self.queue.current().map(|entry| &entry.source)
        else {
            return;
        };
        self.rate_yandex_track(track.clone(), disliked);
    }

    fn rate_yandex_track(&mut self, track: YandexTrack, disliked: bool) {
        let request_id = self.alloc_req();
        let next_like = (!disliked).then_some(!track.liked.unwrap_or(false));
        let is_current_track = self.queue.current().is_some_and(
            |entry| matches!(&entry.source, QueueSource::Yandex(current) if current.id == track.id),
        );
        let is_current_wave = self.queue.is_mix && self.yandex.wave_started && is_current_track;
        let wave_feedback = if is_current_wave {
            let batch_id = track.radio_batch_id.clone();
            Some(if disliked {
                WaveFeedback::Dislike {
                    track_id: track.id.clone(),
                    seconds: self.snapshot.position_ms as f64 / 1000.0,
                    batch_id,
                }
            } else if next_like == Some(true) {
                WaveFeedback::Like {
                    track_id: track.id.clone(),
                    batch_id,
                }
            } else {
                WaveFeedback::Unlike {
                    track_id: track.id.clone(),
                    batch_id,
                }
            })
        } else {
            None
        };
        if self.yandex.send(YandexCommand::Rate {
            request_id,
            track_id: track.id.clone(),
            liked: next_like,
            disliked: disliked.then_some(true),
        }) {
            self.yandex.pending_mutations.insert(
                request_id,
                PendingYandexMutation {
                    track_id: track.id,
                    liked: next_like,
                    disliked,
                    skip_after_success: disliked && is_current_track,
                },
            );
            if let Some(feedback) = wave_feedback {
                let _ = self.yandex.send(YandexCommand::WaveFeedback(feedback));
            }
            self.yandex.status = Some(if disliked {
                "Сохраняю дизлайк…".into()
            } else if next_like == Some(true) {
                "Сохраняю лайк…".into()
            } else {
                "Снимаю лайк…".into()
            });
        } else {
            self.yandex.status = Some("Не удалось отправить изменение в аккаунт".into());
        }
    }

    pub fn yandex_wave(&mut self) {
        self.queue.continuation = None;
        self.yandex.play_wave();
    }

    pub fn yandex_shake_wave(&mut self) {
        if self.queue.is_mix && self.queue.clear_upcoming_yandex() {
            self.audio.set_queue_revision(self.queue.revision);
            self.prime_next_track();
        }
        self.yandex.shake_wave();
    }

    pub(super) fn handle_yandex_events(&mut self) {
        let Some(rx) = &self.yandex.event_rx else {
            return;
        };
        let events: Vec<_> = rx.try_iter().collect();
        for event in events {
            match event {
                YandexEvent::LoginCode {
                    verification_url,
                    user_code,
                } => {
                    self.yandex.login_code = Some((verification_url, user_code));
                    self.yandex.status =
                        Some("Подтверди вход в браузере, затем дождись подключения".into());
                }
                YandexEvent::LoginPending => {}
                YandexEvent::Account { display_name } => {
                    self.yandex.account_name = Some(display_name.clone());
                    self.yandex.login_code = None;
                    self.yandex.status = Some(format!("Подключён аккаунт: {display_name}"));
                    self.yandex.load_likes();
                }
                YandexEvent::LoggedOut => {
                    self.yandex.account_name = None;
                    self.yandex.login_code = None;
                    self.yandex.page = YandexPage::default();
                    self.yandex.cancel_wave();
                    self.yandex.wave_history.clear();
                    self.yandex.wave_settings = None;
                    self.yandex.pending_wave_setting = None;
                    self.yandex.wave_settings_loading = false;
                    self.yandex.status = Some("Выход из аккаунта Яндекс Музыки".into());
                }
                YandexEvent::Page {
                    request_id,
                    generation,
                    page,
                } => {
                    if self.yandex.pending_page == Some((request_id, generation))
                        && generation == self.yandex.generation
                    {
                        self.yandex.pending_page = None;
                        match page {
                            Ok(page) => {
                                let appending = self.yandex.append_page;
                                if appending {
                                    self.yandex.page.items.extend(page.items);
                                    self.yandex.page.has_more = page.has_more;
                                } else {
                                    self.yandex.page = page;
                                }
                                self.yandex.append_page = false;
                                if !appending {
                                    self.yandex.selected = 0;
                                }
                                self.yandex.status = None;
                            }
                            Err(message) => {
                                self.yandex.append_page = false;
                                self.yandex.status = Some(message);
                            }
                        }
                    }
                }
                YandexEvent::Resolved {
                    request_id,
                    generation,
                    stream,
                } => self.handle_yandex_resolved(request_id, generation, stream),
                YandexEvent::Lyrics { track_id, text } => {
                    if self.snapshot.track_id == Some(track_id)
                        && self.loaded_lyrics_track == Some(track_id)
                    {
                        if let Some(text) = text {
                            let synced = crate::core::lyrics::parse_lrc(&text);
                            self.lyrics = if synced.is_empty() {
                                let lines = text
                                    .lines()
                                    .map(str::trim)
                                    .filter(|line| !line.is_empty())
                                    .map(str::to_owned)
                                    .collect::<Vec<_>>();
                                if lines.is_empty() {
                                    crate::core::lyrics::LyricsState::Unavailable
                                } else {
                                    crate::core::lyrics::LyricsState::Plain {
                                        lines,
                                        source: "Яндекс Музыка".into(),
                                    }
                                }
                            } else {
                                crate::core::lyrics::LyricsState::Synced {
                                    lines: synced,
                                    source: "Яндекс Музыка".into(),
                                }
                            };
                        }
                    }
                }
                YandexEvent::Mutation { request_id, result } => match result {
                    Ok(()) => {
                        if let Some(pending) = self.yandex.pending_mutations.remove(&request_id) {
                            let PendingYandexMutation {
                                track_id,
                                liked,
                                disliked,
                                skip_after_success,
                            } = pending;
                            if let Some(liked) = liked {
                                for item in &mut self.yandex.page.items {
                                    if let YandexItem::Track(track) = item
                                        && track.id == track_id
                                    {
                                        track.liked = Some(liked);
                                    }
                                }
                                self.queue.set_yandex_liked(&track_id, liked);
                                if !liked
                                    && matches!(self.yandex.target, YandexTarget::Likes { .. })
                                {
                                    self.yandex.page.items.retain(|item| !matches!(item, YandexItem::Track(track) if track.id == track_id));
                                    self.yandex.selected = self
                                        .yandex
                                        .selected
                                        .min(self.yandex.page.items.len().saturating_sub(1));
                                }
                            }
                            let should_skip = skip_after_success
                                && self.queue.current().is_some_and(|entry| {
                                    matches!(&entry.source, QueueSource::Yandex(track) if track.id == track_id)
                                });
                            if should_skip {
                                self.next_track();
                            }
                            self.yandex.status = Some(if disliked {
                                if should_skip {
                                    "Дизлайк сохранён · переключаю трек".into()
                                } else {
                                    "Дизлайк сохранён".into()
                                }
                            } else if liked == Some(true) {
                                "Добавлено в «Мне понравилось»".into()
                            } else if liked == Some(false) {
                                "Удалено из «Мне понравилось»".into()
                            } else {
                                "Изменение сохранено".into()
                            });
                        }
                    }
                    Err(message) => {
                        self.yandex.pending_mutations.remove(&request_id);
                        self.yandex.status = Some(message);
                    }
                },
                YandexEvent::WaveBatch { generation, batch } => {
                    self.handle_yandex_wave(generation, batch)
                }
                YandexEvent::WaveSettings(result) => {
                    self.yandex.wave_settings_loading = false;
                    let pending = self.yandex.pending_wave_setting.take();
                    match result {
                        Ok(settings) => {
                            self.yandex.wave_settings = Some(settings);
                            self.yandex.status = None;
                            match pending {
                                Some(PendingWaveSetting::Mood) => self.yandex.cycle_wave_mood(),
                                Some(PendingWaveSetting::Diversity) => {
                                    self.yandex.cycle_wave_diversity()
                                }
                                None => {}
                            }
                        }
                        Err(message) => {
                            self.yandex.pending_wave_setting = None;
                            self.yandex.status = Some(message);
                        }
                    }
                }
                YandexEvent::WaveSettingsChanged(result) => match result {
                    Ok(()) if self.yandex.wave_started => {
                        self.yandex_shake_wave();
                    }
                    Ok(()) => self.yandex.status = Some("Настройки «Моей волны» сохранены".into()),
                    Err(message) => {
                        self.yandex.wave_settings = None;
                        self.yandex.status = Some(message);
                    }
                },
                YandexEvent::Error(message) => self.yandex.status = Some(message),
            }
        }
        if self.queue.remaining() <= 2 && self.yandex.wave_started && self.queue.is_mix {
            self.yandex.request_next_wave();
        }
    }

    fn handle_yandex_wave(&mut self, generation: u64, batch: Result<YandexWaveBatch, String>) {
        if generation != self.yandex.wave_generation || !self.yandex.wave_started {
            return;
        }
        self.yandex.wave_pending = false;
        match batch {
            Ok(batch) => {
                let mut batch_seen = HashSet::new();
                let entries = batch
                    .tracks
                    .into_iter()
                    .filter(|track| {
                        !self.yandex.wave_history.contains(&track.id)
                            && !(self.queue.is_mix && self.queue.contains_yandex_track(&track.id))
                            && batch_seen.insert(WaveTrackHistory::key(&track.id))
                    })
                    .map(|track| (yandex_track_id(&track.id), QueueSource::Yandex(track)))
                    .collect::<Vec<_>>();
                if entries.is_empty() {
                    self.yandex.wave_started = false;
                    self.yandex.status = Some(
                        "Яндекс не предложил новых треков; остановил повторную загрузку".into(),
                    );
                    return;
                }
                if self.queue.is_mix && self.queue.current().is_some() {
                    self.queue.append(entries);
                } else {
                    self.start_queue(entries, 0, true, None, true);
                    let _ =
                        self.yandex
                            .send(YandexCommand::WaveFeedback(WaveFeedback::RadioStarted {
                                batch_id: batch.batch_id,
                            }));
                }
                self.yandex.status = None;
                self.audio.set_queue_revision(self.queue.revision);
                self.prime_next_track();
            }
            Err(message) => {
                self.yandex.wave_started = false;
                self.yandex.status = Some(message);
            }
        }
    }

    fn handle_yandex_resolved(
        &mut self,
        request_id: RequestId,
        response_generation: u64,
        stream: Result<YandexStream, String>,
    ) {
        if let Some((id, entry_id, generation)) = self.transport.yandex_prefetch
            && id == request_id
        {
            self.transport.yandex_prefetch = None;
            if generation == self.yandex.generation
                && response_generation == generation
                && self
                    .queue
                    .next(self.config.repeat, true)
                    .and_then(|pos| self.queue.entry(pos))
                    .map(|entry| entry.id)
                    == Some(entry_id)
                && let Ok(stream) = stream
            {
                self.transport.yandex_prefetched =
                    Some((entry_id, stream, std::time::Instant::now()));
            }
            return;
        }
        let Some((pending_id, entry_id, intent)) = self.transport.yandex_resolving else {
            return;
        };
        if pending_id != request_id {
            return;
        }
        let Some(entry) = self
            .queue
            .current()
            .filter(|entry| entry.id == entry_id)
            .cloned()
        else {
            return;
        };
        self.transport.yandex_resolving = None;
        match stream {
            Ok(stream) => self.open_yandex_resolved(&entry, stream, intent),
            Err(message) => {
                self.yandex.status = Some(message.clone());
                self.set_status(message);
            }
        }
    }

    pub(super) fn open_yandex_resolved(
        &mut self,
        entry: &crate::core::queue::QueueEntry,
        stream: YandexStream,
        intent: super::transport::OpenIntent,
    ) {
        let meta = crate::core::types::TrackMeta {
            id: entry.track_id,
            source: crate::core::types::TrackSource::HttpVod {
                url: stream.url,
                ext: stream.codec.clone(),
                headers: Vec::new(),
                cover_url: stream.track.cover_url.clone(),
            },
            file_name: stream.track.title.clone(),
            title: stream.track.title.clone(),
            artist: stream.track.artist.clone(),
            album: stream.track.album.clone(),
            album_artist: None,
            track_number: None,
            disc_number: None,
            duration_ms: stream.track.duration_ms,
            container: stream.codec.clone(),
            codec: stream.codec,
            sample_rate: None,
            channels: Some(2),
            bit_depth: None,
            bitrate_kbps: stream.bitrate_kbps,
            file_size: 0,
            mtime_secs: 0,
            first_seen_secs: 0,
            search_haystack: String::new(),
        };
        self.pending_stream_meta = Some(meta.clone());
        let playable = crate::core::types::Playable::from(&meta);
        self.send_playable(entry, playable, intent);
    }
}

fn yandex_tracks_for_queue(
    items: &[YandexItem],
    selected_id: &str,
) -> Option<(Vec<YandexTrack>, usize)> {
    let mut tracks = Vec::new();
    let mut start = None;
    for item in items {
        if let YandexItem::Track(track) = item {
            if track.id == selected_id && start.is_none() {
                start = Some(tracks.len());
            }
            tracks.push(track.clone());
        }
    }
    start.map(|start| (tracks, start))
}

#[cfg(test)]
mod queue_tests {
    use super::{WaveTrackHistory, yandex_tracks_for_queue};
    use crate::core::yandex::model::{
        YandexCollection, YandexCollectionKind, YandexItem, YandexTrack,
    };

    fn track(id: &str) -> YandexItem {
        YandexItem::Track(YandexTrack {
            id: id.into(),
            title: id.into(),
            artist: "artist".into(),
            album: "album".into(),
            duration_ms: None,
            cover_url: None,
            liked: None,
            available: true,
            radio_batch_id: None,
        })
    }

    #[test]
    fn selected_track_keeps_page_order_and_skips_collection_cards() {
        let page = vec![
            track("first"),
            YandexItem::Collection(YandexCollection {
                kind: YandexCollectionKind::Album,
                id: "album-id".into(),
                title: "album".into(),
                subtitle: "artist".into(),
                cover_url: None,
            }),
            track("selected"),
            track("next"),
        ];

        let (tracks, start) = yandex_tracks_for_queue(&page, "selected").unwrap();

        assert_eq!(
            tracks
                .iter()
                .map(|track| track.id.as_str())
                .collect::<Vec<_>>(),
            ["first", "selected", "next"]
        );
        assert_eq!(start, 1);
    }

    #[test]
    fn wave_history_suppresses_duplicate_track_ids_across_albums() {
        let mut history = WaveTrackHistory::default();

        assert!(history.insert("42:9"));
        assert!(!history.insert("42:17"));
        assert!(history.insert("43:9"));
    }

    #[test]
    fn wave_history_is_bounded_and_allows_old_tracks_after_eviction() {
        let mut history = WaveTrackHistory::default();
        for id in 0..WaveTrackHistory::CAPACITY {
            assert!(history.insert(&id.to_string()));
        }

        assert!(history.insert(&WaveTrackHistory::CAPACITY.to_string()));
        assert!(history.insert("0"));
    }

    #[test]
    fn wave_does_not_send_duplicate_start_while_pending() {
        let mut state = super::YandexState::default();
        let (tx, rx) = crossbeam_channel::bounded(4);
        state.command_tx = Some(tx);

        state.play_wave();
        state.play_wave();

        assert!(matches!(
            rx.try_recv(),
            Ok(crate::core::yandex::worker::YandexCommand::StartWave { .. })
        ));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn late_wave_batch_does_not_replace_playlist_queue() {
        use crate::core::queue::QueueSource;
        use crate::core::yandex::worker::{YandexEvent, YandexWaveBatch};

        let (mut app, _, _) = crate::app::App::for_test(crate::app::AppConfig::default());
        let (commands, _) = crossbeam_channel::bounded(4);
        let (events, rx) = crossbeam_channel::bounded(4);
        app.yandex.command_tx = Some(commands);
        app.yandex.event_rx = Some(rx);
        app.yandex.play_wave();
        let generation = app.yandex.wave_generation;
        app.start_queue(vec![(123, QueueSource::Local)], 0, true, None, false);
        events
            .send(YandexEvent::WaveBatch {
                generation,
                batch: Ok(YandexWaveBatch {
                    tracks: vec![],
                    batch_id: None,
                }),
            })
            .unwrap();

        app.handle_yandex_events();

        assert_eq!(app.queue.track_ids(), [123]);
        assert!(!app.yandex.wave_started);
        assert!(!app.yandex.wave_pending);
    }

    #[test]
    fn late_wave_batch_is_ignored_after_logout() {
        use crate::core::queue::QueueSource;
        use crate::core::yandex::worker::{YandexEvent, YandexWaveBatch};

        let (mut app, _, _) = crate::app::App::for_test(crate::app::AppConfig::default());
        let (commands, _) = crossbeam_channel::bounded(4);
        let (events, rx) = crossbeam_channel::bounded(4);
        app.yandex.command_tx = Some(commands);
        app.yandex.event_rx = Some(rx);
        app.start_queue(vec![(123, QueueSource::Local)], 0, true, None, false);
        app.yandex.play_wave();
        let generation = app.yandex.wave_generation;
        app.yandex.logout();
        events
            .send(YandexEvent::WaveBatch {
                generation,
                batch: Ok(YandexWaveBatch {
                    tracks: vec![],
                    batch_id: None,
                }),
            })
            .unwrap();

        app.handle_yandex_events();

        assert_eq!(app.queue.track_ids(), [123]);
        assert!(!app.yandex.wave_started);
        assert!(!app.yandex.wave_pending);
    }

    #[test]
    fn returning_to_wave_keeps_played_track_history() {
        let mut state = super::YandexState::default();
        let (tx, rx) = crossbeam_channel::bounded(4);
        state.command_tx = Some(tx);
        assert!(state.wave_history.insert("42:9"));
        state.cancel_wave();
        state.play_wave();

        assert!(matches!(
            rx.try_recv(),
            Ok(crate::core::yandex::worker::YandexCommand::StartWave { .. })
        ));
        assert!(!state.wave_history.insert("42:17"));
        assert!(state.wave_pending);
        assert!(state.wave_started);
    }

    #[test]
    fn rating_current_wave_track_updates_account_and_session() {
        use crate::core::queue::{QueueSource, yandex_track_id};
        use crate::core::yandex::model::YandexTrack;
        use crate::core::yandex::wave::WaveFeedback;
        use crate::core::yandex::worker::YandexCommand;

        let (mut app, _, _) = crate::app::App::for_test(crate::app::AppConfig::default());
        let (commands, rx) = crossbeam_channel::bounded(4);
        app.yandex.command_tx = Some(commands);
        let track = YandexTrack {
            id: "42:9".into(),
            title: "track".into(),
            artist: "artist".into(),
            album: "album".into(),
            duration_ms: Some(180_000),
            cover_url: None,
            liked: Some(false),
            available: true,
            radio_batch_id: Some("batch-1".into()),
        };
        app.queue.replace(
            vec![(yandex_track_id(&track.id), QueueSource::Yandex(track))],
            0,
            false,
        );
        app.queue.is_mix = true;
        app.yandex.wave_started = true;

        app.yandex_like_current(false);

        assert!(matches!(
            rx.try_recv(),
            Ok(YandexCommand::Rate {
                liked: Some(true),
                ..
            })
        ));
        assert!(matches!(
            rx.try_recv(),
            Ok(YandexCommand::WaveFeedback(WaveFeedback::Like { track_id, batch_id }))
                if track_id == "42:9" && batch_id.as_deref() == Some("batch-1")
        ));
    }

    #[test]
    fn wave_suggestions_are_marked_played_only_after_track_starts() {
        use crate::core::yandex::model::YandexTrack;
        use crate::core::yandex::worker::YandexWaveBatch;

        let (mut app, _, _) = crate::app::App::for_test(crate::app::AppConfig::default());
        let (commands, _) = crossbeam_channel::bounded(8);
        app.yandex.command_tx = Some(commands);
        app.yandex.wave_generation = 3;
        app.yandex.wave_pending = true;
        app.yandex.wave_started = true;
        app.handle_yandex_wave(
            3,
            Ok(YandexWaveBatch {
                tracks: vec![YandexTrack {
                    id: "42:9".into(),
                    title: "track".into(),
                    artist: "artist".into(),
                    album: "album".into(),
                    duration_ms: Some(180_000),
                    cover_url: None,
                    liked: None,
                    available: true,
                    radio_batch_id: Some("batch-1".into()),
                }],
                batch_id: Some("batch-1".into()),
            }),
        );

        assert!(!app.yandex.wave_history.contains("42:9"));
        app.wave_feedback_current(yamuse::RotorFeedback::TrackStarted, None);
        assert!(app.yandex.wave_history.contains("42:9"));
    }

    #[test]
    fn next_wave_batch_does_not_append_a_track_already_in_the_queue() {
        use crate::core::queue::{QueueSource, yandex_track_id};
        use crate::core::yandex::model::YandexTrack;
        use crate::core::yandex::worker::YandexWaveBatch;

        let (mut app, _, _) = crate::app::App::for_test(crate::app::AppConfig::default());
        let (commands, _) = crossbeam_channel::bounded(8);
        app.yandex.command_tx = Some(commands);
        let make_track = |id: &str| YandexTrack {
            id: id.into(),
            title: id.into(),
            artist: "artist".into(),
            album: "album".into(),
            duration_ms: Some(180_000),
            cover_url: None,
            liked: None,
            available: true,
            radio_batch_id: Some("batch-1".into()),
        };
        let queued = make_track("42:9");
        app.queue.replace(
            vec![(yandex_track_id(&queued.id), QueueSource::Yandex(queued))],
            0,
            false,
        );
        app.queue.is_mix = true;
        app.yandex.wave_generation = 2;
        app.yandex.wave_pending = true;
        app.yandex.wave_started = true;

        app.handle_yandex_wave(
            2,
            Ok(YandexWaveBatch {
                tracks: vec![make_track("42:17"), make_track("43:9")],
                batch_id: Some("batch-1".into()),
            }),
        );

        assert_eq!(
            app.queue.track_ids(),
            [yandex_track_id("42:9"), yandex_track_id("43:9")]
        );
    }

    #[test]
    fn first_wave_mood_key_loads_then_applies_the_requested_change() {
        use crate::core::yandex::worker::{YandexCommand, YandexEvent, YandexWaveSettings};

        let (mut app, _, _) = crate::app::App::for_test(crate::app::AppConfig::default());
        let (commands, command_rx) = crossbeam_channel::bounded(4);
        let (event_tx, event_rx) = crossbeam_channel::bounded(4);
        app.yandex.command_tx = Some(commands);
        app.yandex.event_rx = Some(event_rx);

        app.yandex.cycle_wave_mood();
        assert!(matches!(
            command_rx.try_recv(),
            Ok(YandexCommand::LoadWaveSettings)
        ));
        event_tx
            .send(YandexEvent::WaveSettings(Ok(YandexWaveSettings {
                mood_energy: yamuse::MoodEnergy::All,
                diversity: yamuse::Diversity::Default,
                language: yamuse::StationLanguage::Any,
                station_type: yamuse::StationType::Rotor,
            })))
            .unwrap();

        app.handle_yandex_events();

        assert!(matches!(
            command_rx.try_recv(),
            Ok(YandexCommand::SetWaveSettings(YandexWaveSettings {
                mood_energy: yamuse::MoodEnergy::Fun,
                ..
            }))
        ));
    }
}
