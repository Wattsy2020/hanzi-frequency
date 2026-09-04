use std::error::Error;
use std::path::{Path, PathBuf};

use clap::{Parser, Subcommand};
use hanzi_frequency::download::Downloader;
use hanzi_frequency::process::{ProcessRequest, default_metadata_path, process_dump};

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
        /// Directory for the downloaded multi-gigabyte dump.
        #[arg(long, default_value = ".cache/hanzi-frequency")]
        cache_dir: PathBuf,
    },
    /// Process a local pages-articles XML or XML.bz2 dump.
    Process {
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        output: PathBuf,
        /// Metadata path; defaults to OUTPUT with `.metadata.json`.
        #[arg(long)]
        metadata: Option<PathBuf>,
    },
    /// Download and process an official dump in one reproducible run.
    Run {
        /// Operator contact required by Wikimedia's User-Agent policy.
        #[arg(long, env = "WIKIMEDIA_CONTACT")]
        contact: String,
        /// Exact dump date (YYYYMMDD); defaults to the latest completed dump.
        #[arg(long)]
        date: Option<String>,
        #[arg(long, default_value = ".cache/hanzi-frequency")]
        cache_dir: PathBuf,
        #[arg(long, default_value = "data/hanzi-frequency.tsv")]
        output: PathBuf,
        /// Metadata path; defaults to OUTPUT with `.metadata.json`.
        #[arg(long)]
        metadata: Option<PathBuf>,
    },
}

fn main() -> Result<(), Box<dyn Error>> {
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
        } => process(input, output, metadata)?,
        Command::Run {
            contact,
            date,
            cache_dir,
            output,
            metadata,
        } => {
            let input = download(&contact, date.as_deref(), &cache_dir)?;
            process(input, output, metadata)?
        }
    }
    Ok(())
}

fn download(
    contact: &str,
    date: Option<&str>,
    cache_dir: &Path,
) -> Result<PathBuf, Box<dyn Error>> {
    let downloader = Downloader::new(contact)?;
    let dump = downloader.resolve(date)?;
    eprintln!(
        "Downloading zhwiki {} ({} bytes) from {}",
        dump.date, dump.size, dump.url
    );
    Ok(downloader.download(&dump, cache_dir)?)
}

fn process(
    input: PathBuf,
    output: PathBuf,
    metadata: Option<PathBuf>,
) -> Result<(), Box<dyn Error>> {
    let metadata_path = metadata.unwrap_or_else(|| default_metadata_path(&output));
    let result = process_dump(&ProcessRequest {
        input,
        output,
        metadata: metadata_path,
        source: None,
        generated_at: None,
    })?;
    print_summary(&result);
    Ok(())
}

fn print_summary(metadata: &hanzi_frequency::process::DatasetMetadata) {
    eprintln!(
        "Processed {} articles and {} Han occurrences into {} rows (SHA-1 {})",
        metadata.statistics.article_pages_processed,
        metadata.statistics.total_han_characters,
        metadata.output.rows,
        metadata.output.sha1
    );
}
