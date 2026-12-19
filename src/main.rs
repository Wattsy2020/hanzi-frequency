use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use hanzi_frequency::download::Downloader;
use hanzi_frequency::process::{
    DatasetMetadata, ProcessRequest, default_metadata_path, process_dump,
};
use hanzi_frequency::segment::{Corpus, process_with_corpus, segment_dump};
use hanzi_frequency::word::count_words;

#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Resolve and download an official Chinese Wikipedia article dump.
    Download {
        /// Operator contact required by Wikimedia's User-Agent policy.
        #[arg(long, env = "WIKIMEDIA_CONTACT")]
        contact: String,
        /// Exact dump date (YYYYMMDD); defaults to the latest completed dump.
        #[arg(long)]
        date: Option<String>,
        #[arg(long, default_value = ".cache/hanzi-frequency")]
        cache_dir: PathBuf,
    },
    /// Count characters in a local pages-articles XML or XML.bz2 dump.
    Process {
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        output: PathBuf,
        #[arg(long)]
        metadata: Option<PathBuf>,
    },
    /// Segment a local dump or reuse the verified corpus in the cache.
    Segment {
        #[arg(long)]
        input: PathBuf,
        #[arg(long, default_value = ".cache/hanzi-frequency")]
        cache_dir: PathBuf,
    },
    /// Count words from a saved corpus and its metadata without Java.
    CountWords {
        #[arg(long, default_value = ".cache/hanzi-frequency/segmented.jsonl.zst")]
        input: PathBuf,
        #[arg(long, default_value = "data/word-frequency.tsv")]
        output: PathBuf,
        #[arg(long)]
        metadata: Option<PathBuf>,
    },
    /// Select local example sentences using the two frequency tables and cached tokens.
    Examples {
        #[arg(long, default_value = ".cache/hanzi-frequency")]
        cache_dir: PathBuf,
        #[arg(long, default_value = "data")]
        data_dir: PathBuf,
    },
    /// Generate character and word frequencies from one Wikipedia snapshot.
    Run {
        /// Use a local dump instead of contacting Wikimedia.
        #[arg(long, conflicts_with = "date")]
        input: Option<PathBuf>,
        /// Operator contact required for online downloads.
        #[arg(long, env = "WIKIMEDIA_CONTACT", required_unless_present = "input")]
        contact: Option<String>,
        /// Exact dump date (YYYYMMDD); defaults to the latest completed dump.
        #[arg(long)]
        date: Option<String>,
        #[arg(long, default_value = ".cache/hanzi-frequency")]
        cache_dir: PathBuf,
        /// Character TSV.
        #[arg(long, default_value = "data/hanzi-frequency.tsv")]
        output: PathBuf,
        /// Character metadata; defaults to OUTPUT with .metadata.json.
        #[arg(long)]
        metadata: Option<PathBuf>,
        /// Defaults to word-frequency.tsv alongside the character TSV.
        #[arg(long)]
        word_output: Option<PathBuf>,
    },
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Download {
            contact,
            date,
            cache_dir,
        } => {
            let path = download(&contact, date.as_deref(), &cache_dir)?;
            println!("{}", path.display());
        }
        Command::Process {
            input,
            output,
            metadata,
        } => {
            let request = request(input, output, metadata);
            distinct_paths(&[&request.input, &request.output, &request.metadata])?;
            print_summary(&process_dump(&request)?);
        }
        Command::Segment { input, cache_dir } => {
            let corpus = segment_dump(&input, &cache_dir)?;
            println!("{}", corpus.path().display());
        }
        Command::CountWords {
            input,
            output,
            metadata,
        } => {
            words(&Corpus::open(&input)?, &output, metadata)?;
        }
        Command::Examples {
            cache_dir,
            data_dir,
        } => {
            let stats = hanzi_frequency::examples::generate(&cache_dir, &data_dir)?;
            let total: usize = stats.counts.iter().sum();
            let rows: usize = stats
                .counts
                .iter()
                .enumerate()
                .map(|(n, count)| n * count)
                .sum();
            eprintln!(
                "Wrote {rows} examples covering {}/{total} characters",
                total - stats.counts[0]
            );
            eprintln!(
                "Characters with 0 to 5 examples respectively: {:?}",
                stats.counts
            );
            eprintln!(
                "No listed word: {}. No suitable sentence: {}. Proper noun fallback: {} characters. Rarer context: {} sentences.",
                stats.missing_words,
                stats.counts[0] - stats.missing_words,
                stats.names,
                stats.rarer
            );
            println!("{}", cache_dir.join("examples.tsv").display());
        }
        Command::Run {
            input,
            contact,
            date,
            cache_dir,
            output,
            metadata,
            word_output,
        } => {
            let input = match input {
                Some(path) => path,
                None => download(
                    &contact.context("a Wikimedia contact is required")?,
                    date.as_deref(),
                    &cache_dir,
                )?,
            };
            let word_output =
                word_output.unwrap_or_else(|| output.with_file_name("word-frequency.tsv"));
            let request = request(input, output, metadata);
            distinct_paths(&[
                &request.input,
                &request.output,
                &request.metadata,
                &word_output,
                &default_metadata_path(&word_output),
                &cache_dir.join("segmented.jsonl.zst"),
                &cache_dir.join("segmented.metadata.json"),
            ])?;
            let (characters, corpus) = process_with_corpus(&request, &cache_dir)?;
            print_summary(&characters);
            words(&corpus, &word_output, None)?;
        }
    }
    Ok(())
}

fn distinct_paths(paths: &[&Path]) -> Result<()> {
    let mut seen = HashSet::new();
    for path in paths {
        ensure!(
            seen.insert(std::path::absolute(path)?),
            "input and output files need distinct paths: {}",
            path.display()
        );
    }
    Ok(())
}

fn download(contact: &str, date: Option<&str>, cache_dir: &Path) -> Result<PathBuf> {
    let downloader = Downloader::new(contact)?;
    let dump = downloader.resolve(date)?;
    eprintln!(
        "Downloading zhwiki {} ({} bytes) from {}",
        dump.date, dump.size, dump.url
    );
    Ok(downloader.download(&dump, cache_dir)?)
}

fn request(input: PathBuf, output: PathBuf, metadata: Option<PathBuf>) -> ProcessRequest {
    ProcessRequest {
        input,
        metadata: metadata.unwrap_or_else(|| default_metadata_path(&output)),
        output,
        source: None,
        generated_at: None,
    }
}

fn words(corpus: &Corpus, output: &Path, metadata: Option<PathBuf>) -> Result<()> {
    let metadata = metadata.unwrap_or_else(|| default_metadata_path(output));
    distinct_paths(&[corpus.path(), &corpus.metadata_path(), output, &metadata])?;
    let result = count_words(corpus, output, &metadata)?;
    eprintln!(
        "Counted {} eligible tokens into {} word rows (SHA-1 {})",
        result.eligible_tokens, result.output.rows, result.output.sha1
    );
    Ok(())
}

fn print_summary(metadata: &DatasetMetadata) {
    eprintln!(
        "Processed {} articles and {} Han occurrences into {} rows (SHA-1 {})",
        metadata.statistics.article_pages_processed,
        metadata.statistics.total_han_characters,
        metadata.output.rows,
        metadata.output.sha1
    );
}
