use crossbeam_channel::{Receiver, Sender, bounded};
use mpris_server::{
    LocalPlayerInterface, LocalRootInterface, LocalServer, Metadata, PlaybackRate, PlaybackStatus,
    Property, Time, TrackId, Volume,
    zbus::{Result, fdo},
};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub art_url: Option<String>,
    pub track_id: Option<String>,
    pub duration_us: Option<i64>,
    pub position_us: i64,
    pub volume: f64,
    pub status: PlaybackStatus,
}
impl Default for Snapshot {
    fn default() -> Self {
        Self {
            title: None,
            artist: None,
            album: None,
            art_url: None,
            track_id: None,
            duration_us: None,
            position_us: 0,
            volume: 0.7,
            status: PlaybackStatus::Stopped,
        }
    }
}

#[derive(Debug)]
pub enum Action {
    PlayPause,
    Play,
    Pause,
    Stop,
    Next,
    Previous,
    Seek(i64),
    SetVolume(f64),
    Quit,
}

#[derive(Clone)]
struct Player {
    snapshot: Arc<Mutex<Snapshot>>,
    actions: Sender<Action>,
}

impl Player {
    fn action(&self, action: Action) -> fdo::Result<()> {
        self.actions
            .try_send(action)
            .map_err(|_| fdo::Error::Failed("player command queue is full".into()))
    }
    fn state(&self) -> Snapshot {
        self.snapshot.lock().map(|s| s.clone()).unwrap_or_default()
    }
    fn metadata(&self) -> Metadata {
        let state = self.state();
        let mut metadata = Metadata::new();
        metadata.set_trackid(Some(
            TrackId::try_from(
                state
                    .track_id
                    .unwrap_or_else(|| "/org/mpris/MediaPlayer2/TrackList/NoTrack".into()),
            )
            .unwrap_or_else(|_| {
                TrackId::try_from("/org/mpris/MediaPlayer2/TrackList/NoTrack").unwrap()
            }),
        ));
        metadata.set_title(state.title);
        metadata.set_artist(state.artist.map(|a| vec![a]));
        metadata.set_album(state.album);
        metadata.set_art_url(state.art_url);
        metadata.set_length(state.duration_us.map(Time::from_micros));
        metadata
    }
}

impl LocalRootInterface for Player {
    async fn raise(&self) -> fdo::Result<()> {
        Ok(())
    }
    async fn quit(&self) -> fdo::Result<()> {
        self.action(Action::Quit)
    }
    async fn can_quit(&self) -> fdo::Result<bool> {
        Ok(false)
    }
    async fn fullscreen(&self) -> fdo::Result<bool> {
        Ok(false)
    }
    async fn set_fullscreen(&self, _: bool) -> Result<()> {
        Ok(())
    }
    async fn can_set_fullscreen(&self) -> fdo::Result<bool> {
        Ok(false)
    }
    async fn can_raise(&self) -> fdo::Result<bool> {
        Ok(false)
    }
    async fn has_track_list(&self) -> fdo::Result<bool> {
        Ok(false)
    }
    async fn identity(&self) -> fdo::Result<String> {
        Ok("music-cli".into())
    }
    async fn desktop_entry(&self) -> fdo::Result<String> {
        Ok("music-cli".into())
    }
    async fn supported_uri_schemes(&self) -> fdo::Result<Vec<String>> {
        Ok(vec![])
    }
    async fn supported_mime_types(&self) -> fdo::Result<Vec<String>> {
        Ok(vec![])
    }
}

impl LocalPlayerInterface for Player {
    async fn next(&self) -> fdo::Result<()> {
        self.action(Action::Next)
    }
    async fn previous(&self) -> fdo::Result<()> {
        self.action(Action::Previous)
    }
    async fn pause(&self) -> fdo::Result<()> {
        self.action(Action::Pause)
    }
    async fn play_pause(&self) -> fdo::Result<()> {
        self.action(Action::PlayPause)
    }
    async fn stop(&self) -> fdo::Result<()> {
        self.action(Action::Stop)
    }
    async fn play(&self) -> fdo::Result<()> {
        self.action(Action::Play)
    }
    async fn seek(&self, offset: Time) -> fdo::Result<()> {
        self.action(Action::Seek(
            self.state()
                .position_us
                .saturating_add(offset.as_micros())
                .max(0),
        ))
    }
    async fn set_position(&self, _: TrackId, position: Time) -> fdo::Result<()> {
        self.action(Action::Seek(position.as_micros().max(0)))
    }
    async fn open_uri(&self, _: String) -> fdo::Result<()> {
        Ok(())
    }
    async fn playback_status(&self) -> fdo::Result<PlaybackStatus> {
        Ok(self.state().status)
    }
    async fn loop_status(&self) -> fdo::Result<mpris_server::LoopStatus> {
        Ok(mpris_server::LoopStatus::None)
    }
    async fn set_loop_status(&self, _: mpris_server::LoopStatus) -> Result<()> {
        Ok(())
    }
    async fn rate(&self) -> fdo::Result<PlaybackRate> {
        Ok(PlaybackRate::default())
    }
    async fn set_rate(&self, _: PlaybackRate) -> Result<()> {
        Ok(())
    }
    async fn shuffle(&self) -> fdo::Result<bool> {
        Ok(false)
    }
    async fn set_shuffle(&self, _: bool) -> Result<()> {
        Ok(())
    }
    async fn metadata(&self) -> fdo::Result<Metadata> {
        Ok(Player::metadata(self))
    }
    async fn volume(&self) -> fdo::Result<Volume> {
        Ok(self.state().volume)
    }
    async fn set_volume(&self, volume: Volume) -> Result<()> {
        self.actions
            .try_send(Action::SetVolume(volume))
            .map_err(|_| mpris_server::zbus::Error::Failure("player command queue is full".into()))
    }
    async fn position(&self) -> fdo::Result<Time> {
        Ok(Time::from_micros(self.state().position_us.max(0)))
    }
    async fn minimum_rate(&self) -> fdo::Result<PlaybackRate> {
        Ok(PlaybackRate::default())
    }
    async fn maximum_rate(&self) -> fdo::Result<PlaybackRate> {
        Ok(PlaybackRate::default())
    }
    async fn can_go_next(&self) -> fdo::Result<bool> {
        Ok(true)
    }
    async fn can_go_previous(&self) -> fdo::Result<bool> {
        Ok(true)
    }
    async fn can_play(&self) -> fdo::Result<bool> {
        Ok(true)
    }
    async fn can_pause(&self) -> fdo::Result<bool> {
        Ok(true)
    }
    async fn can_seek(&self) -> fdo::Result<bool> {
        Ok(true)
    }
    async fn can_control(&self) -> fdo::Result<bool> {
        Ok(true)
    }
}

pub fn spawn() -> (Sender<Snapshot>, Receiver<Action>) {
    let (updates, update_rx) = bounded::<Snapshot>(4);
    let (action_tx, actions) = bounded::<Action>(32);
    std::thread::Builder::new()
        .name("mpris-dbus".into())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(_) => return,
            };
            let local = tokio::task::LocalSet::new();
            let snapshot = Arc::new(Mutex::new(Snapshot::default()));
            let player = Player {
                snapshot: snapshot.clone(),
                actions: action_tx,
            };
            let metadata_player = player.clone();
            if let Err(error) = runtime.block_on(local.run_until(async move {
                let server = LocalServer::new("music_cli", player).await?;
                tokio::task::spawn_local(server.run());
                loop {
                    while let Ok(update) = update_rx.try_recv() {
                        let old = snapshot
                            .lock()
                            .map(|state| state.clone())
                            .unwrap_or_default();
                        if let Ok(mut state) = snapshot.lock() {
                            *state = update.clone();
                        }
                        let mut changed = Vec::new();
                        if old.status != update.status {
                            changed.push(Property::PlaybackStatus(update.status));
                        }
                        if old.volume != update.volume {
                            changed.push(Property::Volume(update.volume));
                        }
                        if old.track_id != update.track_id
                            || old.title != update.title
                            || old.artist != update.artist
                            || old.album != update.album
                            || old.art_url != update.art_url
                            || old.duration_us != update.duration_us
                        {
                            changed.push(Property::Metadata(metadata_player.metadata()));
                        }
                        if !changed.is_empty() {
                            let _ = server.properties_changed(changed).await;
                        }
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                }
                #[allow(unreachable_code)]
                Ok::<(), mpris_server::zbus::Error>(())
            })) {
                eprintln!("MPRIS не запущен: {error}");
            }
        })
        .ok();
    (updates, actions)
}
