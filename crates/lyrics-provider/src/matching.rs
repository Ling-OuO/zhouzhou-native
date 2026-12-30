use crate::SongQuery;

const IGNORED: &[char] = &[
    '·', '・', '•', ',', '，', '.', '。', '!', '！', '?', '？', '\'', '"', '“', '”', '‘', '’', '(',
    ')', '（', '）', '[', ']', '【', '】', '-', '—', '_', '~', '～', ':', '：', ';', '；', '/',
    '\\', '|',
];

fn normalize_common(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            if ('\u{FF01}'..='\u{FF5E}').contains(&character) {
                char::from_u32(character as u32 - 0xFEE0).unwrap_or(character)
            } else {
                character
            }
        })
        .flat_map(char::to_lowercase)
        .filter(|character| !character.is_whitespace() && !IGNORED.contains(character))
        .collect()
}

pub fn normalize_title(value: &str) -> String {
    normalize_common(value)
}

pub fn normalize_artist(value: &str) -> String {
    normalize_common(value)
}

fn base_title(value: &str) -> String {
    let mut result = String::new();
    let mut depth = 0usize;
    for character in value.chars() {
        match character {
            '(' | '（' | '[' | '【' => depth += 1,
            ')' | '）' | ']' | '】' => depth = depth.saturating_sub(1),
            _ if depth == 0 => result.push(character),
            _ => {}
        }
    }
    normalize_title(&result)
}

pub fn split_artists(value: &str) -> Vec<String> {
    let mut normalized = value.to_string();
    for (from, to) in [
        ("feat.", "&"),
        ("Feat.", "&"),
        ("FEAT.", "&"),
        ("featuring", "&"),
        ("Featuring", "&"),
        ("ft.", "&"),
        ("FT.", "&"),
        ("×", "&"),
        ("、", "&"),
        ("，", "&"),
        ("；", "&"),
        (";", "&"),
        ("/", "&"),
    ] {
        normalized = normalized.replace(from, to);
    }
    normalized
        .split(['&', ','])
        .map(normalize_artist)
        .filter(|part| !part.is_empty())
        .collect()
}

fn title_score(query: &SongQuery, candidate_title: &str) -> Option<i32> {
    let candidate_full = normalize_title(candidate_title);
    if candidate_full.is_empty() {
        return None;
    }
    let candidate_base = base_title(candidate_title);
    let mut query_titles = vec![query.title.clone()];
    query_titles.extend(query.aliases.iter().cloned());
    let mut best = 0;
    for title in query_titles {
        let query_full = normalize_title(&title);
        let query_base = base_title(&title);
        if query_full.is_empty() {
            continue;
        }
        if query_full == candidate_full {
            best = best.max(100);
        } else if !query_base.is_empty() && query_base == candidate_base {
            best = best.max(88);
        } else if query_full.chars().count() >= 2
            && candidate_full.chars().count() >= 2
            && (candidate_full.contains(&query_full) || query_full.contains(&candidate_full))
        {
            best = best.max(68);
        }
    }
    (best > 0).then_some(best)
}

fn artist_score(query_artist: Option<&str>, candidate_artists: &[String]) -> Option<i32> {
    let Some(query_artist) = query_artist
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return Some(0);
    };
    let query_tokens = split_artists(query_artist);
    if query_tokens.is_empty() {
        return Some(0);
    }
    let candidate_tokens: Vec<String> = candidate_artists
        .iter()
        .flat_map(|artist| split_artists(artist))
        .collect();
    let candidate_joined = normalize_artist(&candidate_artists.join(" "));
    let mut best = 0;
    for token in query_tokens {
        for candidate in &candidate_tokens {
            if token == *candidate {
                best = best.max(50);
            } else if token.chars().count() >= 2 && candidate.contains(&token) {
                best = best.max(35);
            }
        }
        if token.chars().count() >= 2 && candidate_joined.contains(&token) {
            best = best.max(30);
        }
    }
    (best > 0).then_some(best)
}

pub fn match_score(
    query: &SongQuery,
    candidate_title: &str,
    candidate_artists: &[String],
    candidate_duration_ms: Option<u64>,
) -> Option<i32> {
    let title = title_score(query, candidate_title)?;
    let artist = artist_score(query.artist.as_deref(), candidate_artists)?;
    let has_query_artist = query
        .artist
        .as_deref()
        .is_some_and(|value| !value.trim().is_empty());
    if has_query_artist {
        if artist == 0 || title < 68 {
            return None;
        }
    } else if title < 88 {
        return None;
    }
    let mut score = title + artist;
    if let (Some(expected), Some(actual)) = (query.duration_ms, candidate_duration_ms) {
        let diff = expected.abs_diff(actual);
        if diff <= 3_000 {
            score += 8;
        } else if diff <= 10_000 {
            score += 3;
        } else if diff > 30_000 {
            score -= 15;
        }
    }
    Some(score)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query(title: &str, artist: Option<&str>) -> SongQuery {
        SongQuery::new(title, artist.map(str::to_string))
    }

    #[test]
    fn normalization_handles_width_case_and_punctuation() {
        assert_eq!(normalize_title(" 晴天（Live） "), "晴天live");
        assert_eq!(normalize_title("Ｈｅｌｌｏ，World!"), "helloworld");
        assert_eq!(normalize_artist("周杰伦 / 费玉清"), "周杰伦费玉清");
    }

    #[test]
    fn artist_matching_requires_a_real_artist_match() {
        let query = query("晴天", Some("周杰伦"));
        assert!(match_score(&query, "晴天", &["周杰伦".into()], None).is_some());
        assert!(match_score(&query, "晴天", &["RyaVocal".into()], None).is_none());
        assert!(match_score(&query, "晴天 (Live)", &["周杰伦".into()], None).is_some());
    }

    #[test]
    fn duration_only_breaks_ties_without_inventing_a_match() {
        let mut query = query("晴天", Some("周杰伦"));
        query.duration_ms = Some(270_000);
        let close = match_score(&query, "晴天", &["周杰伦".into()], Some(270_000)).unwrap();
        let far = match_score(&query, "晴天", &["周杰伦".into()], Some(120_000)).unwrap();
        assert!(close > far);
        assert!(match_score(&query, "完全无关", &["周杰伦".into()], None).is_none());
    }

    #[test]
    fn title_only_queries_need_a_strong_title_match() {
        let query = query("晴天", None);
        assert!(match_score(&query, "晴天", &[], None).is_some());
        assert!(match_score(&query, "晴天 (Live)", &[], None).is_some());
        assert!(match_score(&query, "晴", &[], None).is_none());
    }
}
