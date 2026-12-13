use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use wikrs::diag::Severity;
use zhconv::{Variant, zhconv_mw};

use crate::count::{CountError, HanCounter, unicode_version};
use crate::download::{DownloadError, DownloadManifest, load_manifest, sha1_file};
use crate::paths::temporary_path;

#[derive(Debug, Clone)]
pub struct ProcessRequest {
    pub input: PathBuf,
    pub output: PathBuf,
    pub metadata: PathBuf,
    pub source: Option<DownloadManifest>,
    pub generated_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SourceMetadata {
    pub dump_url: Option<String>,
    pub dump_date: Option<String>,
    pub size_bytes: u64,
    pub sha1: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProcessingStats {
    pub pages_seen: u64,
    pub article_pages_processed: u64,
    pub redirects_skipped: u64,
    pub non_main_namespace_pages_skipped: u64,
    pub diagnostic_events: u64,
    pub pages_with_warnings: u64,
    pub pages_with_unsupported_markup: u64,
    pub pages_with_parser_errors: u64,
    pub total_han_characters: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DatasetMetadata {
    pub schema_version: u32,
    pub generated_at: String,
    pub tool: ToolMetadata,
    pub unicode_version: String,
    pub source: SourceMetadata,
    pub corpus: CorpusMetadata,
    pub normalization: NormalizationMetadata,
    pub counting: CountingMetadata,
    pub statistics: ProcessingStats,
    pub output: OutputMetadata,
    pub licensing: LicensingMetadata,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ToolMetadata {
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CorpusMetadata {
    pub project: String,
    pub namespace: i32,
    pub revisions: String,
    pub redirects: String,
    pub text_model: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NormalizationMetadata {
    pub target: String,
    pub conversion_tables: String,
    pub source_sentence_filtering: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CountingMetadata {
    pub character_definition: String,
    pub denominator: String,
    pub iteration_marks: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OutputMetadata {
    pub path: String,
    pub rows: u64,
    pub sha1: String,
    pub columns: Vec<String>,
    pub sort: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LicensingMetadata {
    pub dataset: String,
    pub source_text: String,
    pub notice: String,
}

impl LicensingMetadata {
    pub(crate) fn aggregate_counts() -> Self {
        Self {
            dataset: "CC0-1.0, to the extent rights are held by the dataset producer".to_owned(),
            source_text: "Wikimedia text is generally CC BY-SA 4.0 and GFDL; exceptions may apply"
                .to_owned(),
            notice: "Computed factual statistics only; Wikimedia prose is neither redistributed nor relicensed"
                .to_owned(),
        }
    }
}

#[derive(Debug, Error)]
pub enum ProcessError {
    #[error("failed to open Wikimedia dump {path}: {source}")]
    OpenDump {
        path: PathBuf,
        #[source]
        source: anyhow::Error,
    },
    #[error("failed while streaming Wikimedia dump {path}: {source}")]
    ReadDump {
        path: PathBuf,
        #[source]
        source: anyhow::Error,
    },
    #[error(transparent)]
    Count(#[from] CountError),
    #[error(transparent)]
    Download(#[from] DownloadError),
    #[error("I/O error for {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("failed to stream article text to CoreNLP: {0}")]
    Segment(#[source] io::Error),
    #[error("failed to serialize metadata: {0}")]
    MetadataJson(#[from] serde_json::Error),
    #[error("download manifest size {manifest_size} does not match input size {input_size}")]
    ManifestSizeMismatch { manifest_size: u64, input_size: u64 },
    #[error("download manifest SHA-1 {manifest_sha1} does not match input SHA-1 {input_sha1}")]
    ManifestChecksumMismatch {
        manifest_sha1: String,
        input_sha1: String,
    },
}

pub fn process_dump(request: &ProcessRequest) -> Result<DatasetMetadata, ProcessError> {
    let source = source_metadata(&request.input, request.source.as_ref())?;
    let mut counter = HanCounter::default();
    let stats = visit_prose(&request.input, |prose| Ok(counter.count_text(prose)?))?;
    write_characters(request, source, stats, counter)
}

pub(crate) fn visit_prose(
    input: &Path,
    mut visit: impl FnMut(&str) -> Result<(), ProcessError>,
) -> Result<ProcessingStats, ProcessError> {
    let mut pages = wikrs::dump::open(input).map_err(|source| ProcessError::OpenDump {
        path: input.to_owned(),
        source,
    })?;
    let mut stats = ProcessingStats::default();

    for page in &mut pages {
        let page = page.map_err(|source| ProcessError::ReadDump {
            path: input.to_owned(),
            source,
        })?;
        stats.pages_seen = checked_increment(stats.pages_seen)?;
        if page.namespace != 0 {
            stats.non_main_namespace_pages_skipped =
                checked_increment(stats.non_main_namespace_pages_skipped)?;
            continue;
        }
        if page.redirect {
            stats.redirects_skipped = checked_increment(stats.redirects_skipped)?;
            continue;
        }

        let normalized = zhconv_mw(&page.text, Variant::ZhCN);
        let parsed = wikrs::parser::parse(&normalized);
        stats.diagnostic_events = stats
            .diagnostic_events
            .checked_add(parsed.diagnostics.len() as u64)
            .ok_or(CountError::Overflow)?;
        if parsed
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == Severity::Warning)
        {
            stats.pages_with_warnings = checked_increment(stats.pages_with_warnings)?;
        }
        if parsed
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == Severity::Unsupported)
        {
            stats.pages_with_unsupported_markup =
                checked_increment(stats.pages_with_unsupported_markup)?;
        }
        if parsed
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == Severity::Error)
        {
            stats.pages_with_parser_errors = checked_increment(stats.pages_with_parser_errors)?;
        }

        let prose = wikrs::render::plain(&parsed.nodes);
        visit(&prose)?;
        stats.article_pages_processed = checked_increment(stats.article_pages_processed)?;
    }

    Ok(stats)
}

pub(crate) fn write_characters(
    request: &ProcessRequest,
    source_metadata: SourceMetadata,
    mut stats: ProcessingStats,
    counter: HanCounter,
) -> Result<DatasetMetadata, ProcessError> {
    stats.total_han_characters = counter.total();
    let rows = counter.rows();
    write_tsv(
        &request.output,
        "character",
        rows.iter()
            .map(|r| (r.character, r.raw_count, r.count_per_million)),
    )?;

    let metadata = define_metadata(request, source_metadata, stats, rows.len())?;
    write_json(&request.metadata, &metadata)?;
    Ok(metadata)
}

fn define_metadata(
    request: &ProcessRequest,
    source_metadata: SourceMetadata,
    stats: ProcessingStats,
    nrows: usize,
) -> Result<DatasetMetadata, ProcessError> {
    let output_sha1 = sha1_file(&request.output)?;
    let metadata = DatasetMetadata {
        schema_version: 1,
        generated_at: request
            .generated_at
            .clone()
            .unwrap_or_else(|| jiff::Timestamp::now().to_string()),
        tool: ToolMetadata {
            name: env!("CARGO_PKG_NAME").to_owned(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
        },
        unicode_version: unicode_version(),
        source: source_metadata,
        corpus: CorpusMetadata {
            project: "Chinese Wikipedia (zhwiki)".to_owned(),
            namespace: 0,
            revisions: "current revision only".to_owned(),
            redirects: "excluded".to_owned(),
            text_model: "clean prose; templates, references, and source markup are not counted"
                .to_owned(),
        },
        normalization: NormalizationMetadata {
            target: "zh-CN (mainland simplified Chinese)".to_owned(),
            conversion_tables:
                "OpenCC-derived Apache-2.0 tables plus page-local MediaWiki conversion rules"
                    .to_owned(),
            source_sentence_filtering: false,
        },
        counting: CountingMetadata {
            character_definition:
                "Unicode Script=Han, excluding iteration marks as independent rows".to_owned(),
            denominator: "all emitted Han occurrences after iteration-mark expansion".to_owned(),
            iteration_marks: ["U+3005", "U+303B", "U+16FE3"].map(str::to_owned).to_vec(),
        },
        statistics: stats,
        output: OutputMetadata {
            path: request.output.display().to_string(),
            rows: nrows as u64,
            sha1: output_sha1,
            columns: ["character", "raw_count", "count_per_million"]
                .map(str::to_owned)
                .to_vec(),
            sort: "raw_count descending, then Unicode scalar value ascending".to_owned(),
        },
        licensing: LicensingMetadata::aggregate_counts(),
    };
    Ok(metadata)
}

pub fn default_metadata_path(output: &Path) -> PathBuf {
    let stem = output
        .file_stem()
        .unwrap_or(output.as_os_str())
        .to_string_lossy();
    output.with_file_name(format!("{stem}.metadata.json"))
}

pub(crate) fn source_metadata(
    input: &Path,
    source: Option<&DownloadManifest>,
) -> Result<SourceMetadata, ProcessError> {
    let input_size = fs::metadata(input)
        .map_err(|source| io_error(input, source))?
        .len();
    let manifest = match source {
        Some(manifest) => Some(manifest.clone()),
        None => load_manifest(input)?,
    };
    if let Some(manifest) = manifest {
        if manifest.size != input_size {
            return Err(ProcessError::ManifestSizeMismatch {
                manifest_size: manifest.size,
                input_size,
            });
        }
        let input_sha1 = sha1_file(input)?;
        if !manifest.sha1.eq_ignore_ascii_case(&input_sha1) {
            return Err(ProcessError::ManifestChecksumMismatch {
                manifest_sha1: manifest.sha1,
                input_sha1,
            });
        }
        Ok(SourceMetadata {
            dump_url: Some(manifest.url),
            dump_date: Some(manifest.date),
            size_bytes: manifest.size,
            sha1: input_sha1,
        })
    } else {
        Ok(SourceMetadata {
            dump_url: None,
            dump_date: infer_dump_date(input),
            size_bytes: input_size,
            sha1: sha1_file(input)?,
        })
    }
}

fn infer_dump_date(path: &Path) -> Option<String> {
    path.file_name()?
        .to_string_lossy()
        .split('-')
        .find(|part| part.len() == 8 && part.bytes().all(|byte| byte.is_ascii_digit()))
        .map(str::to_owned)
}

pub(crate) fn write_tsv<T: std::fmt::Display>(
    path: &Path,
    column: &str,
    rows: impl IntoIterator<Item = (T, u64, f64)>,
) -> Result<(), ProcessError> {
    create_parent(path)?;
    let temporary = temporary_path(path);
    let file = File::create(&temporary).map_err(|source| io_error(&temporary, source))?;
    let mut writer = BufWriter::new(file);
    writeln!(writer, "{column}\traw_count\tcount_per_million")
        .map_err(|source| io_error(&temporary, source))?;
    for (key, count, per_million) in rows {
        writeln!(writer, "{key}\t{count}\t{per_million:.6}")
            .map_err(|source| io_error(&temporary, source))?;
    }
    writer
        .flush()
        .map_err(|source| io_error(&temporary, source))?;
    drop(writer);
    fs::rename(&temporary, path).map_err(|source| io_error(path, source))
}

pub(crate) fn write_json(path: &Path, metadata: &impl Serialize) -> Result<(), ProcessError> {
    create_parent(path)?;
    let temporary = temporary_path(path);
    let mut contents = serde_json::to_vec_pretty(metadata)?;
    contents.push(b'\n');
    let mut file = File::create(&temporary).map_err(|source| io_error(&temporary, source))?;
    file.write_all(&contents)
        .map_err(|source| io_error(&temporary, source))?;
    file.flush()
        .map_err(|source| io_error(&temporary, source))?;
    fs::rename(&temporary, path).map_err(|source| io_error(path, source))
}

fn checked_increment(value: u64) -> Result<u64, CountError> {
    value.checked_add(1).ok_or(CountError::Overflow)
}

fn create_parent(path: &Path) -> Result<(), ProcessError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|source| io_error(parent, source))?;
    }
    Ok(())
}

fn io_error(path: impl Into<PathBuf>, source: io::Error) -> ProcessError {
    ProcessError::Io {
        path: path.into(),
        source,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn infers_a_dump_date_from_an_official_filename() {
        assert_eq!(
            infer_dump_date(Path::new("zhwiki-20260901-pages-articles.xml.bz2")),
            Some("20260901".to_owned())
        );
    }

    #[test]
    fn metadata_path_replaces_the_tsv_extension() {
        assert_eq!(
            default_metadata_path(Path::new("data/frequency.tsv")),
            Path::new("data/frequency.metadata.json")
        );
    }
}
