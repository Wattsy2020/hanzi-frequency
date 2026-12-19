//! Local, on-demand examples drawn from the same snapshot as both frequency tables.
mod search;
mod sentence;
mod tagger;

use std::collections::HashMap;
use std::fs;
use std::io::{BufWriter, Write};
use std::path::Path;

use anyhow::{Context, Result, ensure};
use tempfile::NamedTempFile;

use crate::count::HanCharacter;
use crate::download::sha1_file;
use crate::process::{DatasetMetadata, default_metadata_path};
use crate::segment::Corpus;
use crate::word::WordMetadata;
use search::{LIMIT, Target};
use sentence::{Frequencies, Frequency};
use tagger::Usage;

const TARGETS: usize = 10_000;

fn read_inputs(corpus: &Corpus, data: &Path) -> Result<(String, String)> {
    let characters = data.join("hanzi-frequency.tsv");
    let words = data.join("word-frequency.tsv");
    let hanzi: DatasetMetadata =
        serde_json::from_slice(&fs::read(default_metadata_path(&characters))?)?;
    let vocabulary: WordMetadata =
        serde_json::from_slice(&fs::read(default_metadata_path(&words))?)?;
    ensure!(
        hanzi.source == corpus.metadata().source && &vocabulary.corpus == corpus.metadata(),
        "frequency tables and tokenised corpus refer to different snapshots"
    );
    ensure!(
        sha1_file(&characters)? == hanzi.output.sha1
            && sha1_file(&words)? == vocabulary.output.sha1,
        "frequency table checksum mismatch"
    );
    Ok((fs::read_to_string(characters)?, fs::read_to_string(words)?))
}

fn index<'a>(characters: &str, words: &'a str) -> Result<(Frequencies, Vec<Target<'a>>)> {
    let mut table = HashMap::new();
    let mut targets = Vec::new();
    let mut lines = characters.lines();
    ensure!(
        lines.next() == Some("character\traw_count\tcount_per_million"),
        "invalid character header"
    );
    for line in lines {
        let mut fields = line.split('\t');
        let character: char = fields.next().unwrap().parse()?;
        ensure!(
            HanCharacter::new(character).is_some(),
            "invalid Han character"
        );
        let count = fields.next().context("missing character count")?.parse()?;
        let rank = table.len() + 1;
        ensure!(
            table.insert(character, Frequency { rank, count }).is_none(),
            "duplicate character"
        );
        if rank <= TARGETS {
            targets.push(Target::new(character));
        }
    }
    let mut lines = words.lines();
    ensure!(
        lines.next() == Some("word\traw_count\tcount_per_million"),
        "invalid word header"
    );
    for line in lines {
        let (word, _) = line.split_once('\t').context("missing word count")?;
        for c in word.chars() {
            if let Some(target) = table.get(&c).and_then(|f| targets.get_mut(f.rank - 1))
                && target.words.back() != Some(&word)
            {
                target.words.push_back(word);
            }
        }
    }
    Ok((table, targets))
}

#[derive(Default, Debug)]
pub struct Coverage {
    pub counts: [usize; LIMIT + 1],
    pub missing_words: usize,
    pub names: usize,
    pub rarer: usize,
}

fn write_examples(
    writer: &mut impl Write,
    targets: &[Target<'_>],
    missing_words: usize,
) -> Result<Coverage> {
    let mut coverage = Coverage {
        missing_words,
        ..Coverage::default()
    };
    writeln!(writer, "character\texample sentence")?;
    for target in targets {
        let Some(choice) = &target.selected else {
            coverage.counts[0] += 1;
            continue;
        };
        coverage.counts[choice.examples.len()] += 1;
        coverage.names += usize::from(choice.usage == Usage::Name);
        for (score, text) in &choice.examples {
            ensure!(
                choice.word.contains(target.character) && text.contains(&choice.word),
                "example lost its target word"
            );
            coverage.rarer += usize::from(score.fallback);
            writeln!(writer, "{}\t{text}", target.character)?;
        }
    }
    Ok(coverage)
}

pub fn generate(cache: &Path, data: &Path) -> Result<Coverage> {
    let corpus = Corpus::open(&cache.join("segmented.jsonl.zst"))?;
    let (characters, words) = read_inputs(&corpus, data).context("loading frequency tables")?;
    let (table, mut targets) = index(&characters, &words)?;
    let missing = targets.iter().filter(|t| t.words.is_empty()).count();
    tagger::with_tagger(cache, |classify| {
        search::select(&corpus, &mut targets, &table, classify)
    })?;
    let mut file = NamedTempFile::new_in(cache)?;
    let mut writer = BufWriter::new(file.as_file_mut());
    let coverage = write_examples(&mut writer, &targets, missing)?;
    writer.flush()?;
    drop(writer);
    file.persist(cache.join("examples.tsv"))?;
    Ok(coverage)
}

#[cfg(test)]
mod tests;
