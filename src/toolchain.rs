use anyhow::{anyhow, bail, Context, Result};
use reqwest::blocking::Client;
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};
use tempfile::NamedTempFile;
use zip::ZipArchive;

// luau-lsp is not downloaded: session start installs the custom build from tools/luau-lsp.
const TOOLS: [&str; 1] = ["lute"];
const MAX_ARCHIVE: u64 = 32 * 1024 * 1024;
const MAX_BINARY: u64 = 128 * 1024 * 1024;

#[derive(Clone, Copy)]
struct Release {
    tool: &'static str,
    version: &'static str,
    repository: &'static str,
    tag: &'static str,
    asset: &'static str,
    sha256: &'static str,
}

fn release(
    tool: &'static str,
    version: &'static str,
    repository: &'static str,
    tag: &'static str,
    asset: &'static str,
    sha256: &'static str,
) -> Release {
    Release {
        tool,
        version,
        repository,
        tag,
        asset,
        sha256,
    }
}

fn release_for(tool: &str, os: &str, arch: &str) -> Option<Release> {
    match (tool, os, arch) {
        ("lute", "linux", "aarch64") => Some(release(
            "lute",
            "1.0.0",
            "luau-lang/lute",
            "v1.0.0",
            "lute-linux-aarch64.zip",
            "78638a2013f38e365b31272b60853eb74dc0e0e425a71d806c4930ebd004b318",
        )),
        ("lute", "linux", "x86_64") => Some(release(
            "lute",
            "1.0.0",
            "luau-lang/lute",
            "v1.0.0",
            "lute-linux-x86_64.zip",
            "de7a6dab06b21df572c49257ec24a4cf1ecd54fb854de856aa377a1188255c95",
        )),
        ("lute", "macos", "aarch64") => Some(release(
            "lute",
            "1.0.0",
            "luau-lang/lute",
            "v1.0.0",
            "lute-macos-aarch64.zip",
            "6d120b5d2804e62ab2453565e755d022bd6902307cabcd0fedb4cdcbd4251e84",
        )),
        ("lute", "windows", "x86_64") => Some(release(
            "lute",
            "1.0.0",
            "luau-lang/lute",
            "v1.0.0",
            "lute-windows-x86_64.zip",
            "4f5de7cb1844d0df4e5796ad08d485ce7b6c35f7ba8d54046c7e7a12e7c28d92",
        )),
        _ => None,
    }
}

#[cfg(test)]
pub(crate) fn pinned_tool(name: &str) -> Result<PathBuf> {
    let release = release_for(name, env::consts::OS, env::consts::ARCH);
    let version = pinned_version(name, release)?;
    let bin = binary_path(&crate::gates::harness_root().join("tools/bin"), name);
    if bin.is_file() && version_matches(&bin, version) {
        return Ok(bin);
    }
    if release.is_none() {
        if let Some(path) = from_path(name, version) {
            return Ok(path);
        }
    }
    bail!("pinned {name} {version} is unavailable; run harness setup to install the toolchain")
}

fn from_path(name: &str, version: &str) -> Option<PathBuf> {
    let path = env::var_os("PATH")?;
    env::split_paths(&path)
        .map(|dir| binary_path(&dir, name))
        .find(|candidate| candidate.is_file() && version_matches(candidate, version))
}

fn binary_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}{}", env::consts::EXE_SUFFIX))
}

fn version_output(path: &Path) -> Option<String> {
    let output = Command::new(path).arg("--version").output().ok()?;
    if !output.status.success() {
        return None;
    }
    Some(format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    ))
}

fn version_matches(path: &Path, version: &str) -> bool {
    version_output(path).is_some_and(|output| output.split_whitespace().any(|part| part == version))
}

fn pinned_version(name: &str, release: Option<Release>) -> Result<&'static str> {
    if let Some(release) = release {
        return Ok(release.version);
    }
    match name {
        "lute" => Ok("1.0.0"),
        _ => bail!("unsupported harness tool: {name}"),
    }
}



fn ensure_bin_dir(root: &Path) -> Result<PathBuf> {
    let tools = root.join("tools");
    if fs::symlink_metadata(&tools).is_ok_and(|m| m.file_type().is_symlink()) {
        bail!(
            "refusing to install tools through symlink {}",
            tools.display()
        );
    }
    fs::create_dir_all(&tools)?;
    let bin = tools.join("bin");
    match fs::symlink_metadata(&bin) {
        Ok(meta) if meta.file_type().is_symlink() => {
            bail!(
                "refusing to install tools through symlink {}",
                bin.display()
            )
        }
        Ok(meta) if !meta.is_dir() => bail!("tool directory is not a directory: {}", bin.display()),
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => fs::create_dir_all(&bin)?,
        Err(error) => return Err(error.into()),
    }
    Ok(bin)
}

fn download_archive(client: &Client, release: Release) -> Result<NamedTempFile> {
    let url = format!(
        "https://github.com/{}/releases/download/{}/{}",
        release.repository, release.tag, release.asset
    );
    let mut response = client
        .get(&url)
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .with_context(|| format!("downloading {} from {}", release.tool, url))?;
    if response.url().scheme() != "https" {
        bail!("refusing non-HTTPS tool download: {}", response.url());
    }
    if response
        .content_length()
        .is_some_and(|size| size > MAX_ARCHIVE)
    {
        bail!("tool archive exceeds {} MiB", MAX_ARCHIVE / (1024 * 1024));
    }
    let mut archive = NamedTempFile::new()?;
    let mut hash = Sha256::new();
    let mut total = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = response.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        total = total.saturating_add(read as u64);
        if total > MAX_ARCHIVE {
            bail!("tool archive exceeds {} MiB", MAX_ARCHIVE / (1024 * 1024));
        }
        hash.update(&buffer[..read]);
        archive.write_all(&buffer[..read])?;
    }
    if total == 0 {
        bail!("empty tool archive from {}", url);
    }
    let actual = hex::encode(hash.finalize());
    if actual != release.sha256 {
        bail!(
            "SHA-256 mismatch for {} {}: expected {}, got {}",
            release.tool,
            release.version,
            release.sha256,
            actual
        );
    }
    archive.flush()?;
    archive.as_file().sync_all()?;
    archive.as_file_mut().rewind()?;
    Ok(archive)
}

fn install_release(client: &Client, bin: &Path, release: Release) -> Result<()> {
    let downloaded = download_archive(client, release)?;
    let mut zip = ZipArchive::new(downloaded.reopen()?)
        .with_context(|| format!("{} release is not a valid ZIP archive", release.tool))?;
    let expected = format!("{}{}", release.tool, env::consts::EXE_SUFFIX);
    let mut match_index = None;
    for index in 0..zip.len() {
        let file = zip.by_index(index)?;
        let basename = file
            .name()
            .rsplit(|character| character == '/' || character == '\\')
            .next()
            .unwrap_or("");
        if !file.is_dir() && basename.eq_ignore_ascii_case(&expected) {
            if match_index.replace(index).is_some() {
                bail!(
                    "{} archive contains multiple {} binaries",
                    release.tool,
                    expected
                );
            }
        }
    }
    let index =
        match_index.ok_or_else(|| anyhow!("{} binary is absent from release archive", expected))?;
    let mut file = zip.by_index(index)?;
    let uncompressed_size = file.size();
    if uncompressed_size == 0 || uncompressed_size > MAX_BINARY {
        bail!(
            "{} binary has an invalid size: {uncompressed_size}",
            release.tool
        );
    }
    let target = binary_path(bin, release.tool);
    let mut staged = NamedTempFile::new_in(bin)?;
    let copied = std::io::copy(&mut file, &mut staged)?;
    if copied != uncompressed_size {
        bail!("{} binary size changed while extracting", release.tool);
    }
    staged.flush()?;
    staged.as_file().sync_all()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        staged
            .as_file()
            .set_permissions(fs::Permissions::from_mode(0o755))?;
    }
    staged.persist(&target).map_err(|error| error.error)?;
    if !version_matches(&target, release.version) {
        let detail = version_output(&target).unwrap_or_else(|| "version command failed".into());
        bail!(
            "installed {} did not report version {}; got {}",
            release.tool,
            release.version,
            detail.trim()
        );
    }
    Ok(())
}

pub fn install(root: &Path) -> Result<()> {
    let bin = ensure_bin_dir(root)?;
    let os = env::consts::OS;
    let arch = env::consts::ARCH;
    let mut plan = Vec::new();
    let mut path_tools = Vec::new();
    for name in TOOLS {
        let target = binary_path(&bin, name);
        let version = pinned_version(name, release_for(name, os, arch))?;
        let exists = match fs::symlink_metadata(&target) {
            Ok(meta) if meta.file_type().is_symlink() => {
                if version_matches(&target, version) {
                    println!("toolchain|PRESENT|{name}|{version}");
                    continue;
                }
                bail!("refusing to replace tool symlink {}", target.display());
            }
            Ok(meta) if !meta.is_file() => {
                bail!("tool path is not a regular file: {}", target.display())
            }
            Ok(_) => true,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(error) => return Err(error.into()),
        };
        if exists && version_matches(&target, version) {
            println!("toolchain|PRESENT|{name}|{version}");
            continue;
        }
        if let Some(release) = release_for(name, os, arch) {
            plan.push((release, target.exists()));
        } else if !exists && from_path(name, version).is_some() {
            path_tools.push((name, version));
        } else {
            bail!(
                "no pinned {name} release for {os}/{arch}; supported setup targets are macOS arm64, Linux arm64/x86_64, and Windows x86_64"
            );
        }
    }
    let client = if plan.is_empty() {
        None
    } else {
        Some(
            Client::builder()
                .user_agent("rblx-harness/setup")
                .timeout(Duration::from_secs(180))
                .build()?,
        )
    };
    for (release, replacing) in plan {
        if replacing {
            println!("toolchain|UPDATING|{}|{}", release.tool, release.version);
        } else {
            println!("toolchain|DOWNLOADING|{}|{}", release.tool, release.version);
        }
        install_release(client.as_ref().unwrap(), &bin, release)
            .with_context(|| format!("installing {} {}", release.tool, release.version))?;
        println!("toolchain|INSTALLED|{}|{}", release.tool, release.version);
    }
    for (name, version) in path_tools {
        println!("toolchain|PATH|{name}|{version}");
    }
    Ok(())
}
