//! Synced LRC lyrics parser, disk cache, and multi-source fetcher
//! (LRCLIB primary + QQ Music public fallback for Chinese catalog).
use sha2::{Digest, Sha256};
use sirius_net::http::{self, Request, Response};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LyricLine {
    pub time_ms: u64,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParsedLyrics {
    pub lines: Vec<LyricLine>,
}

impl ParsedLyrics {
    pub fn parse(raw: &str) -> Self {
        let mut offset_ms: i64 = 0;
        let mut lines = Vec::new();
        for line in raw.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(rest) = trimmed
                .strip_prefix("[offset:")
                .and_then(|s| s.strip_suffix(']'))
                && let Ok(v) = rest.trim().parse::<i64>()
            {
                offset_ms = v;
                continue;
            }
            let mut cursor = trimmed;
            let mut stamps = Vec::new();
            while let Some(rest) = cursor.strip_prefix('[') {
                let Some((tag, after)) = rest.split_once(']') else {
                    break;
                };
                if let Some(ms) = parse_timestamp(tag) {
                    stamps.push(ms);
                    cursor = after;
                } else {
                    break;
                }
            }
            if stamps.is_empty() {
                continue;
            }
            let text = cursor.trim();
            if text.is_empty() {
                continue;
            }
            for ms in stamps {
                let shifted = (ms as i64 + offset_ms).max(0) as u64;
                lines.push(LyricLine {
                    time_ms: shifted,
                    text: text.to_owned(),
                });
            }
        }
        lines.sort_by_key(|l| l.time_ms);
        Self { lines }
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    #[cfg(test)]
    pub fn at(&self, pos_ms: u64) -> (&str, &str, &str) {
        if self.lines.is_empty() {
            return ("", "", "");
        }
        let idx = self.lines.partition_point(|l| l.time_ms <= pos_ms);
        if idx == 0 {
            let next = self.lines.get(1).map_or("", |l| l.text.as_str());
            return ("", self.lines[0].text.as_str(), next);
        }
        let cur = idx - 1;
        let prev = cur
            .checked_sub(1)
            .and_then(|i| self.lines.get(i))
            .map_or("", |l| l.text.as_str());
        let curr = self.lines[cur].text.as_str();
        let next = self.lines.get(cur + 1).map_or("", |l| l.text.as_str());
        (prev, curr, next)
    }

    pub fn fill_window<'a>(&'a self, pos_ms: u64, out: &mut Vec<&'a str>) -> Option<usize> {
        out.clear();
        if self.lines.is_empty() {
            return None;
        }
        let idx = self.lines.partition_point(|l| l.time_ms <= pos_ms);
        let cur = idx.saturating_sub(1);
        let start = cur.saturating_sub(6);
        let end = (cur + 9).min(self.lines.len());
        for line in &self.lines[start..end] {
            out.push(line.text.as_str());
        }
        Some(cur - start)
    }

    pub fn next_change_ms(&self, pos_ms: u64) -> Option<u64> {
        let idx = self.lines.partition_point(|l| l.time_ms <= pos_ms);
        self.lines.get(idx).map(|l| l.time_ms.saturating_sub(pos_ms))
    }
}

fn parse_timestamp(tag: &str) -> Option<u64> {
    let (m_str, sec_str) = tag.trim().split_once(':')?;
    let mins: u64 = m_str.parse().ok()?;
    let (s_str, frac_str) = match sec_str.split_once('.') {
        Some(pair) => pair,
        None => match sec_str.split_once(':') {
            Some(pair) => pair,
            None => (sec_str, "0"),
        },
    };
    let secs: u64 = s_str.parse().ok()?;
    let ms = match frac_str.len() {
        0 => 0,
        1 => frac_str.parse::<u64>().ok()? * 100,
        2 => frac_str.parse::<u64>().ok()? * 10,
        _ => frac_str[..3].parse::<u64>().ok()?,
    };
    Some(mins * 60_000 + secs * 1_000 + ms)
}

pub fn cache_path(root: &Path, title: &str, artist: &str) -> PathBuf {
    let mut h = Sha256::new();
    h.update(title.trim().to_lowercase().as_bytes());
    h.update(b"\0");
    h.update(artist.trim().to_lowercase().as_bytes());
    let digest = h.finalize();
    let hex: String = digest[..12].iter().map(|b| format!("{b:02x}")).collect();
    root.join("cache").join("lyrics").join(format!("{hex}.lrc"))
}

pub struct LyricFetchResult {
    pub lyrics: ParsedLyrics,
    pub cover_bytes: Option<Vec<u8>>,
}

pub fn fetch_or_load(
    root: &Path,
    title: &str,
    artist: &str,
    duration_ms: u64,
    need_cover: bool,
    force_refresh: bool,
) -> LyricFetchResult {
    let title = title.trim();
    let artist = artist.trim();
    if title.is_empty() {
        return LyricFetchResult {
            lyrics: ParsedLyrics::default(),
            cover_bytes: None,
        };
    }

    let path = cache_path(root, title, artist);
    if !force_refresh
        && !need_cover
        && let Ok(cached) = std::fs::read_to_string(&path)
    {
        let parsed = ParsedLyrics::parse(&cached);
        if !parsed.is_empty() {
            return LyricFetchResult {
                lyrics: parsed,
                cover_bytes: None,
            };
        }
    }

    // 1. Try LRCLIB exact / search first (fast, open, high quality synced LRC)
    let mut raw_lrc = fetch_lrclib(title, artist, duration_ms);
    let mut cover_bytes = None;

    // 2. Fallback to QQ Music public catalog (essential for Chinese songs & cover fallback)
    if raw_lrc.is_none() || need_cover {
        if let Some((qq_lrc, qq_cover)) = fetch_qqmusic(title, artist, need_cover) {
            if raw_lrc.is_none() {
                raw_lrc = qq_lrc;
            }
            cover_bytes = qq_cover;
        }
    }

    if let Some(lrc) = raw_lrc {
        let parsed = ParsedLyrics::parse(&lrc);
        if !parsed.is_empty() {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::write(&path, &lrc);
            return LyricFetchResult {
                lyrics: parsed,
                cover_bytes,
            };
        }
    }

    LyricFetchResult {
        lyrics: ParsedLyrics::default(),
        cover_bytes,
    }
}

fn fetch_lrclib(title: &str, artist: &str, duration_ms: u64) -> Option<String> {
    let mut url = format!(
        "https://lrclib.net/api/get?track_name={}&artist_name={}",
        http::percent_encode(title),
        http::percent_encode(artist),
    );
    if duration_ms >= 10_000 {
        url.push_str(&format!("&duration={}", duration_ms / 1000));
    }
    let mut req = Request::get(&url);
    req.timeout_ms = 6_000;
    req.max_bytes = 512 * 1024;
    if let Ok(Response::Ok {
        status: 200, body, ..
    }) = http::get(&req)
        && let Ok(val) = serde_json::from_slice::<serde_json::Value>(&body)
        && let Some(synced) = val.get("syncedLyrics").and_then(|v| v.as_str())
        && !synced.trim().is_empty()
    {
        return Some(synced.to_owned());
    }

    // Fuzzy search fallback on LRCLIB
    let q = if artist.is_empty() {
        title.to_owned()
    } else {
        format!("{title} {artist}")
    };
    let search_url = format!(
        "https://lrclib.net/api/search?q={}",
        http::percent_encode(&q)
    );
    let mut sreq = Request::get(&search_url);
    sreq.timeout_ms = 6_000;
    sreq.max_bytes = 512 * 1024;
    if let Ok(Response::Ok {
        status: 200, body, ..
    }) = http::get(&sreq)
        && let Ok(serde_json::Value::Array(items)) = serde_json::from_slice(&body)
    {
        for item in items.into_iter().take(6) {
            if let Some(synced) = item.get("syncedLyrics").and_then(|v| v.as_str())
                && !synced.trim().is_empty()
            {
                return Some(synced.to_owned());
            }
        }
    }
    None
}

fn fetch_qqmusic(title: &str, artist: &str, need_cover: bool) -> Option<(Option<String>, Option<Vec<u8>>)> {
    let clean_title = title
        .split(['(', '（', '['])
        .next()
        .unwrap_or(title)
        .trim();
    let clean_artist = artist.replace(['/', '、', ','], " ");
    let primary_q = if artist.is_empty() {
        title.to_owned()
    } else {
        format!("{title} {clean_artist}")
    };
    let fallback_q = if clean_artist.trim().is_empty() {
        clean_title.to_owned()
    } else {
        format!("{clean_title} {}", clean_artist.trim())
    };
    let headers = [("Referer", "https://y.qq.com/")];
    let mut found = None;
    for q in [primary_q.as_str(), fallback_q.as_str(), clean_title] {
        let q = q.trim();
        if q.is_empty() {
            continue;
        }
        let search_url = format!(
            "https://c.y.qq.com/soso/fcgi-bin/client_search_cp?ct=24&qqmusic_ver=1298&p=1&n=5&w={}&format=json",
            http::percent_encode(q)
        );
        let mut req = Request::get(&search_url);
        req.headers = &headers;
        req.timeout_ms = 6_000;
        req.max_bytes = 512 * 1024;
        if let Ok(Response::Ok {
            status: 200, body, ..
        }) = http::get(&req)
            && let Some(json) = parse_jsonp_or_json(&body)
            && let Some(song) = json.pointer("/data/song/list/0")
        {
            let songmid = song
                .get("songmid")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned();
            let albummid = song
                .get("albummid")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned();
            if !songmid.is_empty() || !albummid.is_empty() {
                found = Some((songmid, albummid));
                break;
            }
        }
    }
    let (songmid, albummid) = found?;

    let mut lrc = None;
    if !songmid.is_empty() {
        let lrc_url = format!(
            "https://c.y.qq.com/lyric/fcgi-bin/fcg_query_lyric_new.fcg?songmid={}&format=json&nobase64=1",
            http::percent_encode(&songmid)
        );
        let mut lreq = Request::get(&lrc_url);
        lreq.headers = &headers;
        lreq.timeout_ms = 6_000;
        lreq.max_bytes = 512 * 1024;
        if let Ok(Response::Ok {
            status: 200,
            body: lbody,
            ..
        }) = http::get(&lreq)
            && let Some(ljson) = parse_jsonp_or_json(&lbody)
            && let Some(raw) = ljson.get("lyric").and_then(|v| v.as_str())
        {
            let decoded = unescape_html_entities(raw);
            if decoded.contains('[') {
                lrc = Some(decoded);
            }
        }
    }

    let mut cover = None;
    if need_cover && !albummid.is_empty() {
        let cover_url = format!(
            "https://y.qq.com/music/photo_new/T002R300x300M000{}.jpg",
            http::percent_encode(&albummid)
        );
        let mut creq = Request::get(&cover_url);
        creq.headers = &headers;
        creq.timeout_ms = 6_000;
        creq.max_bytes = 2 * 1024 * 1024;
        if let Ok(Response::Ok {
            status: 200,
            body: cbody,
            ..
        }) = http::get(&creq)
            && !cbody.is_empty()
        {
            cover = Some(cbody);
        }
    }

    Some((lrc, cover))
}

fn parse_jsonp_or_json(body: &[u8]) -> Option<serde_json::Value> {
    if let Ok(v) = serde_json::from_slice::<serde_json::Value>(body) {
        return Some(v);
    }
    let text = std::str::from_utf8(body).ok()?.trim();
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    serde_json::from_str(&text[start..=end]).ok()
}

fn unescape_html_entities(s: &str) -> String {
    s.replace("&apos;", "'")
        .replace("&quot;", "\"")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&#58;", ":")
        .replace("&#10;", "\n")
        .replace("&#32;", " ")
        .replace("&#39;", "'")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lrc_multi_timestamps_offset_and_queries_lines() {
        let sample = "\
[ti:晴天]\n\
[offset:500]\n\
[00:10.00][01:00.00]故事的小黄花\n\
[00:14.50]从出生那年就飘着\n\
[00:18.250]童年的荡秋千\n";
        let lrc = ParsedLyrics::parse(sample);
        assert_eq!(lrc.lines.len(), 4);
        assert_eq!(lrc.lines[0].time_ms, 10_500);
        assert_eq!(lrc.at(12_000), ("", "故事的小黄花", "从出生那年就飘着"));
        assert_eq!(
            lrc.at(15_500),
            ("故事的小黄花", "从出生那年就飘着", "童年的荡秋千")
        );
        assert_eq!(lrc.next_change_ms(15_500), Some(3_250));
    }
}
