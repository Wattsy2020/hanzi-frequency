use std::fs::{self, File};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

use super::dependencies;
use crate::download::sha1_file;
use crate::process::{self, SourceMetadata};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Segmentation {
    pub corenlp: String,
    pub model: String,
    pub preprocessing: String,
    pub format: String,
}

impl Segmentation {
    fn current() -> Self {
        Self {
            corenlp: dependencies::VERSION.into(),
            model: "ctb.gz + dict-chris6.ser.gz, SIGHAN postprocessing".into(),
            // Bump when article selection, normalization, rendering or boundary rules change.
            preprocessing: "zhwiki main prose, zh-CN, lines and cells, CTB sentences v1".into(),
            format: "jsonl.zst token arrays v1".into(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct CorpusMetadata {
    pub source: SourceMetadata,
    pub segmentation: Segmentation,
    pub sentences: u64,
    pub tokens: u64,
    pub sha1: String,
}

/// A finished corpus, checked against its manifest before use.
pub struct Corpus {
    path: PathBuf,
    metadata: CorpusMetadata,
}

impl Corpus {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn metadata_path(&self) -> PathBuf {
        manifest(&self.path)
    }

    pub fn metadata(&self) -> &CorpusMetadata {
        &self.metadata
    }

    /// Stream validated token arrays in their original order, checking the totals at EOF.
    pub(crate) fn visit(
        &self,
        mut visit: impl FnMut(u64, Vec<String>) -> Result<()>,
    ) -> Result<()> {
        let decoder = zstd::Decoder::new(File::open(&self.path)?)?;
        let mut totals = Totals::default();
        for line in BufReader::new(decoder).lines() {
            totals.sentences += 1;
            let Sentence(tokens) = serde_json::from_str(&line?)
                .with_context(|| format!("invalid sentence at line {}", totals.sentences))?;
            totals.tokens += tokens.len() as u64;
            visit(totals.sentences, tokens)?;
        }
        ensure!(
            totals.sentences == self.metadata.sentences && totals.tokens == self.metadata.tokens,
            "corpus totals disagree with its metadata"
        );
        Ok(())
    }

    pub fn open(path: &Path) -> Result<Self> {
        let metadata: CorpusMetadata = serde_json::from_reader(
            File::open(manifest(path))
                .with_context(|| format!("opening corpus metadata for {}", path.display()))?,
        )?;
        ensure!(
            metadata.segmentation.format == Segmentation::current().format,
            "unsupported corpus format"
        );
        ensure!(
            sha1_file(path)? == metadata.sha1,
            "segmented corpus checksum mismatch"
        );
        Ok(Self {
            path: path.into(),
            metadata,
        })
    }
}

fn manifest(path: &Path) -> PathBuf {
    process::default_metadata_path(&path.with_extension(""))
}

pub(super) fn cached(cache: &Path, source: &SourceMetadata) -> Option<Corpus> {
    let path = cache.join("segmented.jsonl.zst");
    let corpus = match Corpus::open(&path) {
        Ok(corpus) => corpus,
        Err(error) => {
            if path.exists() {
                eprintln!("Rebuilding invalid corpus: {error:#}");
            }
            return None;
        }
    };
    if corpus.metadata.source != *source || corpus.metadata.segmentation != Segmentation::current()
    {
        return None;
    }
    eprintln!("Reusing verified corpus {}", path.display());
    Some(corpus)
}

/// Both the subprocess protocol and the JSON Lines file use this same record.
#[derive(Deserialize, Serialize)]
#[serde(try_from = "Vec<String>")]
struct Sentence(Vec<String>);

impl TryFrom<Vec<String>> for Sentence {
    type Error = &'static str;

    fn try_from(tokens: Vec<String>) -> Result<Self, Self::Error> {
        if tokens.is_empty() || tokens.iter().any(String::is_empty) {
            return Err("a sentence must contain one or more non-empty tokens");
        }
        Ok(Self(tokens))
    }
}

/// Unfinished output lives in a temporary file until the worker exits successfully.
pub(super) struct PendingCorpus<'a> {
    cache: &'a Path,
    file: NamedTempFile,
    totals: Totals,
    pub(super) blocks: u64,
}

impl<'a> PendingCorpus<'a> {
    /// Write intermediate results to file
    pub(super) fn capture(cache: &'a Path, reader: impl BufRead) -> Result<Self> {
        let mut file = NamedTempFile::new_in(cache)?;
        let mut totals = Totals::default();
        let mut encoder = zstd::Encoder::new(BufWriter::new(file.as_file_mut()), 3)?;
        encoder.include_checksum(true)?;
        let blocks = save_sentences(reader, &mut encoder, &mut totals)?;
        encoder.finish()?.flush()?;
        Ok(Self {
            cache,
            file,
            totals,
            blocks,
        })
    }

    /// Publish the entire file
    pub(super) fn publish(self, source: SourceMetadata) -> Result<Corpus> {
        let metadata = CorpusMetadata {
            source,
            segmentation: Segmentation::current(),
            sentences: self.totals.sentences,
            tokens: self.totals.tokens,
            sha1: sha1_file(self.file.path())?,
        };
        let path = self.cache.join("segmented.jsonl.zst");
        let mut sidecar = NamedTempFile::new_in(self.cache)?;
        serde_json::to_writer_pretty(&mut sidecar, &metadata)?;
        writeln!(sidecar)?;
        // A failed metadata rename must not discard a previously usable corpus.
        // Stage in the same directory so each individual rename is atomic.
        let backup = tempfile::tempdir_in(self.cache)?;
        let previous = backup.path().join("previous");
        if path.is_file() {
            fs::hard_link(&path, &previous)?;
        }
        self.file.persist(&path)?;
        if let Err(error) = sidecar.persist(manifest(&path)) {
            if previous.exists() {
                fs::rename(&previous, &path)?;
            } else {
                fs::remove_file(&path)?;
            }
            return Err(error.into());
        }
        Ok(Corpus { path, metadata })
    }
}

#[derive(Default)]
struct Totals {
    sentences: u64,
    tokens: u64,
}

fn save_sentences(reader: impl BufRead, mut out: impl Write, totals: &mut Totals) -> Result<u64> {
    let mut blocks = 0;
    for line in reader.lines() {
        blocks += 1;
        let sentences: Vec<Sentence> = serde_json::from_str(&line?)
            .with_context(|| format!("invalid CoreNLP output for block {blocks}"))?;
        ensure!(
            !sentences.is_empty(),
            "CoreNLP returned no tokens for block {blocks}"
        );
        for words in sentences {
            serde_json::to_writer(&mut out, &words)?;
            writeln!(out)?;
            totals.sentences += 1;
            totals.tokens += words.0.len() as u64;
        }
        if blocks % 100_000 == 0 {
            eprintln!(
                "Segmented {blocks} blocks ({} sentences, {} tokens)",
                totals.sentences, totals.tokens
            );
        }
    }
    Ok(blocks)
}
