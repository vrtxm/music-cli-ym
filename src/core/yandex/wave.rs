use crate::core::yandex::model::{YandexTrack, yandex_track_from_api};
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderValue};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

const MUSIC_CLIENT: &str = "YandexMusicWebNext/1.0.0";
const WEB_USER_AGENT: &str =
    "Mozilla/5.0 (X11; Linux x86_64; rv:162.0) Gecko/20100101 Firefox/162.0";
const WEB_WAVE_FROM: &str = "web-wave_landing_screen-radio-wheel-default";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WaveApiError {
    UnknownSession,
    Request(String),
    InvalidResponse(&'static str),
}

impl fmt::Display for WaveApiError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownSession => formatter.write_str("Сессия «Моей волны» истекла"),
            Self::Request(message) => formatter.write_str(message),
            Self::InvalidResponse(message) => formatter.write_str(message),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaveBatch {
    pub tracks: Vec<YandexTrack>,
    pub batch_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaveSession {
    pub id: String,
    pub batch: WaveBatch,
}

#[derive(Debug, Clone, PartialEq)]
pub enum WaveFeedback {
    RadioStarted {
        batch_id: Option<String>,
    },
    TrackStarted {
        track_id: String,
        batch_id: Option<String>,
    },
    TrackFinished {
        track_id: String,
        seconds: f64,
        batch_id: Option<String>,
    },
    Skip {
        track_id: String,
        seconds: f64,
        batch_id: Option<String>,
    },
    Like {
        track_id: String,
        batch_id: Option<String>,
    },
    Unlike {
        track_id: String,
        batch_id: Option<String>,
    },
    Dislike {
        track_id: String,
        seconds: f64,
        batch_id: Option<String>,
    },
}

#[derive(Default)]
pub struct PlayedTrackQueue {
    ids: Vec<String>,
    seen: HashSet<String>,
}

impl PlayedTrackQueue {
    pub fn insert(&mut self, track_id: &str) -> bool {
        if track_id.is_empty() || !self.seen.insert(track_id.to_owned()) {
            return false;
        }
        self.ids.push(track_id.to_owned());
        true
    }

    pub fn ids(&self) -> &[String] {
        &self.ids
    }

    pub fn clear(&mut self) {
        self.ids.clear();
        self.seen.clear();
    }
}

pub struct WaveSessionApi {
    http: reqwest::Client,
    api_base: String,
    oauth_token: String,
}

impl WaveSessionApi {
    pub fn new(api_base: &str, oauth_token: &str) -> Self {
        Self {
            http: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(15))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new()),
            api_base: api_base.trim_end_matches('/').to_owned(),
            oauth_token: oauth_token.to_owned(),
        }
    }

    pub async fn create(&self, queue: &[String]) -> Result<WaveSession, WaveApiError> {
        self.create_with_seed("user:onyourwave", queue).await
    }

    async fn create_with_seed(
        &self,
        seed: &str,
        queue: &[String],
    ) -> Result<WaveSession, WaveApiError> {
        let response = self
            .post(
                "/rotor/session/new",
                json!({
                    "seeds": [seed],
                    "includeTracksInResponse": true,
                    "includeWaveModel": true,
                    "interactive": true,
                    "queue": queue,
                }),
            )
            .await?;
        let result = result_value(response)?;
        let id = result
            .get("radioSessionId")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .ok_or(WaveApiError::InvalidResponse(
                "Ответ Яндекса не содержит ID radio session",
            ))?
            .to_owned();
        let batch = parse_batch(&result)?;
        Ok(WaveSession { id, batch })
    }

    pub async fn next(
        &self,
        session_id: &str,
        queue: &[String],
    ) -> Result<WaveBatch, WaveApiError> {
        self.next_with_feedback(session_id, queue, &[]).await
    }

    async fn next_with_feedback(
        &self,
        session_id: &str,
        queue: &[String],
        feedbacks: &[Value],
    ) -> Result<WaveBatch, WaveApiError> {
        let path = format!("/rotor/session/{}/tracks", encode_path_segment(session_id));
        let response = self
            .post(
                &path,
                json!({
                    "queue": queue,
                    "feedbacks": feedbacks,
                }),
            )
            .await?;
        let result = result_value(response)?;
        if result
            .get("unknownSession")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            return Err(WaveApiError::UnknownSession);
        }
        parse_batch(&result)
    }

    pub async fn feedback(
        &self,
        session_id: &str,
        event: &WaveFeedback,
    ) -> Result<(), WaveApiError> {
        let body = feedback_body(event);
        let path = format!(
            "/rotor/session/{}/feedback",
            encode_path_segment(session_id)
        );
        self.post(&path, body).await?;
        Ok(())
    }

    pub async fn set_station_settings(
        &self,
        station: &str,
        mood_energy: yamuse::MoodEnergy,
        diversity: yamuse::Diversity,
        language: yamuse::StationLanguage,
        station_type: yamuse::StationType,
    ) -> Result<(), WaveApiError> {
        let station = encode_path_segment(station).replace("%3A", ":");
        let response = self
            .post(
                &format!("/rotor/station/{station}/settings3"),
                json!({
                    "moodEnergy": mood_energy.as_str(),
                    "diversity": diversity.as_str(),
                    "type": station_type.as_str(),
                    "language": language.as_str(),
                }),
            )
            .await?;
        let result = result_value(response)?;
        if result.as_str() == Some("ok")
            || result.get("status").and_then(Value::as_str) == Some("ok")
            || result.get("revision").is_some()
        {
            Ok(())
        } else {
            Err(WaveApiError::Request(
                "Яндекс не подтвердил сохранение настроек волны".into(),
            ))
        }
    }

    async fn post(&self, path: &str, body: Value) -> Result<Value, WaveApiError> {
        let mut authorization = HeaderValue::from_str(&format!("OAuth {}", self.oauth_token))
            .map_err(|_| WaveApiError::InvalidResponse("Некорректный OAuth токен"))?;
        authorization.set_sensitive(true);
        let url = format!("{}{path}", self.api_base);
        let mut response = None;
        for attempt in 0..3 {
            if attempt > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(300 * (1 << (attempt - 1))))
                    .await;
            }
            let result = self
                .http
                .post(&url)
                .header(AUTHORIZATION, authorization.clone())
                .header("X-Yandex-Music-Client", MUSIC_CLIENT)
                .header("User-Agent", WEB_USER_AGENT)
                .header("Origin", "https://music.yandex.ru")
                .header("Referer", "https://music.yandex.ru/")
                .header("Accept", "*/*")
                .header("Accept-Language", "ru")
                .header(CONTENT_TYPE, "application/json")
                .json(&body)
                .send()
                .await;
            match result {
                Ok(reply)
                    if (reply.status().is_server_error() || reply.status().as_u16() == 429)
                        && attempt < 2 =>
                {
                    continue;
                }
                Ok(reply) => {
                    response = Some(reply);
                    break;
                }
                Err(_) if attempt < 2 => continue,
                Err(_) => break,
            }
        }
        let response =
            response.ok_or_else(|| WaveApiError::Request("Ошибка запроса radio session".into()))?;
        let status = response.status();
        let value = response.json::<Value>().await.map_err(|_| {
            WaveApiError::Request("Яндекс вернул некорректный ответ radio session".into())
        })?;
        if !status.is_success() {
            if is_unknown_session(&value) {
                return Err(WaveApiError::UnknownSession);
            }
            return Err(WaveApiError::Request(format!(
                "Запрос radio session завершился с HTTP {status}"
            )));
        }
        Ok(value)
    }
}

pub struct WaveSessionController {
    api: WaveSessionApi,
    session_id: Option<String>,
    batch_id: Option<String>,
    played: PlayedTrackQueue,
    pending_feedback: Vec<Value>,
    sequence: Vec<String>,
    current_track: Option<String>,
}

impl WaveSessionController {
    pub fn new(api_base: &str, oauth_token: &str) -> Self {
        Self {
            api: WaveSessionApi::new(api_base, oauth_token),
            session_id: None,
            batch_id: None,
            played: PlayedTrackQueue::default(),
            pending_feedback: Vec::new(),
            sequence: Vec::new(),
            current_track: None,
        }
    }

    pub async fn start(&mut self) -> Result<WaveBatch, WaveApiError> {
        if self.session_id.is_some() {
            self.next().await
        } else {
            self.create().await
        }
    }

    pub async fn next(&mut self) -> Result<WaveBatch, WaveApiError> {
        let Some(session_id) = self.session_id.clone() else {
            return self.create().await;
        };
        let queue = self.radio_queue();
        match self
            .api
            .next_with_feedback(&session_id, &queue, &self.pending_feedback)
            .await
        {
            Ok(batch) => {
                self.pending_feedback.clear();
                self.batch_id = batch.batch_id.clone();
                self.remember_batch(&batch);
                Ok(batch)
            }
            Err(WaveApiError::UnknownSession) => self.create().await,
            Err(error) => Err(error),
        }
    }

    /// Start a fresh recommendation session while keeping the exclusion history.
    pub async fn shake(&mut self) -> Result<WaveBatch, WaveApiError> {
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let seed = format!("diversity:reshuffle_{millis}");
        let session = self
            .api
            .create_with_seed(&seed, &self.radio_queue())
            .await?;
        self.session_id = Some(session.id);
        self.batch_id = session.batch.batch_id.clone();
        self.pending_feedback.clear();
        self.replace_sequence(&session.batch);
        Ok(session.batch)
    }

    pub async fn feedback(&mut self, event: &WaveFeedback) -> Result<(), WaveApiError> {
        let session_id = self
            .session_id
            .as_deref()
            .ok_or(WaveApiError::InvalidResponse(
                "У «Моей волны» нет активной radio session",
            ))?;
        let mut event = event.clone();
        let batch_id = feedback_batch_id(&mut event);
        if batch_id.is_none() {
            *batch_id = self.batch_id.clone();
        }
        let body = feedback_body(&event);
        let path = format!(
            "/rotor/session/{}/feedback",
            encode_path_segment(session_id)
        );
        match self.api.post(&path, body.clone()).await {
            Ok(_) => Ok(()),
            Err(error) => {
                if self.pending_feedback.len() < 200 {
                    self.pending_feedback.push(body);
                }
                Err(error)
            }
        }
    }

    // Rotor receives the current track and the next known track, in playback order.
    fn radio_queue(&self) -> Vec<String> {
        let Some(current) = self.current_track.as_deref() else {
            return Vec::new();
        };
        let Some(index) = self.sequence.iter().position(|id| id == current) else {
            return vec![current.to_owned()];
        };
        self.sequence[index..].iter().take(2).cloned().collect()
    }

    fn remember_batch(&mut self, batch: &WaveBatch) {
        for track in &batch.tracks {
            if !self.sequence.contains(&track.id) {
                self.sequence.push(track.id.clone());
            }
        }
    }

    fn replace_sequence(&mut self, batch: &WaveBatch) {
        self.sequence = self.current_track.iter().cloned().collect();
        self.remember_batch(batch);
    }

    pub fn note_track_started(&mut self, track_id: &str) -> bool {
        self.current_track = Some(track_id.to_owned());
        if let Some(index) = self.sequence.iter().position(|id| id == track_id) {
            self.sequence.drain(..index);
        } else {
            self.sequence.clear();
            self.sequence.push(track_id.to_owned());
        }
        self.played.insert(track_id)
    }

    #[cfg(test)]
    pub fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }

    #[cfg(test)]
    pub fn played_ids(&self) -> &[String] {
        self.played.ids()
    }

    pub fn clear(&mut self) {
        self.session_id = None;
        self.batch_id = None;
        self.played.clear();
        self.pending_feedback.clear();
        self.sequence.clear();
        self.current_track = None;
    }

    #[cfg(test)]
    fn set_session_id(&mut self, id: &str) {
        self.session_id = Some(id.to_owned());
    }

    async fn create(&mut self) -> Result<WaveBatch, WaveApiError> {
        let session = self.api.create(&self.radio_queue()).await?;
        self.session_id = Some(session.id);
        self.batch_id = session.batch.batch_id.clone();
        self.pending_feedback.clear();
        self.replace_sequence(&session.batch);
        Ok(session.batch)
    }
}

fn result_value(value: Value) -> Result<Value, WaveApiError> {
    if is_unknown_session(&value) {
        return Err(WaveApiError::UnknownSession);
    }
    value
        .get("result")
        .cloned()
        .ok_or(WaveApiError::InvalidResponse(
            "Ответ Яндекса не содержит result radio session",
        ))
}

fn is_unknown_session(value: &Value) -> bool {
    value
        .pointer("/result/unknownSession")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || value
            .pointer("/error/name")
            .and_then(Value::as_str)
            .is_some_and(|name| name.to_ascii_lowercase().contains("unknown_session"))
}

fn parse_batch(result: &Value) -> Result<WaveBatch, WaveApiError> {
    let batch_id = result
        .get("batchId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .ok_or(WaveApiError::InvalidResponse(
            "Ответ radio session не содержит ID партии",
        ))?;
    let sequence = result
        .get("sequence")
        .and_then(Value::as_array)
        .filter(|sequence| !sequence.is_empty())
        .ok_or(WaveApiError::InvalidResponse(
            "Ответ radio session не содержит треки",
        ))?;
    let sequence: Vec<yamuse::models::Sequence> = serde_json::from_value(json!(sequence))
        .map_err(|_| WaveApiError::InvalidResponse("Не удалось разобрать треки radio session"))?;
    let mut tracks = Vec::with_capacity(sequence.len());
    for item in sequence {
        let Some(api_track) = item.track else {
            continue;
        };
        let mut track = yandex_track_from_api(&api_track)
            .map_err(|_| WaveApiError::InvalidResponse("В radio session пришёл трек без ID"))?;
        if !track.id.contains(':')
            && let Some(album_id) = api_track.albums.first().and_then(|album| album.id.as_ref())
        {
            track.id = format!("{}:{album_id}", track.id);
        }
        track.liked = item.liked;
        track.radio_batch_id = Some(batch_id.clone());
        tracks.push(track);
    }
    if tracks.is_empty() {
        return Err(WaveApiError::InvalidResponse(
            "Партия radio session не содержит доступных треков",
        ));
    }
    Ok(WaveBatch {
        tracks,
        batch_id: Some(batch_id),
    })
}

fn feedback_body(event: &WaveFeedback) -> Value {
    let (event_type, track_id, seconds, batch_id) = feedback_parts(event);
    let mut payload = json!({"type": event_type, "timestamp": iso_timestamp_now()});
    if let Some(track_id) = track_id {
        payload["trackId"] = json!(track_id);
    }
    if let Some(seconds) = seconds {
        payload["totalPlayedSeconds"] = json!(seconds.max(0.0));
    }
    let mut body = json!({"event": payload, "from": WEB_WAVE_FROM});
    if let Some(batch_id) = batch_id {
        body["batchId"] = json!(batch_id);
    }
    body
}

fn feedback_parts(event: &WaveFeedback) -> (&'static str, Option<&str>, Option<f64>, Option<&str>) {
    match event {
        WaveFeedback::RadioStarted { batch_id } => {
            ("radioStarted", None, None, batch_id.as_deref())
        }
        WaveFeedback::TrackStarted { track_id, batch_id } => {
            ("trackStarted", Some(track_id), None, batch_id.as_deref())
        }
        WaveFeedback::TrackFinished {
            track_id,
            seconds,
            batch_id,
        } => (
            "trackFinished",
            Some(track_id),
            Some(*seconds),
            batch_id.as_deref(),
        ),
        WaveFeedback::Skip {
            track_id,
            seconds,
            batch_id,
        } => ("skip", Some(track_id), Some(*seconds), batch_id.as_deref()),
        WaveFeedback::Like { track_id, batch_id } => {
            ("like", Some(track_id), None, batch_id.as_deref())
        }
        WaveFeedback::Unlike { track_id, batch_id } => {
            ("unlike", Some(track_id), None, batch_id.as_deref())
        }
        WaveFeedback::Dislike {
            track_id,
            seconds,
            batch_id,
        } => (
            "dislike",
            Some(track_id),
            Some(*seconds),
            batch_id.as_deref(),
        ),
    }
}

fn feedback_batch_id(event: &mut WaveFeedback) -> &mut Option<String> {
    match event {
        WaveFeedback::RadioStarted { batch_id }
        | WaveFeedback::TrackStarted { batch_id, .. }
        | WaveFeedback::TrackFinished { batch_id, .. }
        | WaveFeedback::Skip { batch_id, .. }
        | WaveFeedback::Like { batch_id, .. }
        | WaveFeedback::Unlike { batch_id, .. }
        | WaveFeedback::Dislike { batch_id, .. } => batch_id,
    }
}

fn encode_path_segment(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
}

fn iso_timestamp_now() -> String {
    let duration = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let total_seconds = duration.as_secs();
    let days = (total_seconds / 86_400) as i64;
    let day_seconds = total_seconds % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        day_seconds / 3_600,
        (day_seconds % 3_600) / 60,
        day_seconds % 60
    )
}

fn civil_from_days(days_since_epoch: i64) -> (i64, i64, i64) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::{PlayedTrackQueue, WaveFeedback, WaveSessionApi, WaveSessionController};
    use serde_json::{Value, json};
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::mpsc::{self, Receiver};
    use std::thread;

    struct CapturedRequest {
        line: String,
        headers: String,
        body: Value,
    }

    fn mock_server(response: Value) -> (String, Receiver<CapturedRequest>) {
        mock_server_many(vec![response])
    }

    fn mock_server_many(responses: Vec<Value>) -> (String, Receiver<CapturedRequest>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            for response in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let request = read_request(&mut stream);
                tx.send(request).unwrap();
                let body = response.to_string();
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                    body.len(),
                    body
                )
                .unwrap();
            }
        });
        (format!("http://{address}"), rx)
    }

    fn read_request(stream: &mut TcpStream) -> CapturedRequest {
        let mut bytes = Vec::new();
        let mut chunk = [0; 4096];
        let (header_end, content_length) = loop {
            let count = stream.read(&mut chunk).unwrap();
            assert_ne!(count, 0, "client closed before sending request");
            bytes.extend_from_slice(&chunk[..count]);
            if let Some(header_end) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&bytes[..header_end]).to_ascii_lowercase();
                let content_length = headers
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length: "))
                    .and_then(|length| length.parse::<usize>().ok())
                    .unwrap_or(0);
                if bytes.len() >= header_end + 4 + content_length {
                    break (header_end, content_length);
                }
            }
        };
        let headers = String::from_utf8_lossy(&bytes[..header_end]).to_string();
        let body_start = header_end + 4;
        let line = headers.lines().next().unwrap_or_default().to_owned();
        let body = serde_json::from_slice(&bytes[body_start..body_start + content_length]).unwrap();
        CapturedRequest {
            line,
            headers,
            body,
        }
    }

    fn run<F: std::future::Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(future)
    }

    fn session_response() -> Value {
        json!({
            "result": {
                "radioSessionId": "session-a",
                "batchId": "batch-a",
                "sequence": [{
                    "type": "track",
                    "track": {
                        "id": 42,
                        "title": "track",
                        "available": true,
                        "durationMs": 180000,
                        "artists": [{"name": "artist"}],
                        "albums": [{"id": 9, "title": "album"}]
                    }
                }]
            }
        })
    }

    #[test]
    fn create_sends_wave_seed_and_queue() {
        let (base, captured) = mock_server(session_response());
        let session =
            run(WaveSessionApi::new(&base, "secret-token").create(&["41:7".to_owned()])).unwrap();
        let request = captured.recv().unwrap();

        assert!(request.line.starts_with("POST /rotor/session/new "));
        assert!(
            request
                .headers
                .to_ascii_lowercase()
                .contains("authorization: oauth secret-token")
        );
        assert!(
            request
                .headers
                .to_ascii_lowercase()
                .contains("x-yandex-music-client: yandexmusicwebnext/1.0.0")
        );
        let headers = request.headers.to_ascii_lowercase();
        assert!(headers.contains("origin: https://music.yandex.ru"));
        assert!(headers.contains("referer: https://music.yandex.ru/"));
        assert!(headers.contains("firefox/162.0"));
        assert_eq!(request.body["seeds"], json!(["user:onyourwave"]));
        assert_eq!(request.body["includeTracksInResponse"], true);
        assert_eq!(request.body["includeWaveModel"], true);
        assert_eq!(request.body["interactive"], true);
        assert_eq!(request.body["queue"], json!(["41:7"]));
        assert_eq!(session.id, "session-a");
        assert_eq!(session.batch.batch_id.as_deref(), Some("batch-a"));
    }

    #[test]
    fn next_sends_session_id_and_played_queue() {
        let (base, captured) = mock_server(session_response());
        let batch = run(WaveSessionApi::new(&base, "token")
            .next("session-a", &["41:7".to_owned(), "42:9".to_owned()]))
        .unwrap();
        let request = captured.recv().unwrap();

        assert!(
            request
                .line
                .starts_with("POST /rotor/session/session-a/tracks ")
        );
        assert_eq!(request.body["queue"], json!(["41:7", "42:9"]));
        assert_eq!(batch.batch_id.as_deref(), Some("batch-a"));
    }

    #[test]
    fn session_response_parses_batch_and_compound_track_ids() {
        let (base, _captured) = mock_server(session_response());
        let session = run(WaveSessionApi::new(&base, "token").create(&[])).unwrap();

        assert_eq!(session.id, "session-a");
        assert_eq!(session.batch.tracks[0].id, "42:9");
        assert_eq!(
            session.batch.tracks[0].radio_batch_id.as_deref(),
            Some("batch-a")
        );
    }

    #[test]
    fn feedback_uses_session_event_shape() {
        let (base, captured) = mock_server(json!({"result": {"status": "ok"}}));
        let feedback = WaveFeedback::TrackStarted {
            track_id: "42:9".into(),
            batch_id: Some("batch-a".into()),
        };
        run(WaveSessionApi::new(&base, "token").feedback("session-a", &feedback)).unwrap();
        let request = captured.recv().unwrap();

        assert!(
            request
                .line
                .starts_with("POST /rotor/session/session-a/feedback ")
        );
        assert_eq!(request.body["event"]["type"], "trackStarted");
        assert_eq!(
            request.body["from"],
            "web-wave_landing_screen-radio-wheel-default"
        );
        assert_eq!(request.body["event"]["trackId"], "42:9");
        assert!(
            request.body["event"]["timestamp"]
                .as_str()
                .unwrap()
                .ends_with('Z')
        );
        assert_eq!(request.body["batchId"], "batch-a");
    }

    #[test]
    fn station_settings_are_saved_as_json() {
        let (base, captured) = mock_server(json!({"result": "ok"}));
        run(WaveSessionApi::new(&base, "token").set_station_settings(
            "user:onyourwave",
            yamuse::MoodEnergy::Calm,
            yamuse::Diversity::Discover,
            yamuse::StationLanguage::Russian,
            yamuse::StationType::Rotor,
        ))
        .unwrap();
        let request = captured.recv().unwrap();

        assert!(
            request
                .line
                .starts_with("POST /rotor/station/user:onyourwave/settings3 ")
        );
        assert!(
            request
                .headers
                .to_ascii_lowercase()
                .contains("content-type: application/json")
        );
        assert_eq!(
            request.body,
            json!({
                "moodEnergy": "calm",
                "diversity": "discover",
                "type": "rotor",
                "language": "russian"
            })
        );
    }

    #[test]
    fn missing_session_id_is_rejected() {
        let (base, _) = mock_server(json!({"result": {"batchId": "batch-a", "sequence": []}}));
        let result = run(WaveSessionApi::new(&base, "token").create(&[]));

        assert!(result.is_err());
    }

    #[test]
    fn missing_batch_id_is_rejected() {
        let (base, _) = mock_server(json!({"result": {
            "radioSessionId": "session-a",
            "sequence": [{"type": "track", "track": {
                "id": 42,
                "title": "track",
                "artists": [{"name": "artist"}],
                "albums": [{"id": 9, "title": "album"}]
            }}]
        }}));

        assert!(run(WaveSessionApi::new(&base, "token").create(&[])).is_err());
    }

    #[test]
    fn empty_sequence_is_rejected() {
        let (base, _) = mock_server(json!({"result": {
            "radioSessionId": "session-a",
            "batchId": "batch-a",
            "sequence": []
        }}));

        assert!(run(WaveSessionApi::new(&base, "token").create(&[])).is_err());
    }

    #[test]
    fn played_queue_dedupes_ids_without_truncating_session() {
        let mut queue = PlayedTrackQueue::default();
        assert!(queue.insert("42:9"));
        assert!(!queue.insert("42:9"));
        for id in 0..400 {
            assert!(queue.insert(&id.to_string()));
        }

        assert_eq!(queue.ids().len(), 401);
        assert_eq!(queue.ids().first().map(String::as_str), Some("42:9"));
    }

    #[test]
    fn unknown_session_restarts_with_played_queue() {
        let (base, captured) = mock_server_many(vec![
            json!({"result": {"unknownSession": true}}),
            session_response(),
        ]);
        let mut controller = WaveSessionController::new(&base, "token");
        controller.set_session_id("expired-session");
        controller.note_track_started("42:9");

        run(controller.next()).unwrap();

        let requests = captured.iter().collect::<Vec<_>>();
        assert!(
            requests[0]
                .line
                .starts_with("POST /rotor/session/expired-session/tracks ")
        );
        assert_eq!(requests[0].body["queue"], json!(["42:9"]));
        assert!(requests[1].line.starts_with("POST /rotor/session/new "));
        assert_eq!(requests[1].body["queue"], json!(["42:9"]));
    }

    #[test]
    fn start_wave_reuses_retained_session() {
        let (base, captured) = mock_server_many(vec![session_response(), session_response()]);
        let mut controller = WaveSessionController::new(&base, "token");

        run(controller.start()).unwrap();
        controller.note_track_started("42:9");
        run(controller.start()).unwrap();

        let requests = captured.iter().collect::<Vec<_>>();
        assert!(requests[0].line.starts_with("POST /rotor/session/new "));
        assert!(
            requests[1]
                .line
                .starts_with("POST /rotor/session/session-a/tracks ")
        );
        assert_eq!(requests[1].body["queue"], json!(["42:9"]));
    }

    #[test]
    fn queue_contains_current_and_next_in_playback_order() {
        let mut controller = WaveSessionController::new("http://127.0.0.1:1", "token");
        controller.sequence = vec!["a".into(), "b".into(), "c".into()];
        assert!(controller.radio_queue().is_empty());
        controller.note_track_started("a");
        assert_eq!(controller.radio_queue(), ["a", "b"]);
        controller.note_track_started("b");
        assert_eq!(controller.radio_queue(), ["b", "c"]);
        controller.note_track_started("c");
        assert_eq!(controller.radio_queue(), ["c"]);
    }

    #[test]
    fn shake_uses_reshuffle_seed_and_keeps_history() {
        let (base, captured) = mock_server(session_response());
        let mut controller = WaveSessionController::new(&base, "token");
        controller.note_track_started("42:9");
        run(controller.shake()).unwrap();
        let request = captured.recv().unwrap();
        assert!(
            request.body["seeds"][0]
                .as_str()
                .unwrap()
                .starts_with("diversity:reshuffle_")
        );
        assert_eq!(request.body["queue"], json!(["42:9"]));
        assert_eq!(request.body["interactive"], true);
    }

    #[test]
    fn next_retries_pending_feedback() {
        let (base, captured) = mock_server(session_response());
        let mut controller = WaveSessionController::new(&base, "token");
        controller.set_session_id("session-a");
        let body = super::feedback_body(&WaveFeedback::Skip {
            track_id: "42:9".into(),
            seconds: 5.4,
            batch_id: Some("batch-a".into()),
        });
        controller.pending_feedback.push(body.clone());
        run(controller.next()).unwrap();
        let request = captured.recv().unwrap();
        assert_eq!(request.body["feedbacks"], json!([body]));
        assert!(controller.pending_feedback.is_empty());
    }

    #[test]
    fn track_started_is_added_once_to_queue() {
        let mut controller = WaveSessionController::new("http://127.0.0.1:1", "token");
        controller.note_track_started("42:9");
        controller.note_track_started("42:9");

        assert_eq!(controller.played_ids(), ["42:9"]);
    }

    #[test]
    fn logout_clears_worker_session_state() {
        let (base, _captured) = mock_server(session_response());
        let mut controller = WaveSessionController::new(&base, "token");
        run(controller.start()).unwrap();
        controller.note_track_started("42:9");

        controller.clear();

        assert_eq!(controller.session_id(), None);
        assert!(controller.played_ids().is_empty());
    }
}
