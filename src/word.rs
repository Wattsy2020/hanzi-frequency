//! Word frequencies are calculated exclusively from the finished token stream.
mod rules;
mod variants;

pub(crate) use rules::skip_record;
use std::path::Path;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::count::{Frequencies, unicode_version};
use crate::download::sha1_file;
use crate::process::{self, LicensingMetadata, OutputMetadata, ToolMetadata};
use crate::segment::{Corpus, CorpusMetadata};

#[derive(Serialize, Deserialize, Debug)]
pub struct WordMetadata {
    pub schema_version: u32,
    pub generated_at: String,
    pub tool: ToolMetadata,
    pub unicode_version: String,
    pub corpus: CorpusMetadata,
    pub counting: String,
    pub eligible_tokens: u64,
    pub omitted_singletons: u64,
    pub output: OutputMetadata,
    pub licensing: LicensingMetadata,
}

pub fn count_words(corpus: &Corpus, output: &Path, metadata_path: &Path) -> Result<WordMetadata> {
    let mut words = Frequencies::default();
    corpus.visit(|_, sentence| {
        if !skip_record(&sentence) {
            for token in sentence.into_iter().filter(|word| rules::eligible(word)) {
                words.increment(token)?;
            }
        }
        Ok(())
    })?;
    variants::merge(&mut words);
    let rows = words.ranked(2);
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
        counting: concat!(
            "Skip standalone 参考文献, 参考资料, 外部链接 and 外部连结 headings and rows with an initial | token and a later || separator. ",
            "Count whole Han tokens without iteration marks, CJK or Kangxi radicals, or runs of eight consecutive ascending code points. ",
            "Merge observed whole-word spellings using OpenCC phrase tables from zhconv 0.4.1 and src/word/exceptions.tsv. ",
            "Omit singletons from the TSV but include them in the per-million denominator."
        ).into(),
        eligible_tokens: words.total(),
        omitted_singletons: words.distinct() as u64 - nrows,
        output: OutputMetadata {
            path: output.display().to_string(),
            rows: nrows,
            sha1: sha1_file(output)?,
            columns: ["word", "raw_count", "count_per_million"]
                .map(str::to_owned)
                .to_vec(),
            sort: "raw_count descending, then Unicode scalar sequence ascending".into(),
        },
        licensing: LicensingMetadata::aggregate_counts(),
    };
    process::write_json(metadata_path, &metadata)?;
    Ok(metadata)
}
