//! Word frequencies are calculated exclusively from the finished token stream.
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

use anyhow::{Context, Result, ensure};
use serde::Serialize;

use crate::count::{Frequencies, HanCharacter, unicode_version};
use crate::download::sha1_file;
use crate::process::{self, OutputMetadata, ToolMetadata};
use crate::segment::{Corpus, CorpusMetadata, Sentence};

#[derive(Serialize, Debug)]
pub struct WordMetadata {
    pub schema_version: u32,
    pub generated_at: String,
    pub tool: ToolMetadata,
    pub unicode_version: String,
    pub corpus: CorpusMetadata,
    pub counting: &'static str,
    pub eligible_tokens: u64,
    pub output: OutputMetadata,
}

fn read_words(reader: impl BufRead, metadata: &CorpusMetadata) -> Result<Frequencies<String>> {
    let mut words = Frequencies::default();
    let mut sentences = 0;
    let mut tokens = 0;
    for line in reader.lines() {
        sentences += 1;
        let sentence: Sentence = serde_json::from_str(&line?)
            .with_context(|| format!("invalid sentence at line {sentences}"))?;
        let sentence = sentence.into_tokens();
        tokens += sentence.len() as u64;
        for token in sentence {
            if token.chars().any(|c| HanCharacter::new(c).is_some()) {
                ensure!(
                    !token.contains(['\t', '\r', '\n']),
                    "word contains a TSV delimiter at line {sentences}"
                );
                words.increment(token)?;
            }
        }
    }
    ensure!(
        sentences == metadata.sentences && tokens == metadata.tokens,
        "corpus totals disagree with its metadata"
    );
    Ok(words)
}

pub fn count_words(corpus: &Corpus, output: &Path, metadata_path: &Path) -> Result<WordMetadata> {
    let decoder = zstd::Decoder::new(File::open(corpus.path())?)?;
    let words = read_words(BufReader::new(decoder), corpus.metadata())?;
    let rows = words.ranked();
    let nrows = rows.len() as u64;
    process::write_tsv(output, "word", rows)?;
    let metadata = WordMetadata {
        schema_version: 1,
        generated_at: jiff::Timestamp::now().to_string(),
        tool: ToolMetadata {
            name: env!("CARGO_PKG_NAME").into(),
            version: env!("CARGO_PKG_VERSION").into(),
        },
        unicode_version: unicode_version(),
        corpus: corpus.metadata().clone(),
        counting: "Count exact tokens containing at least one Han character other than an iteration mark. Normalize by all eligible token occurrences.",
        eligible_tokens: words.total(),
        output: OutputMetadata {
            path: output.display().to_string(),
            rows: nrows,
            sha1: sha1_file(output)?,
            columns: ["word", "raw_count", "count_per_million"]
                .map(str::to_owned)
                .to_vec(),
            sort: "raw_count descending, then Unicode scalar sequence ascending".into(),
        },
    };
    process::write_json(metadata_path, &metadata)?;
    Ok(metadata)
}
