use std::fs;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, ensure};

use crate::segment;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Usage {
    Ordinary,
    Name,
}

pub(super) type Request<'a> = (&'a str, &'a str);
pub(super) type Classify<'a> = dyn FnMut(&[Request<'_>]) -> Result<Vec<Usage>> + 'a;

/// Keep one model loaded across rounds. The worker reads a whole batch before
/// replying with one tag per request, so neither pipe needs a background thread.
pub(super) fn with_tagger<T>(
    cache: &Path,
    run: impl FnOnce(&mut Classify<'_>) -> Result<T>,
) -> Result<T> {
    let dir = tempfile::tempdir()?;
    let source = dir.path().join("Tag.java");
    fs::write(&source, include_str!("Tag.java"))?;
    let mut child = Command::new("java")
        .args([
            "-Xmx2g",
            "-Dfile.encoding=UTF-8",
            "-Djava.util.concurrent.ForkJoinPool.common.parallelism=8",
            "-cp",
        ])
        .arg(segment::classpath(cache)?)
        .arg(source)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .context("starting the Chinese POS tagger requires a Java 11+ JDK on PATH")?;
    let mut input = BufWriter::new(child.stdin.take().unwrap());
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let result = run(&mut |requests| {
        let mut tags = Vec::with_capacity(requests.len());
        for batch in requests.chunks(512) {
            for (word, sentence) in batch {
                writeln!(input, "{word}\t{sentence}")?;
            }
            writeln!(input)?;
            input.flush()?;
            let mut reply = String::new();
            output.read_line(&mut reply)?;
            let reply = reply.trim_end();
            ensure!(
                reply.len() == batch.len(),
                "incomplete response from Chinese POS tagger"
            );
            for byte in reply.bytes() {
                tags.push(match byte {
                    b'N' => Usage::Name,
                    b'O' => Usage::Ordinary,
                    _ => anyhow::bail!("invalid response from Chinese POS tagger"),
                });
            }
        }
        Ok(tags)
    });
    drop(input);
    drop(output);
    let status = child.wait()?;
    ensure!(status.success(), "Chinese POS tagger exited with {status}");
    result
}
