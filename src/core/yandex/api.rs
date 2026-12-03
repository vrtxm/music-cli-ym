use super::model::YandexTrack;
use yamuse::Client;

pub struct YandexStream {
    pub track: YandexTrack,
    pub url: String,
    pub codec: String,
    pub bitrate_kbps: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum YandexQuality {
    DataSaver,
    #[default]
    High,
}

pub fn select_playable_lossy_variant(
    variants: &[yamuse::models::DownloadInfo],
    quality: YandexQuality,
) -> Option<&yamuse::models::DownloadInfo> {
    variants
        .iter()
        .filter(|variant| variant.preview == Some(false))
        .filter(|variant| {
            matches!(
                variant
                    .codec
                    .as_deref()
                    .map(str::to_ascii_lowercase)
                    .as_deref(),
                Some("mp3" | "aac")
            )
        })
        .reduce(|best, candidate| match quality {
            YandexQuality::High
                if candidate.bitrate_in_kbps.unwrap_or_default()
                    > best.bitrate_in_kbps.unwrap_or_default() =>
            {
                candidate
            }
            YandexQuality::DataSaver
                if candidate.bitrate_in_kbps.unwrap_or_default()
                    < best.bitrate_in_kbps.unwrap_or_default() =>
            {
                candidate
            }
            _ => best,
        })
}

pub async fn resolve_playable_track(
    client: &Client,
    track: YandexTrack,
    quality: YandexQuality,
) -> Result<YandexStream, String> {
    if !track.available {
        return Err("Этот трек недоступен для текущего аккаунта".into());
    }
    let variants = client
        .track_download_info(&track.id)
        .await
        .map_err(|_| "Не удалось получить доступные качества трека".to_owned())?;
    let variant = select_playable_lossy_variant(&variants, quality).ok_or_else(|| {
        "Сервис не вернул доступный незашифрованный аудиопоток для аккаунта".to_owned()
    })?;
    let url = variant
        .direct_link(client.transport())
        .await
        .map_err(|_| "Не удалось обновить ссылку на аудио".to_owned())?;
    let codec = variant.codec.clone().unwrap_or_else(|| "mp3".into());
    Ok(YandexStream {
        track,
        url,
        codec,
        bitrate_kbps: variant
            .bitrate_in_kbps
            .and_then(|rate| u32::try_from(rate).ok()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_selection_never_uses_previews_or_encrypted_lossless_variants() {
        let variants: Vec<yamuse::models::DownloadInfo> = serde_json::from_str(
            r#"[
                {"codec":"mp3","bitrateInKbps":192,"preview":false},
                {"codec":"mp3","bitrateInKbps":320,"preview":true},
                {"codec":"flac","bitrateInKbps":1000,"preview":false},
                {"codec":"aac","bitrateInKbps":256,"preview":false}
            ]"#,
        )
        .unwrap();

        let selected = select_playable_lossy_variant(&variants, YandexQuality::High).unwrap();
        assert_eq!(selected.codec.as_deref(), Some("aac"));
        assert_eq!(selected.bitrate_in_kbps, Some(256));

        let previews = vec![variants[1].clone()];
        assert!(select_playable_lossy_variant(&previews, YandexQuality::High).is_none());
    }
}
