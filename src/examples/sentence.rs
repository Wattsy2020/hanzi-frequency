use std::collections::HashMap;
use unicode_script::{Script, UnicodeScript};

use crate::count::{HanCharacter, is_iteration_mark};
use crate::word::skip_record;

pub(super) struct Frequency {
    pub rank: usize,
    pub count: u64,
}

pub(super) type Frequencies = HashMap<char, Frequency>;

// A sentence is stored with tab-separated tokens for both the temporary pool
// and the tagger. No source text can introduce a field or record separator.
pub(super) fn eligible(tokens: &[String]) -> bool {
    let end = tokens
        .iter()
        .rev()
        .flat_map(|t| t.chars().rev())
        .find(|c| !"”’」』】）)]〉》\"'".contains(*c) && !c.is_whitespace());
    if !matches!(end, Some('。' | '！' | '？' | '!' | '?' | '.')) || skip_record(tokens) {
        return false;
    }
    let mut words = 0;
    let mut chinese = 0;
    for token in tokens {
        if token.contains(['\t', '\r', '\n', '\u{2028}', '\u{2029}']) {
            return false;
        }
        if token.chars().any(char::is_alphanumeric) {
            words += 1;
            if words > 20 {
                return false;
            }
            if token.chars().all(|c| HanCharacter::new(c).is_some()) {
                chinese += 1;
            }
        }
    }
    chinese >= 5 && intact(tokens)
}

/// Removing a template can leave empty titles, dangling punctuation or an
/// unclosed quotation. Discard these records rather than inventing missing text.
fn intact(tokens: &[String]) -> bool {
    let mut brackets = Vec::new();
    let mut previous = None;
    let mut content = 0;
    for c in tokens
        .iter()
        .flat_map(|t| t.chars())
        .filter(|c| !c.is_whitespace())
    {
        if previous.is_none() && "，、。：；,;:※#*".contains(c) {
            return false;
        }
        if c == '|' || (previous == Some('，') && c == '，') {
            return false;
        }
        previous = Some(c);
        let closing = match c {
            '(' | '（' => '）',
            '「' => '」',
            '『' => '』',
            '《' => '》',
            '〈' => '〉',
            '【' => '】',
            '“' => '”',
            '）' | ')' | '」' | '』' | '》' | '〉' | '】' | '”' => {
                let Some((expected, start)) = brackets.pop() else {
                    return false;
                };
                let actual = if c == ')' { '）' } else { c };
                if actual != expected || start == content {
                    return false;
                }
                continue;
            }
            _ => {
                content += usize::from(!"，、；：,;:".contains(c));
                continue;
            }
        };
        brackets.push((closing, content));
    }
    brackets.is_empty()
}

pub(super) fn render(sentence: &str) -> String {
    fn spaced(c: char) -> bool {
        c.is_ascii_digit() || matches!(c.script(), Script::Latin | Script::Cyrillic | Script::Greek)
    }
    let mut text = String::with_capacity(sentence.len());
    let mut separate = false;
    for token in sentence.split('\t') {
        if separate && token.starts_with(spaced) {
            text.push(' ');
        }
        text.push_str(token);
        separate = token.ends_with(spaced);
    }
    text
}

/// Derived order is the selection order. Twice the median keeps half ranks exact.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct Score {
    pub fallback: bool,
    median_twice: usize,
    rarest: usize,
    words: usize,
    pub line: u64,
}

impl Score {
    pub fn new(
        tokens: &[&str],
        word: &str,
        target: &Frequency,
        table: &Frequencies,
        line: u64,
    ) -> Self {
        let mut ranks = Vec::new();
        let mut fallback = false;
        let mut words = 0;
        let mut previous = None;
        for &token in tokens {
            words += usize::from(token.chars().any(char::is_alphanumeric));
            if token == word {
                previous = None;
                continue;
            }
            for c in token.chars() {
                if !is_iteration_mark(c) {
                    previous = HanCharacter::new(c).map(HanCharacter::as_char);
                }
                if let Some(hanzi) = previous {
                    let freq = table.get(&hanzi);
                    fallback |= freq.is_none_or(|f| f.count < target.count);
                    ranks.push(freq.map_or(table.len() + 1, |f| f.rank));
                }
            }
        }
        ranks.sort_unstable();
        let n = ranks.len();
        // Repetitions of the target alone give no evidence of easy context.
        let rarest = ranks.last().copied().unwrap_or(table.len() + 1);
        let median_twice = if n == 0 {
            2 * rarest
        } else {
            ranks[(n - 1) / 2] + ranks[n / 2]
        };
        Self {
            fallback,
            median_twice,
            rarest,
            words,
            line,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn accepts(text: &str) -> bool {
        eligible(
            &text
                .split_whitespace()
                .map(str::to_string)
                .collect::<Vec<_>>(),
        )
    }

    #[test]
    fn counts_words_separately_from_punctuation_and_mixed_tokens() {
        assert!(accepts("它 是 中国 的 首都 。"));
        assert!(accepts("“ 他 用 AI 设计 了 3 件 T恤 ！ ”"));
        assert!(!accepts("他 在 2020年 加入 NBA 。"));
        assert!(!accepts("一 二 三 ， 四 。"));
        assert!(accepts(&format!("{}？", "人 ".repeat(20))));
        assert!(!accepts(&format!("{}3 。", "人 ".repeat(20))));
        assert!(!accepts("它 是 中国 的 首都"));
        assert!(!accepts("| 他 用 今天 的 时间 || 。"));
        assert!(!eligible(
            &["它", "是", "中国", "的", "首都", "A\tB", "。"].map(String::from)
        ));
        assert_eq!(
            render("我\t看\tNew\tYork\t的\t地图\t。"),
            "我看New York的地图。"
        );
    }

    #[test]
    fn rejects_rendering_gaps_and_partial_quotations() {
        for fragment in [
            "，",
            "《 》",
            "（ ， ）",
            "“",
            "File:photo.jpg |",
            "名 ， ，",
            "「 书 》",
        ] {
            assert!(
                !accepts(&format!("{fragment} 它 是 中国 的 首都 。")),
                "{fragment}"
            );
        }
        assert!(accepts("据 《 史记 》 记载 ， 当时 已有 此地 。"));
        assert_eq!(render("他说\tПривет\tмир\t。"), "他说Привет мир。");
    }

    #[test]
    fn whole_word_exemption_and_equal_counts_precede_median() {
        let table = HashMap::from([
            (
                '一',
                Frequency {
                    rank: 1,
                    count: 100,
                },
            ),
            ('二', Frequency { rank: 2, count: 80 }),
            ('甲', Frequency { rank: 3, count: 50 }),
            ('乙', Frequency { rank: 4, count: 50 }),
            ('丙', Frequency { rank: 5, count: 1 }),
        ]);
        let score = |tokens: &[&str], line| Score::new(tokens, "甲丙", &table[&'甲'], &table, line);
        let strict = score(&["甲丙", "乙", "一", "乙", "二", "！"], 4);
        assert!(!strict.fallback);
        assert_eq!(strict.median_twice, 6);
        let rare = score(&["甲丙", "一", "一", "一", "丙"], 1);
        assert!(rare.fallback);
        assert!(strict < rare);
        assert!(score(&["甲丙", "一", "丁", "一"], 1).fallback);
        assert!(score(&["甲丙", "一", "甲丙", "一", "乙"], 5) < strict);
        assert!(score(&["甲丙", "乙", "一", "乙", "二"], 3) < strict);
        assert!(
            score(&["甲丙", "一", "二", "一", "一"], 2)
                < score(&["甲丙", "一", "乙", "一", "一"], 1)
        );
        assert!(
            score(&["甲丙", "一", "二", "一", "一"], 2)
                < score(&["甲丙", "一", "二", "一", "一", "3"], 1)
        );
    }
}
