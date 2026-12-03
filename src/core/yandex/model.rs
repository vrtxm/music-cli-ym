use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct YandexTrack {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: Option<u64>,
    pub cover_url: Option<String>,
    pub liked: Option<bool>,
    pub available: bool,
    pub radio_batch_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct YandexCollection {
    pub kind: YandexCollectionKind,
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub cover_url: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum YandexCollectionKind {
    Album,
    Artist,
    Playlist,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum YandexItem {
    Track(YandexTrack),
    Collection(YandexCollection),
}

#[derive(Clone, Debug, Default)]
pub struct YandexPage {
    pub title: String,
    pub items: Vec<YandexItem>,
    pub has_more: bool,
}

pub fn yandex_track_from_api(track: &yamuse::models::Track) -> Result<YandexTrack, &'static str> {
    let id = track
        .id
        .as_ref()
        .map(ToString::to_string)
        .filter(|id| !id.is_empty())
        .ok_or("У трека Яндекс Музыки отсутствует ID")?;
    let artists = track
        .artists
        .iter()
        .filter_map(|artist| artist.name.as_deref())
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .collect::<Vec<_>>();
    let album = track.albums.first();
    let cover = track
        .cover_uri
        .as_deref()
        .or_else(|| album.and_then(|album| album.cover_uri.as_deref()))
        .and_then(cover_url);

    Ok(YandexTrack {
        id,
        title: track
            .title
            .as_deref()
            .filter(|title| !title.trim().is_empty())
            .unwrap_or("Без названия")
            .to_owned(),
        artist: if artists.is_empty() {
            "Неизвестный исполнитель".into()
        } else {
            artists.join(", ")
        },
        album: album
            .and_then(|album| album.title.as_deref())
            .unwrap_or_default()
            .to_owned(),
        duration_ms: track
            .duration_ms
            .and_then(|duration| u64::try_from(duration).ok()),
        cover_url: cover,
        liked: None,
        available: track.available.unwrap_or(false),
        radio_batch_id: None,
    })
}

fn cover_url(uri: &str) -> Option<String> {
    let uri = uri.trim();
    if uri.is_empty() {
        return None;
    }
    let uri = uri.replace("%%", "400x400");
    Some(
        if uri.starts_with("https://") || uri.starts_with("http://") {
            uri
        } else {
            format!("https://{}", uri.trim_start_matches('/'))
        },
    )
}

pub fn yandex_items_from_search(search: &yamuse::models::Search) -> Vec<YandexItem> {
    let mut items = Vec::new();
    if let Some(tracks) = &search.tracks {
        items.extend(
            tracks
                .results
                .iter()
                .filter_map(|track| yandex_track_from_api(track).ok().map(YandexItem::Track)),
        );
    }
    if let Some(albums) = &search.albums {
        items.extend(albums.results.iter().filter_map(|album| {
            album.id.map(|id| {
                YandexItem::Collection(YandexCollection {
                    kind: YandexCollectionKind::Album,
                    id: id.to_string(),
                    title: album.title.clone().unwrap_or_else(|| "Без названия".into()),
                    subtitle: album.artists_name(),
                    cover_url: album.cover_url("400x400"),
                })
            })
        }));
    }
    if let Some(artists) = &search.artists {
        items.extend(artists.results.iter().filter_map(|artist| {
            artist.id.as_ref().map(|id| {
                YandexItem::Collection(YandexCollection {
                    kind: YandexCollectionKind::Artist,
                    id: id.to_string(),
                    title: artist.name.clone().unwrap_or_else(|| "Без названия".into()),
                    subtitle: "Исполнитель".into(),
                    cover_url: artist
                        .cover
                        .as_ref()
                        .and_then(|cover| cover.uri.as_deref())
                        .and_then(cover_url),
                })
            })
        }));
    }
    if let Some(playlists) = &search.playlists {
        items.extend(playlists.results.iter().filter_map(|playlist| {
            let id = playlist
                .uid
                .zip(playlist.kind)
                .map(|(uid, kind)| format!("{uid}:{kind}"))?;
            Some(YandexItem::Collection(YandexCollection {
                kind: YandexCollectionKind::Playlist,
                id,
                title: playlist
                    .title
                    .clone()
                    .unwrap_or_else(|| "Без названия".into()),
                subtitle: playlist
                    .owner
                    .as_ref()
                    .and_then(|owner| owner.name.clone())
                    .unwrap_or_default(),
                cover_url: playlist
                    .cover
                    .as_ref()
                    .and_then(|cover| cover.uri.as_deref())
                    .and_then(cover_url),
            }))
        }));
    }
    items
}

impl fmt::Display for YandexTrack {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} — {}", self.artist, self.title)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_api_track_fields_and_cover_template() {
        let track: yamuse::models::Track = serde_json::from_str(
            r#"{
                "id":"42:900",
                "title":"Blue Monday",
                "available":true,
                "durationMs":455000,
                "artists":[{"id":7,"name":"New Order"}],
                "albums":[{"id":900,"title":"Power, Corruption & Lies","coverUri":"avatars.yandex.net/get-music-content/ab/%%"}]
            }"#,
        )
        .unwrap();

        let mapped = yandex_track_from_api(&track).unwrap();

        assert_eq!(mapped.id, "42:900");
        assert_eq!(mapped.title, "Blue Monday");
        assert_eq!(mapped.artist, "New Order");
        assert_eq!(mapped.album, "Power, Corruption & Lies");
        assert_eq!(mapped.duration_ms, Some(455_000));
        assert!(mapped.available);
        assert_eq!(
            mapped.cover_url.as_deref(),
            Some("https://avatars.yandex.net/get-music-content/ab/400x400")
        );
    }

    #[test]
    fn keeps_compound_track_id_and_handles_missing_optional_metadata() {
        let track: yamuse::models::Track = serde_json::from_str(r#"{"id":"42:900"}"#).unwrap();
        let mapped = yandex_track_from_api(&track).unwrap();

        assert_eq!(mapped.id, "42:900");
        assert_eq!(mapped.title, "Без названия");
        assert_eq!(mapped.artist, "Неизвестный исполнитель");
        assert_eq!(mapped.album, "");
        assert_eq!(mapped.duration_ms, None);
        assert_eq!(mapped.cover_url, None);
    }

    #[test]
    fn rejects_api_track_without_stable_id() {
        let track = yamuse::models::Track::default();
        assert_eq!(
            yandex_track_from_api(&track).unwrap_err(),
            "У трека Яндекс Музыки отсутствует ID"
        );
    }

    #[test]
    fn maps_track_album_artist_and_playlist_search_results() {
        let search: yamuse::models::Search = serde_json::from_str(
            r#"{
                "tracks":{"results":[{"id":"42:9","title":"Track","artists":[{"name":"Artist"}]}]},
                "albums":{"results":[{"id":9,"title":"Album","coverUri":"img/album/%%","artists":[{"name":"Artist"}]}]},
                "artists":{"results":[{"id":7,"name":"Artist","cover":{"uri":"img/artist/%%"}}]},
                "playlists":{"results":[{"uid":5,"kind":2,"title":"Playlist","cover":{"uri":"img/playlist/%%"}}]}
            }"#,
        )
        .unwrap();

        let items = yandex_items_from_search(&search);

        assert_eq!(items.len(), 4);
        assert!(matches!(&items[0], YandexItem::Track(track) if track.id == "42:9"));
        assert!(
            matches!(&items[1], YandexItem::Collection(item) if item.kind == YandexCollectionKind::Album && item.id == "9" && item.title == "Album")
        );
        assert!(
            matches!(&items[2], YandexItem::Collection(item) if item.kind == YandexCollectionKind::Artist && item.id == "7" && item.cover_url.as_deref() == Some("https://img/artist/400x400"))
        );
        assert!(
            matches!(&items[3], YandexItem::Collection(item) if item.kind == YandexCollectionKind::Playlist && item.id == "5:2")
        );
    }
}
