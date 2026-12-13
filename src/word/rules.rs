use crate::count::HanCharacter;

/// The corpus contains sentences and fragments, without a separate heading tag.
pub(super) fn skip_record(tokens: &[String]) -> bool {
    match tokens {
        [first, rest @ ..] if first == "|" => rest.iter().any(|token| token.contains("||")),
        [first, second] => matches!(
            (first.as_str(), second.as_str()),
            ("参考", "文献" | "资料") | ("外部", "链接" | "连结")
        ),
        _ => false,
    }
}

pub(super) fn eligible(word: &str) -> bool {
    let mut next_code = 0;
    let mut run = 0;
    for c in word.chars() {
        // Radical symbols have Script=Han but are not ordinary written characters.
        if HanCharacter::new(c).is_none() || matches!(c, '\u{2e80}'..='\u{2fdf}') {
            return false;
        }

        // Character inventories can be embedded in longer tokens.
        let code = c as u32;
        run = if code == next_code { run + 1 } else { 1 };
        if run >= 8 {
            return false;
        }
        next_code = code + 1;
    }
    !word.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inventories_require_eight_consecutive_code_points_in_one_run() {
        assert!(eligible("㚰㚱㚲㚳㚴㚵㚶"));
        assert!(eligible("㚰㚱㚲㚳中㚴㚵㚶㚷"));
        assert!(!eligible("字㚰㚱㚲㚳㚴㚵㚶㚷尾"));
        assert!(eligible("阿拉伯联合酋长国"));
    }
}
