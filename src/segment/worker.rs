//! Run segmentation on the corpus
use std::fs;
use std::io::{BufReader, BufWriter, Write};
use std::path::Path;
use std::process::{ChildStdin, Command, Stdio};
use std::thread;

use anyhow::{Context, Result, ensure};
use tempfile::tempdir;

use super::{corpus::PendingCorpus, dependencies};
use crate::process::ProcessError;

const WORKER: &str = include_str!("Segment.java");

/// Writes the output of the CoreNLP segmentation
pub(super) struct Input<W> {
    writer: W,
    blocks: u64,
}

impl<W: Write> Input<W> {
    pub(super) fn send(&mut self, prose: &str) -> Result<(), ProcessError> {
        // The renderer separates list items and headings with newlines and table cells with tabs.
        let blocks = prose
            .split(['\n', '\r', '\t', '\u{2028}', '\u{2029}'])
            .map(|line| line.trim_matches(|c: char| c.is_whitespace() || c.is_control()))
            .filter(|line| !line.is_empty());
        for block in blocks {
            writeln!(self.writer, "{block}").map_err(ProcessError::Segment)?;
            self.blocks += 1;
        }
        Ok(())
    }
}

type Pipe = Input<BufWriter<ChildStdin>>;

/// Perform word segmentation of the corpus using CoreNLP
pub(super) fn run<T>(
    cache: &Path,
    feed: impl FnOnce(&mut Pipe) -> Result<T>,
) -> Result<(PendingCorpus<'_>, T)> {
    let classpath = dependencies::classpath(cache)?;
    let dir = tempdir()?;
    let source = dir.path().join("Segment.java");
    fs::write(&source, WORKER)?;
    let mut command = Command::new("java");
    command
        .args(["-Xmx6g", "-Xss8m", "-Dfile.encoding=UTF-8", "-cp"])
        .arg(classpath)
        .arg(source);
    stream(cache, &mut command, feed)
}

/// Stream the output of CoreNLP CRF to file
fn stream<'a, T>(
    cache: &'a Path,
    command: &mut Command,
    feed: impl FnOnce(&mut Pipe) -> Result<T>,
) -> Result<(PendingCorpus<'a>, T)> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .context("starting CoreNLP requires a Java 11+ JDK on PATH")?;
    let mut input = Input {
        writer: BufWriter::new(child.stdin.take().unwrap()),
        blocks: 0,
    };
    let output = BufReader::new(child.stdout.take().unwrap());
    // Both pipes must drain concurrently, including during shutdown.
    let (sent, received) = thread::scope(|scope| {
        let reader = scope.spawn(move || PendingCorpus::capture(cache, output));
        let sent = feed(&mut input).and_then(|value| {
            input.writer.flush()?;
            Ok((value, input.blocks))
        });
        drop(input);
        (sent, reader.join())
    });
    let status = child.wait()?;
    let pending = received.map_err(|_| anyhow::anyhow!("CoreNLP output thread panicked"))??;
    ensure!(
        status.success(),
        "CoreNLP exited with {status} (requires a Java 11+ JDK)"
    );
    let (value, blocks) = sent?;
    ensure!(
        pending.blocks == blocks,
        "CoreNLP returned {} responses for {blocks} blocks",
        pending.blocks
    );
    Ok((pending, value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_fragment_boundaries_and_skips_blank_input() {
        let mut input = Input {
            writer: Vec::new(),
            blocks: 0,
        };
        input
            .send(" 地理\n\n 北京。它是首都。\r\n\t列一\t列二\u{2028}末尾")
            .unwrap();
        input.send("下篇").unwrap();
        assert_eq!(input.blocks, 6);
        assert_eq!(
            input.writer,
            "地理\n北京。它是首都。\n列一\n列二\n末尾\n下篇\n".as_bytes()
        );
    }

    #[cfg(unix)]
    #[test]
    fn rejects_missing_responses_and_nonzero_exits() {
        let dir = tempdir().unwrap();
        for script in [
            "cat >/dev/null",
            r#"cat >/dev/null; echo '[["中文"]]'; exit 1"#,
        ] {
            let mut command = Command::new("sh");
            command.args(["-c", script]);
            let result = stream(dir.path(), &mut command, |input| Ok(input.send("中文")?));
            assert!(result.is_err());
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
        }
    }
}
