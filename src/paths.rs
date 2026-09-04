use std::path::{Path, PathBuf};

pub fn manifest_path(dump_path: &Path) -> PathBuf {
    add_extension(dump_path, ".download.json")
}

/// The path of the file containing the partially downloaded dump
pub fn partial_path(final_path: &Path) -> PathBuf {
    add_extension(final_path, ".part")
}

pub fn temporary_path(path: &Path) -> PathBuf {
    add_extension(path, &format!(".{}.tmp", std::process::id()))
}

fn add_extension(path: &Path, ext: &str) -> PathBuf {
    let mut path = path.as_os_str().to_owned();
    path.push(ext);
    PathBuf::from(path)
}
