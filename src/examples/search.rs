use std::collections::{HashMap, HashSet, VecDeque, hash_map::DefaultHasher};
use std::fs::File;
use std::hash::{Hash, Hasher};
use std::io::{BufRead, BufReader, BufWriter, Seek, Write};
use std::rc::Rc;

use anyhow::{Context, Result};

use crate::segment::Corpus;

use super::sentence::{Frequencies, Score, eligible, render};
use super::tagger::{Classify, Usage};

pub(super) const LIMIT: usize = 5;
const SAMPLE: usize = 15;
const WINDOW: usize = 16;

pub(super) struct Selection {
    pub word: String,
    pub usage: Usage,
    pub examples: Vec<(Score, String)>,
}

pub(super) struct Target<'a> {
    pub character: char,
    pub words: VecDeque<&'a str>,
    pub selected: Option<Selection>,
    cursor: Option<Score>,
    accepted: Vec<(Score, String)>,
}

impl<'a> Target<'a> {
    pub fn new(character: char) -> Self {
        Self {
            character,
            words: VecDeque::new(),
            selected: None,
            cursor: None,
            accepted: Vec::new(),
        }
    }

    fn consider(&mut self, page: Page, tags: &[Usage]) {
        let Some(word) = self.words.front() else {
            return;
        };
        let (sample, ranked) = tags.split_at(page.sample.len());
        let names = sample.iter().filter(|&&tag| tag == Usage::Name).count();
        let usage = if names * 2 > sample.len() {
            Usage::Name
        } else {
            Usage::Ordinary
        };
        // The first viable name is the most frequent one. Keep searching for
        // an ordinary word, but never replace that name with a lower ranked name.
        if usage == Usage::Name && self.selected.is_some() {
            self.words.pop_front();
            return;
        }
        for ((score, tokens), &tag) in page.best.into_iter().zip(ranked) {
            self.cursor = Some(score);
            if tag == usage {
                let text = render(&tokens);
                if !self.accepted.iter().any(|(_, other)| other == &text) {
                    self.accepted.push((score, text));
                    if self.accepted.len() == LIMIT {
                        break;
                    }
                }
            }
        }
        if self.accepted.len() < LIMIT && page.more {
            return;
        }
        if !self.accepted.is_empty() {
            self.selected = Some(Selection {
                word: word.to_string(),
                usage,
                examples: std::mem::take(&mut self.accepted),
            });
            if usage == Usage::Ordinary {
                self.words.clear();
            }
        }
        self.words.pop_front();
        self.cursor = None;
    }
}

struct Page {
    // Sample independently of difficulty, including when paging past rejected examples.
    sample: Vec<(u64, Rc<str>)>,
    best: Vec<(Score, Rc<str>)>,
    limit: usize,
    more: bool,
}

impl Page {
    fn new(limit: usize) -> Self {
        Self {
            sample: Vec::new(),
            best: Vec::new(),
            limit,
            more: false,
        }
    }

    fn observe(&mut self, score: Score, cursor: Option<Score>, text: &Rc<str>) {
        // Bottom-k sampling by original line keeps the sample stable across scans.
        let mut hasher = DefaultHasher::new();
        score.line.hash(&mut hasher);
        let hash = hasher.finish();
        let pos = self.sample.partition_point(|(h, _)| *h <= hash);
        if pos < SAMPLE {
            self.sample.insert(pos, (hash, Rc::clone(text)));
            self.sample.truncate(SAMPLE);
        }
        if cursor.is_some_and(|last| score <= last) {
            return;
        }
        let pos = self.best.partition_point(|(s, _)| *s < score);
        if pos == self.limit {
            self.more = true;
        } else if !self.best.iter().any(|(_, other)| other == text) {
            // Identical token sequences always score alike apart from line number.
            self.best.insert(pos, (score, Rc::clone(text)));
            if self.best.len() > self.limit {
                self.best.pop();
                self.more = true;
            }
        }
    }

    fn requests<'a>(&'a self, word: &'a str) -> impl Iterator<Item = (&'a str, &'a str)> {
        self.sample
            .iter()
            .map(|(_, s)| s)
            .chain(self.best.iter().map(|(_, s)| s))
            .map(move |s| (word, s.as_ref()))
    }
}

/// Each round restricts the next scan to sentences containing unresolved characters.
/// Keep token boundaries and original line numbers, even when a word is skipped.
fn scan(
    corpus: &Corpus,
    previous: Option<File>,
    targets: &[Target<'_>],
    table: &Frequencies,
    pages: &mut [Page],
) -> Result<File> {
    let mut active = HashMap::<&str, Vec<usize>>::new();
    let mut chars = HashSet::new();
    for (index, target) in targets.iter().enumerate() {
        if let Some(&word) = target.words.front() {
            active.entry(word).or_default().push(index);
            chars.insert(target.character);
        }
    }
    let mut pool = BufWriter::with_capacity(256 * 1024, tempfile::tempfile()?);
    let mut visit = |line: u64, text: &str| -> Result<()> {
        writeln!(pool, "{line}\t{text}")?;
        let tokens: Vec<_> = text.split('\t').collect();
        let mut shared = None;
        for (pos, &word) in tokens.iter().enumerate() {
            let Some(indices) = active.get(word) else {
                continue;
            };
            if tokens[..pos].contains(&word) {
                continue;
            }
            let sentence = shared.get_or_insert_with(|| Rc::<str>::from(text));
            for &index in indices {
                let target = &targets[index];
                let score = Score::new(&tokens, word, &table[&target.character], table, line);
                pages[index].observe(score, target.cursor, sentence);
            }
        }
        Ok(())
    };
    if let Some(file) = previous {
        for record in BufReader::new(file).lines() {
            let record = record?;
            let (line, text) = record
                .split_once('\t')
                .context("invalid temporary sentence")?;
            if text.chars().any(|c| chars.contains(&c)) {
                visit(line.parse()?, text)?;
            }
        }
    } else {
        corpus.visit(|line, tokens| {
            if line.is_multiple_of(5_000_000) {
                eprintln!("Scanned {line}/{} records", corpus.metadata().sentences);
            }
            if eligible(&tokens) {
                visit(line, &tokens.join("\t"))?;
            }
            Ok(())
        })?;
    }
    pool.rewind()?;
    Ok(pool.into_inner()?)
}

pub(super) fn select(
    corpus: &Corpus,
    targets: &mut [Target<'_>],
    table: &Frequencies,
    classify: &mut Classify<'_>,
) -> Result<()> {
    let mut pool = None;
    let mut last_remaining = 0;
    loop {
        let remaining = targets.iter().filter(|t| !t.words.is_empty()).count();
        if remaining == 0 {
            return Ok(());
        }
        // Reuse the shortlist budget from completed targets for deeper searches.
        let next_window = (WINDOW * targets.len() / remaining).min(1024);
        let mut pages: Vec<_> = targets
            .iter()
            .map(|target| {
                Page::new(if target.cursor.is_some() {
                    next_window
                } else {
                    WINDOW
                })
            })
            .collect();
        pool = Some(scan(corpus, pool, targets, table, &mut pages)?);
        let requests: Vec<_> = targets
            .iter()
            .zip(&pages)
            .filter_map(|(target, page)| Some((target.words.front()?, page)))
            .flat_map(|(word, page)| page.requests(word))
            .collect();
        if remaining != last_remaining {
            eprintln!(
                "Checking {} word contexts ({remaining} targets remaining)",
                requests.len()
            );
            last_remaining = remaining;
        }
        let tags = classify(&requests)?;
        let mut tags = tags.as_slice();
        for (target, page) in targets.iter_mut().zip(pages) {
            let (current, rest) = tags.split_at(page.sample.len() + page.best.len());
            target.consider(page, current);
            tags = rest;
        }
    }
}
