use super::{download_archive, Release};
use anyhow::{ensure, Context, Result};
use reqwest::blocking::Client;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Cursor, Read},
    path::Path,
};
use tempfile::NamedTempFile;
use zip::ZipArchive;

// Preserve the complete official archive, including LibMP and dependency license notices.
const RELEASE: Release = Release {
    tool: "LibMP",
    version: "1.1-08102026a",
    repository: "Roblox/libmp",
    tag: "latest",
    asset: "LibMP-Luau-JS-Python-CSharp-Go-Cpp-08102026a.zip",
    sha256: "6e8ebe95583620b05cc60dc73db14b5d0c1c5987a74aac024909771583594fdd",
};
const LOCAL: &str = "LibMP-08102026a.zip";
const JS_HASH: &str = "2c4804a1803580c7f4a6d0f3e90f1aeb5cfa3bd953ccb931b07efc4d045749b7";

fn archive(bin: &Path) -> Result<Option<Vec<u8>>> {
    let path = bin.join(LOCAL);
    let meta = match fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    ensure!(
        meta.is_file() && !meta.file_type().is_symlink(),
        "expected a regular LibMP archive: {}",
        path.display()
    );
    if meta.len() != 1534844 {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(1534845)
        .read_to_end(&mut bytes)?;
    Ok((hex::encode(Sha256::digest(&bytes)) == RELEASE.sha256).then_some(bytes))
}

pub(super) fn present(bin: &Path) -> Result<bool> {
    Ok(archive(bin)?.is_some())
}

pub(super) fn install(client: &Client, bin: &Path) -> Result<()> {
    let source = download_archive(client, RELEASE)?;
    let mut staged = NamedTempFile::new_in(bin)?;
    std::io::copy(&mut source.reopen()?, staged.as_file_mut())?;
    staged.as_file().sync_all()?;
    staged.persist(bin.join(LOCAL)).map_err(|e| e.error)?;
    println!("toolchain|INSTALLED|LibMP|{}", RELEASE.version);
    Ok(())
}

pub(crate) fn pinned_libmp_js() -> Result<Vec<u8>> {
    let bin = crate::gates::harness_root().join("tools/bin");
    let bytes = archive(&bin)?.context(
        "pinned Roblox LibMP 1.1 is unavailable; run harness setup to install the toolchain",
    )?;
    let mut archive = ZipArchive::new(Cursor::new(bytes))?;
    let mut script = Vec::new();
    archive
        .by_name("libmp-all-languages/javascript/LibMP.js")?
        .take(512 * 1024)
        .read_to_end(&mut script)?;
    ensure!(
        hex::encode(Sha256::digest(&script)) == JS_HASH,
        "LibMP JavaScript reader failed integrity check"
    );
    Ok(script)
}
