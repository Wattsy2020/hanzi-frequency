//! Generate one reusable, verified, compressed corpus of tokenized sentences.
mod corpus;
mod dependencies;
mod worker;

use std::path::Path;

use anyhow::Result;

use crate::count::HanCounter;
use crate::process::{
    self, DatasetMetadata, ProcessError, ProcessRequest, ProcessingStats, SourceMetadata,
};
use corpus::cached;
pub use corpus::{Corpus, CorpusMetadata, Segmentation};
pub(crate) use dependencies::classpath;

/// Segment a local dump independently of character counting.
pub fn segment_dump(input: &Path, cache: &Path) -> Result<Corpus> {
    let source = process::source_metadata(input, None)?;
    if let Some(corpus) = cached(cache, &source) {
        return Ok(corpus);
    }
    let (corpus, _) = build(input, cache, source, |_| Ok(()))?;
    Ok(corpus)
}

/// A fresh full run shares the expensive dump parsing pass between both datasets.
pub fn process_with_corpus(
    request: &ProcessRequest,
    cache: &Path,
) -> Result<(DatasetMetadata, Corpus)> {
    let source = process::source_metadata(&request.input, request.source.as_ref())?;
    let mut counter = HanCounter::default();
    let count = |text: &str| Ok(counter.count_text(text)?);
    let (corpus, stats) = if let Some(corpus) = cached(cache, &source) {
        (corpus, process::visit_prose(&request.input, count)?)
    } else {
        build(&request.input, cache, source.clone(), count)?
    };
    Ok((
        process::write_characters(request, source, stats, counter)?,
        corpus,
    ))
}

fn build(
    input: &Path,
    cache: &Path,
    source: SourceMetadata,
    mut visit: impl FnMut(&str) -> Result<(), ProcessError>,
) -> Result<(Corpus, ProcessingStats)> {
    let (pending, stats) = worker::run(cache, |worker| {
        Ok(process::visit_prose(input, |text| {
            visit(text)?;
            worker.send(text)
        })?)
    })?;
    Ok((pending.publish(source)?, stats))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) use tests::corpus as test_corpus;
