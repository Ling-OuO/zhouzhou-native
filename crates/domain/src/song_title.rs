//! Count user-visible characters, including supplementary CJK characters
//! and combining sequences. Only new submissions pass through this policy.
use unicode_segmentation::UnicodeSegmentation;

pub const LIMIT: usize = 20;

pub fn length(text: &str) -> usize {
    text.trim().graphemes(true).count()
}

pub fn validate(text: &str) -> Result<(), &'static str> {
    if text.trim().is_empty() {
        return Err("empty");
    }
    if length(text) > LIMIT {
        return Err("title-too-long");
    }
    Ok(())
}

pub fn clip(text: &str) -> String {
    let text = text.trim();
    let end = text
        .grapheme_indices(true)
        .nth(LIMIT)
        .map_or(text.len(), |(index, _)| index);
    text[..end].trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_limit_counts_visible_characters() {
        for unit in ["晴", "𠮷", "e\u{301}", "👩‍🎤"] {
            let exact = unit.repeat(20);
            let over = format!("{exact}天");
            assert_eq!(length(&exact), 20);
            assert!(validate(&format!("　{exact} ")).is_ok());
            assert_eq!(validate(&over), Err("title-too-long"));
            assert_eq!(clip(&over), exact);
        }
    }
}
