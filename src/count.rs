use std::collections::HashMap;
use std::hash::Hash;

use serde::Serialize;
use thiserror::Error;
use unicode_script::{Script, UnicodeScript};

pub const ITERATION_MARKS: [char; 3] = ['\u{3005}', '\u{303b}', '\u{16fe3}'];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HanCharacter(char);

impl HanCharacter {
    pub fn new(character: char) -> Option<Self> {
        (character.script() == Script::Han && !is_iteration_mark(character))
            .then_some(Self(character))
    }

    pub fn as_char(self) -> char {
        self.0
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum CountError {
    #[error("frequency count overflowed u64")]
    Overflow,
}

#[derive(Debug, Default)]
pub struct HanCounter {
    frequencies: Frequencies<HanCharacter>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FrequencyRow {
    pub character: char,
    pub raw_count: u64,
    pub count_per_million: f64,
}

impl HanCounter {
    pub fn count_text(&mut self, text: &str) -> Result<(), CountError> {
        let mut predecessor = None;

        for character in text.chars() {
            if is_iteration_mark(character) {
                if let Some(previous) = predecessor {
                    self.frequencies.increment(previous)?;
                }
            } else if let Some(han) = HanCharacter::new(character) {
                self.frequencies.increment(han)?;
                predecessor = Some(han);
            } else {
                predecessor = None;
            }
        }

        Ok(())
    }

    pub fn total(&self) -> u64 {
        self.frequencies.total()
    }

    pub fn rows(&self) -> Vec<FrequencyRow> {
        self.frequencies
            .ranked(1)
            .map(|(character, raw_count, count_per_million)| FrequencyRow {
                character: character.as_char(),
                raw_count,
                count_per_million,
            })
            .collect()
    }
}

/// Counts values to later produce frequency info for each value
#[derive(Debug)]
pub(crate) struct Frequencies<T> {
    // the denominator and the individual counts always advance together
    counts: HashMap<T, u64>,
    total: u64,
}

impl<T> Default for Frequencies<T> {
    fn default() -> Self {
        Self {
            counts: HashMap::new(),
            total: 0,
        }
    }
}

impl<T: Ord + Hash> Frequencies<T> {
    pub(crate) fn increment(&mut self, value: T) -> Result<(), CountError> {
        let next_total = self.total.checked_add(1).ok_or(CountError::Overflow)?;
        let count = self.counts.entry(value).or_default();
        *count = count.checked_add(1).ok_or(CountError::Overflow)?;
        self.total = next_total;
        Ok(())
    }

    pub(crate) fn total(&self) -> u64 {
        self.total
    }

    pub(crate) fn distinct(&self) -> usize {
        self.counts.len()
    }

    pub(crate) fn contains(&self, value: &T) -> bool {
        self.counts.contains_key(value)
    }

    /// Combine two spellings without changing the number of occurrences.
    pub(crate) fn merge(&mut self, variant: T, canonical: T) {
        if let Some(count) = self.counts.remove(&variant) {
            // The sum of any two counts cannot exceed the checked total.
            *self.counts.entry(canonical).or_default() += count;
        }
    }

    /// The publication threshold affects only the rows, never the denominator.
    pub(crate) fn ranked(&self, minimum: u64) -> impl ExactSizeIterator<Item = (&T, u64, f64)> {
        let mut rows: Vec<_> = self.counts.iter().filter(|(_, n)| **n >= minimum).collect();
        rows.sort_unstable_by(|(a, left), (b, right)| right.cmp(left).then_with(|| a.cmp(b)));
        rows.into_iter()
            .map(|(key, &count)| (key, count, count as f64 * 1_000_000.0 / self.total as f64))
    }
}

pub fn is_iteration_mark(character: char) -> bool {
    ITERATION_MARKS.contains(&character)
}

pub fn unicode_version() -> String {
    let (major, minor, patch) = unicode_script::UNICODE_VERSION;
    format!("{major}.{minor}.{patch}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_the_broad_han_script_set() {
        for character in ['汉', '⼀', '〇', '\u{f900}', '\u{20000}'] {
            assert!(HanCharacter::new(character).is_some(), "{character}");
        }
        assert!(HanCharacter::new('A').is_none());
    }

    #[test]
    fn iteration_marks_repeat_only_an_adjacent_han_character() {
        let mut counter = HanCounter::default();
        counter.count_text("人々山〻川\u{16fe3}。々A々口").unwrap();

        let rows = counter.rows();
        let count = |needle| {
            rows.iter()
                .find(|row| row.character == needle)
                .map_or(0, |row| row.raw_count)
        };
        assert_eq!(count('人'), 2);
        assert_eq!(count('山'), 2);
        assert_eq!(count('川'), 2);
        assert_eq!(count('口'), 1);
        assert_eq!(counter.total(), 7);
        assert!(rows.iter().all(|row| !is_iteration_mark(row.character)));
    }

    #[test]
    fn rows_are_deterministic_and_use_the_han_denominator() {
        let mut counter = HanCounter::default();
        counter.count_text("中文中").unwrap();
        let rows = counter.rows();

        assert_eq!(rows[0].character, '中');
        assert_eq!(rows[0].raw_count, 2);
        assert!((rows[0].count_per_million - 666_666.666_667).abs() < 0.000_001);
        assert_eq!(rows[1].character, '文');
    }

    #[test]
    fn an_empty_counter_has_no_rows() {
        assert!(HanCounter::default().rows().is_empty());
    }

    #[test]
    fn overflow_is_reported_without_partially_updating_the_counter() {
        let character = HanCharacter::new('人').unwrap();
        let mut count_overflow = Frequencies::default();
        count_overflow.counts.insert(character, u64::MAX);
        assert_eq!(
            count_overflow.increment(character),
            Err(CountError::Overflow)
        );
        assert_eq!(count_overflow.counts[&character], u64::MAX);
        assert_eq!(count_overflow.total, 0);

        let mut total_overflow = Frequencies {
            counts: HashMap::from([(character, 7)]),
            total: u64::MAX,
        };
        assert_eq!(
            total_overflow.increment(character),
            Err(CountError::Overflow)
        );
        assert_eq!(total_overflow.counts[&character], 7);
        assert_eq!(total_overflow.total, u64::MAX);
    }
}
