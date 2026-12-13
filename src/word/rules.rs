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

pub(super) fn variants() -> impl Iterator<Item = (&'static str, &'static str)> {
    include_str!("variants.tsv").lines().skip(1).map(|line| {
        line.split_once('\t')
            .expect("each spelling in variants.tsv must have a canonical form")
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn variants_are_unique_eligible_and_resolve_in_one_step() {
        let mut sources = HashSet::new();
        for (variant, canonical) in variants() {
            assert!(eligible(variant), "{variant}");
            assert!(eligible(canonical), "{canonical}");
            assert!(sources.insert(variant), "duplicate variant {variant}");
        }
        for (_, canonical) in variants() {
            assert!(!sources.contains(canonical), "chained variant {canonical}");
        }
    }

    #[test]
    fn inventories_require_eight_consecutive_code_points_in_one_run() {
        assert!(eligible("㚰㚱㚲㚳㚴㚵㚶"));
        assert!(eligible("㚰㚱㚲㚳中㚴㚵㚶㚷"));
        assert!(!eligible("字㚰㚱㚲㚳㚴㚵㚶㚷尾"));
        assert!(eligible("阿拉伯联合酋长国"));
    }
}
