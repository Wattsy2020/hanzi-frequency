use std::env;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;

pub(super) const VERSION: &str = "4.6.0";
const MAVEN: &str = "https://repo.maven.apache.org/maven2/edu/stanford/nlp/stanford-corenlp";

/// Supports fetching Jar files
struct Jar {
    suffix: &'static str,
    sha256: &'static str,
}

const CODE: Jar = Jar {
    suffix: "",
    sha256: "277e42b16199e22e023d6b53335b2d633cecb740e0ebc9bedb9d36baf6db5431",
};
const CHINESE: Jar = Jar {
    suffix: "-models-chinese",
    sha256: "dd27a7facb137cfe155a37dd566f3db8d0430e62bc6897cf5a38c0a418f79810",
};

pub(crate) fn classpath(cache: &Path) -> Result<OsString> {
    let dir = cache.join("corenlp");
    fs::create_dir_all(&dir)?;
    Ok(env::join_paths([CODE.fetch(&dir)?, CHINESE.fetch(&dir)?])?)
}

fn sha256(path: &Path) -> io::Result<String> {
    let mut hash = Sha256::new();
    io::copy(&mut File::open(path)?, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()))
}

impl Jar {
    /// Fetch a jar file, using cached file if present
    fn fetch(&self, dir: &Path) -> Result<PathBuf> {
        let file = format!("stanford-corenlp-{VERSION}{}.jar", self.suffix);
        let path = dir.join(&file);
        if path.try_exists()? && sha256(&path)? == self.sha256 {
            return Ok(path);
        }
        eprintln!("Downloading {file}");
        let url = format!("{MAVEN}/{VERSION}/{file}");
        let mut response = reqwest::blocking::Client::builder()
            .connect_timeout(Duration::from_secs(30))
            .timeout(Duration::from_secs(3600))
            .build()?
            .get(&url)
            .send()
            .with_context(|| format!("downloading {url}"))?
            .error_for_status()?;
        let mut temp = NamedTempFile::new_in(dir)?;
        io::copy(&mut response, temp.as_file_mut())?;
        ensure!(
            sha256(temp.path())? == self.sha256,
            "SHA-256 mismatch for {file}"
        );
        temp.persist(&path)?;
        Ok(path)
    }
}
