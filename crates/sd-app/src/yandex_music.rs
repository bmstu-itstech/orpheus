//! Resolve a user-dropped track using the account's download-info response.
//! Only the fixed API origin receives the OAuth credential; CDN requests are anonymous.
use reqwest::{Url, blocking::Client};
use serde_json::Value;
use std::{
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};

pub(crate) fn track_id(link: &str) -> Option<String> {
    let url = Url::parse(link.trim()).ok()?;
    if url.scheme() != "https"
        || !matches!(
            url.host_str()?,
            "music.yandex.ru" | "music.yandex.com" | "music.yandex.kz" | "music.yandex.by"
        )
    {
        return None;
    }
    let parts: Vec<_> = url.path().trim_matches('/').split('/').collect();
    let id = match parts.as_slice() {
        ["track", id] | ["album", _, "track", id] => *id,
        _ => return None,
    };
    (!id.is_empty() && id.len() <= 20 && id.bytes().all(|c| c.is_ascii_digit()))
        .then(|| id.to_owned())
}
fn cdn(raw: &str) -> Result<Url, String> {
    let u = Url::parse(raw).map_err(|_| "Некорректная ссылка CDN")?;
    if u.scheme() != "https"
        || !u.username().is_empty()
        || u.password().is_some()
        || u.port().is_some()
        || !u.host_str().is_some_and(|h| {
            [".yandex.net", ".yandex.ru", ".yandex.com", ".yandex.cloud"]
                .iter()
                .any(|d| h.ends_with(d))
        })
    {
        return Err("Неизвестный адрес CDN Яндекс Музыки".into());
    }
    Ok(u)
}
pub(crate) struct Track {
    pub path: PathBuf,
    pub id: String,
    pub title: String,
    pub artist: String,
}
/// Browse metadata only. Audio is resolved separately, on play or explicit drop.
pub(crate) fn catalog(
    kind: &str,
    query: &str,
    page: usize,
    token: &str,
) -> Result<Vec<Value>, String> {
    let path = match kind {
        "search" => "search",
        "wave" => "rotor/station/user:onyourwave/tracks",
        "chart" => "landing3/chart/russia",
        "likes" => "account/status",
        _ => return Err("Неизвестный раздел".into()),
    };
    let client = Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "HTTPS недоступен")?;
    let mut url = Url::parse(&format!("https://api.music.yandex.net/{path}"))
        .map_err(|_| "Некорректный адрес каталога")?;
    if kind == "search" {
        url.query_pairs_mut().extend_pairs([
            ("text", query),
            ("type", "track"),
            ("page", &page.to_string()),
        ]);
    }
    if kind == "wave" && !query.is_empty() {
        url.query_pairs_mut().append_pair("queue", query);
    }
    let mut req = client.get(url);
    if !token.is_empty() {
        req = req.header("Authorization", format!("OAuth {token}"))
    }
    let r = req
        .send()
        .map_err(|_| "Не удалось подключиться к Яндекс Музыке")?;
    if !r.status().is_success() {
        return Err(format!(
            "Яндекс Музыка: HTTP {}. Проверьте доступ аккаунта и OAuth-токен.",
            r.status()
        ));
    }
    let mut v: Value = serde_json::from_reader(r.take(4 * 1024 * 1024))
        .map_err(|_| "Некорректный ответ каталога")?;
    if kind == "likes" {
        let account = &v["result"]["account"]["uid"];
        let uid = account
            .as_u64()
            .or_else(|| account.as_str()?.parse().ok())
            .ok_or("Для избранного нужен OAuth-токен Яндекс Музыки")?;
        let read = |req: reqwest::blocking::RequestBuilder| -> Result<Value, String> {
            let r = req
                .header("Authorization", format!("OAuth {token}"))
                .send()
                .map_err(|_| "Нет соединения с Яндекс Музыкой")?;
            if !r.status().is_success() {
                return Err(format!("Яндекс Музыка: HTTP {}", r.status()));
            }
            serde_json::from_reader(r.take(8 * 1024 * 1024))
                .map_err(|_| "Некорректный ответ Яндекс Музыки".into())
        };
        let likes = read(client.get(format!(
            "https://api.music.yandex.net/users/{uid}/likes/tracks"
        )))?;
        let ids = likes["result"]["library"]["tracks"]
            .as_array()
            .ok_or("Не удалось прочитать избранное")?
            .iter()
            .skip(page.saturating_mul(50))
            .take(50)
            .filter_map(|t| {
                t["id"]
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| t["id"].as_u64().map(|n| n.to_string()))
            })
            .collect::<Vec<_>>();
        if ids.is_empty() {
            return Ok(vec![]);
        }
        let body = reqwest::Url::parse_with_params(
            "https://api.music.yandex.net/tracks",
            [("track-ids", ids.join(","))],
        )
        .map_err(|_| "Некорректный список треков")?;
        v = read(
            client
                .post("https://api.music.yandex.net/tracks")
                .header("Content-Type", "application/x-www-form-urlencoded")
                .body(body.query().unwrap_or("").to_owned()),
        )?;
    }
    let rows = match kind {
        "search" => &v["result"]["tracks"]["results"],
        "chart" => &v["result"]["chart"]["tracks"],
        "likes" => &v["result"],
        _ => &v["result"]["sequence"],
    };
    if v.get("error").is_some() {
        return Err("API Яндекс Музыки отклонил запрос".into());
    }
    Ok(rows.as_array().into_iter().flatten().skip(if kind=="chart"{page.saturating_mul(50)}else{0}).take(if kind=="chart"{50}else{usize::MAX}).filter_map(|row|{
        let t=row.get("track").unwrap_or(row);
        let id=t["id"].as_str().map(str::to_owned).or_else(||t["id"].as_u64().map(|n|n.to_string()))?;
        if id.is_empty() || !id.bytes().all(|b|b.is_ascii_digit()){return None}
        Some(serde_json::json!({"id":id,"title":t["title"].as_str()?,"artist":t["artists"].as_array().into_iter().flatten().filter_map(|a|a["name"].as_str()).collect::<Vec<_>>().join(", ")}))
    }).collect())
}
pub(crate) fn fetch(
    root: &Path,
    link: &str,
    token: &str,
    progress: impl Fn(&str, u64, Option<u64>),
) -> Result<Track, String> {
    let id = track_id(link).ok_or("Нужна ссылка Яндекс Музыки на отдельный трек")?;
    let client = Client::builder()
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(90))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "Не удалось создать HTTPS-клиент")?;
    let api = |suffix: &str| -> Result<Value, String> {
        let mut req = client.get(format!("https://api.music.yandex.net/tracks/{id}{suffix}"));
        if !token.is_empty() {
            req = req.header("Authorization", format!("OAuth {token}"))
        }
        let response = req
            .send()
            .map_err(|_| "Нет соединения с API Яндекс Музыки")?;
        if !response.status().is_success() {
            return Err(format!("Яндекс Музыка: HTTP {}", response.status()));
        }
        let v: Value = serde_json::from_reader(response.take(1024 * 1024))
            .map_err(|_| "Некорректный ответ API Яндекс Музыки")?;
        Ok(v["result"].clone())
    };
    let dir = root.join("media").join("Яндекс Музыка");
    let path = dir.join(format!("{id}.mp3"));
    let meta = api("")?;
    let title = meta[0]["title"].as_str().unwrap_or(&id).to_owned();
    let artist = meta[0]["artists"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| a["name"].as_str())
        .collect::<Vec<_>>()
        .join(", ");
    if !path.is_file() {
        let info = api("/download-info")?;
        let entry=info.as_array().into_iter().flatten().filter(|v|v["codec"]=="mp3" && v["preview"]==false)
            .max_by_key(|v|v["bitrateInKbps"].as_u64().unwrap_or_default()).ok_or("Яндекс не предоставил полный MP3. Укажите OAuth-токен аккаунта с доступом к Яндекс Музыке под панелью файлов.")?;
        let mut url = cdn(entry["downloadInfoUrl"]
            .as_str()
            .ok_or("Нет ссылки на аудио")?)?;
        if entry["direct"] != true {
            url.query_pairs_mut().append_pair("format", "json");
            let r = client
                .get(url)
                .send()
                .and_then(|r| r.error_for_status())
                .map_err(|_| "Не удалось получить ссылку CDN")?;
            let v: Value =
                serde_json::from_reader(r.take(65536)).map_err(|_| "Некорректные данные CDN")?;
            let field = |k: &str| v[k].as_str().ok_or("Неполный ответ CDN");
            let p = field("path")?
                .strip_prefix('/')
                .ok_or("Некорректный путь CDN")?;
            let digest = md5::compute(format!("XGRlBW9FXlekgbPrRHuSiA{p}{}", field("s")?));
            url = cdn(&format!(
                "https://{}/get-mp3/{digest:x}/{}/{p}",
                field("host")?,
                field("ts")?
            ))?;
        }
        let media = Client::builder()
            .timeout(Duration::from_secs(120))
            .connect_timeout(Duration::from_secs(8))
            .redirect(reqwest::redirect::Policy::custom(|a| {
                if a.previous().len() < 5 && cdn(a.url().as_str()).is_ok() {
                    a.follow()
                } else {
                    a.stop()
                }
            }))
            .build()
            .map_err(|_| "Не удалось создать клиент CDN")?;
        let r = media
            .get(url)
            .send()
            .map_err(|_| "Не удалось скачать трек")?;
        if !r.status().is_success() {
            return Err(format!("Загрузка трека: HTTP {}", r.status()));
        }
        const LIMIT: u64 = 256 * 1024 * 1024;
        if r.content_length().is_some_and(|n| n > LIMIT) {
            return Err("Трек больше 256 МБ".into());
        }
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let mut tmp = tempfile::Builder::new()
            .suffix(".mp3")
            .tempfile_in(&dir)
            .map_err(|e| e.to_string())?;
        let total = r.content_length();
        let mut r = r.take(LIMIT + 1);
        let mut chunk = [0; 65536];
        let mut n = 0;
        progress(&title, n, total);
        loop {
            let len = r
                .read(&mut chunk)
                .map_err(|_| "Загрузка трека прервалась")?;
            if len == 0 {
                break;
            }
            std::io::Write::write_all(&mut tmp, &chunk[..len]).map_err(|e| e.to_string())?;
            n += len as u64;
            progress(&title, n, total);
        }
        if total.is_some_and(|t| t != n) {
            return Err("Неполная загрузка трека".into());
        }
        if n == 0 || n > LIMIT {
            return Err("Неверный размер трека".into());
        }
        if crate::ui_services::probe_file(tmp.path(), sd_model::entities::AssetKind::Audio)?
            .duration_us
            .is_none()
        {
            return Err("CDN не вернул аудиофайл".into());
        }
        if let Err(e) = tmp.persist_noclobber(&path)
            && e.error.kind() != std::io::ErrorKind::AlreadyExists
        {
            return Err(e.error.to_string());
        }
    }
    Ok(Track {
        path,
        id,
        title,
        artist,
    })
}
