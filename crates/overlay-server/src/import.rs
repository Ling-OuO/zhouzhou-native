use std::time::Duration;

use regex::Regex;
use serde_json::Value;

#[derive(Clone, Debug)]
pub struct ImportedPlaylist {
    pub provider: &'static str,
    pub name: String,
    pub songs: Vec<(String, String)>,
}

fn first_capture(text: &str, patterns: &[&str]) -> Option<String> {
    patterns.iter().find_map(|pattern| {
        Regex::new(pattern)
            .ok()?
            .captures(text)
            .and_then(|captures| captures.get(1))
            .map(|value| value.as_str().to_string())
    })
}

fn string_field(value: &Value, key: &str) -> String {
    value
        .get(key)
        .map(|value| match value {
            Value::String(text) => text.clone(),
            Value::Null => String::new(),
            other => other.to_string(),
        })
        .unwrap_or_default()
}

pub async fn import_playlist(url: &str) -> Result<ImportedPlaylist, String> {
    let url = url.trim();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .build()
        .map_err(|error| error.to_string())?;
    if url.contains("163.com") {
        let id = first_capture(url, &[r"playlist/(\d+)", r"[?&]id=(\d+)"])
            .ok_or_else(|| "网易云链接里没找到歌单 ID（请复制「分享 → 复制链接」）".to_string())?;
        let response = client
            .post("https://music.163.com/api/v6/playlist/detail")
            .header("content-type", "application/x-www-form-urlencoded")
            .header("referer", "https://music.163.com/")
            .header("cookie", "os=pc; appver=2.9.7")
            .header("user-agent", "Mozilla/5.0")
            .body(format!("id={id}&n=1000&s=0"))
            .send()
            .await
            .map_err(|error| error.to_string())?;
        let body: Value = response
            .json()
            .await
            .map_err(|_| "网易云返回异常（歌单可能为私有或需登录）".to_string())?;
        let playlist = body
            .get("playlist")
            .filter(|value| value.is_object())
            .ok_or_else(|| "网易云返回异常（歌单可能为私有或需登录）".to_string())?;
        let name = string_field(playlist, "name");
        let songs = playlist
            .get("tracks")
            .and_then(Value::as_array)
            .map(|tracks| {
                tracks
                    .iter()
                    .map(|track| {
                        let title = string_field(track, "name");
                        let artist = track
                            .get("ar")
                            .and_then(Value::as_array)
                            .map(|artists| {
                                artists
                                    .iter()
                                    .map(|artist| string_field(artist, "name"))
                                    .filter(|name| !name.is_empty())
                                    .collect::<Vec<_>>()
                                    .join("/")
                            })
                            .unwrap_or_default();
                        (title, artist)
                    })
                    .collect()
            })
            .unwrap_or_default();
        return Ok(ImportedPlaylist {
            provider: "netease",
            name,
            songs,
        });
    }
    if url.contains("y.qq.com") {
        let mut id = first_capture(
            url,
            &[r"playlist/(\d+)", r"[?&]disstid=(\d+)", r"[?&]id=(\d+)"],
        );
        if id.is_none() {
            let response = client
                .get(url)
                .header("user-agent", "Mozilla/5.0")
                .send()
                .await
                .map_err(|error| error.to_string())?;
            let final_url = response.url().to_string();
            id = first_capture(&final_url, &[r"playlist/(\d+)", r"[?&]id=(\d+)"]);
        }
        let id = id
            .ok_or_else(|| "QQ 音乐链接里没找到歌单 ID（请复制「分享 → 复制链接」）".to_string())?;
        let response = client
            .get(format!("https://c.y.qq.com/qzone/fcg-bin/fcg_ucc_getcdinfo_byids_cp.fcg?type=1&json=1&utf8=1&onlysong=0&disstid={id}"))
            .header("referer", "https://y.qq.com/")
            .header("user-agent", "Mozilla/5.0")
            .send()
            .await
            .map_err(|error| error.to_string())?;
        let text = response.text().await.map_err(|error| error.to_string())?;
        let body: Value = serde_json::from_str(&text)
            .or_else(|_| {
                let start = text.find('(').map(|index| index + 1).unwrap_or(0);
                let end = text.rfind(')').unwrap_or(text.len());
                serde_json::from_str(&text[start..end])
            })
            .map_err(|_| "QQ 音乐返回异常（歌单可能为私有或需登录）".to_string())?;
        let cd = body
            .get("cdlist")
            .and_then(Value::as_array)
            .and_then(|list| list.first())
            .filter(|value| value.is_object())
            .ok_or_else(|| "QQ 音乐返回异常（歌单可能为私有或需登录）".to_string())?;
        let name = string_field(cd, "dissname");
        let songs = cd
            .get("songlist")
            .and_then(Value::as_array)
            .map(|tracks| {
                tracks
                    .iter()
                    .map(|track| {
                        let title = {
                            let song_name = string_field(track, "songname");
                            if song_name.is_empty() {
                                let name = string_field(track, "name");
                                if name.is_empty() {
                                    string_field(track, "title")
                                } else {
                                    name
                                }
                            } else {
                                song_name
                            }
                        };
                        let artist = track
                            .get("singer")
                            .and_then(Value::as_array)
                            .map(|artists| {
                                artists
                                    .iter()
                                    .map(|artist| string_field(artist, "name"))
                                    .filter(|name| !name.is_empty())
                                    .collect::<Vec<_>>()
                                    .join("/")
                            })
                            .unwrap_or_default();
                        (title, artist)
                    })
                    .collect()
            })
            .unwrap_or_default();
        return Ok(ImportedPlaylist {
            provider: "qq",
            name,
            songs,
        });
    }
    Err("暂只支持网易云 / QQ 音乐歌单链接".to_string())
}
