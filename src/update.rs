//! Finds newer versions among the project's GitHub releases and installs them.

use crate::setup;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The file in a release that the program replaces itself with.
pub const ASSET: &str = "SeamCutter.exe";
/// The one that replaces it where only an administrator can.
pub const SETUP: &str = "SeamCutter-Setup.exe";
/// In bytes.
const LARGEST: &str = "300000000";

/// Where releases are found.
pub struct Source {
    pub api: String,
    /// What the address of a download has to start with.
    pub downloads: String,
    pub page: String,
}

impl Source {
    /// The repository named in Cargo.toml.
    pub fn github() -> Self {
        let page = env!("CARGO_PKG_REPOSITORY").trim_end_matches('/');
        let name = page.trim_start_matches("https://github.com/");
        Self {
            api: format!("https://api.github.com/repos/{name}/releases/latest"),
            downloads: format!("{page}/releases/download/"),
            page: format!("{page}/releases"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    program: Download,
    /// Releases before 1.0 have none.
    setup: Option<Download>,
}

#[derive(Clone, Debug, PartialEq)]
struct Download {
    url: String,
    sha256: String,
}

impl Download {
    fn get(&self) -> Result<Vec<u8>, String> {
        let failed = |e: String| format!("Couldn't download the update: {e}");
        let (status, data) = fetch(&self.url, 600).map_err(failed)?;
        if status != 200 {
            return Err(failed(format!("GitHub answered {status}")));
        }
        let sum: String = Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
        if sum != self.sha256 || !data.starts_with(b"MZ") {
            return Err("The update didn't arrive in one piece, so nothing was changed.".into());
        }
        Ok(data)
    }
}

/// Gets a page or file with the curl that is part of Windows 10 and 11, along
/// with the status that the server answered.
fn fetch(url: &str, seconds: u32) -> Result<(u32, Vec<u8>), String> {
    let system = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    let mut curl = Command::new(Path::new(&system).join("System32").join("curl.exe"));
    // Without this, a console window flashes up.
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut curl, 0x0800_0000);
    let only = if url.starts_with("https:") { "=https" } else { "=http" };
    // -q: the user's own curl settings don't count here.
    curl.args(["-q", "--silent", "--show-error", "--location", "--proto", only]);
    curl.args(["--proto-redir", only, "--user-agent", "SeamCutter"]);
    curl.args(["--max-filesize", LARGEST, "--connect-timeout", "15"]);
    curl.args(["--max-time", &seconds.to_string()]);
    curl.args(["--write-out", "%{stderr}\nstatus %{http_code}", "--url", url]);
    let out = curl.stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    let notes = String::from_utf8_lossy(&out.stderr);
    if !out.status.success() {
        return Err(notes.lines().find(|l| !l.is_empty()).unwrap_or("no answer").to_string());
    }
    let status = notes.lines().rev().find_map(|l| l.strip_prefix("status ")?.trim().parse().ok());
    Ok((status.unwrap_or(0), out.stdout))
}

fn numbers(version: &str) -> Option<[u64; 3]> {
    let version = version.strip_prefix('v').unwrap_or(version);
    let list: Option<Vec<u64>> = version.split('.').map(|n| n.parse().ok()).collect();
    list?.try_into().ok()
}

/// The newest release, if it is newer than `current`.
pub fn newer(source: &Source, current: &str) -> Result<Option<Release>, String> {
    let failed = |e: String| format!("Couldn't check for updates: {e}");
    let text = match fetch(&source.api, 20).map_err(failed)? {
        (200, text) => text,
        // There is no release yet.
        (404, _) => return Ok(None),
        (status, _) => return Err(failed(format!("GitHub answered {status}"))),
    };
    let data: Value =
        serde_json::from_slice(&text).map_err(|_| "GitHub's answer about updates wasn't clear.")?;
    let tag = data["tag_name"].as_str().unwrap_or_default();
    match (numbers(tag), numbers(current)) {
        (Some(new), Some(now)) if new > now => {}
        _ => return Ok(None),
    }
    let missing = format!("Version {tag} has no download that can be installed.");
    let find = |name: &str| {
        let asset = data["assets"].as_array()?.iter().find(|a| a["name"] == name)?;
        let url = asset["browser_download_url"].as_str()?;
        let sha256 = asset["digest"].as_str()?.strip_prefix("sha256:")?.to_lowercase();
        url.starts_with(&source.downloads).then(|| Download { url: url.into(), sha256 })
    };
    let program = find(ASSET).ok_or(missing)?;
    let version = tag.trim_start_matches('v').to_string();
    Ok(Some(Release { version, program, setup: find(SETUP) }))
}

fn beside(program: &Path, ending: &str) -> PathBuf {
    program.with_extension(ending)
}

/// Downloads the release and puts it in the place of `program`, which may be
/// running. It takes effect the next time that is started.
pub fn install(release: &Release, program: &Path) -> Result<(), String> {
    let folder = program.parent().unwrap_or(program);
    if setup::is_installed(folder) && !setup::writable(folder) {
        return install_with_setup(release, folder);
    }
    let data = release.program.get()?;
    let (new, old) = (beside(program, "new.exe"), beside(program, "old.exe"));
    let blocked = |e: std::io::Error| {
        format!("Couldn't replace {}: {e}. Nothing was changed.", program.display())
    };
    std::fs::write(&new, &data).map_err(blocked)?;
    // Windows lets a running program be renamed, but not overwritten.
    let _ = std::fs::remove_file(&old);
    let swapped = std::fs::rename(program, &old).and_then(|()| {
        std::fs::rename(&new, program).inspect_err(|_| {
            let _ = std::fs::rename(&old, program);
        })
    });
    swapped.map_err(|e| {
        let _ = std::fs::remove_file(&new);
        blocked(e)
    })
}

/// The same for a program in a folder such as Program Files. Windows asks the
/// user whether that is fine.
fn install_with_setup(release: &Release, folder: &Path) -> Result<(), String> {
    let missing = || format!("Version {} has no setup program. Please get it from GitHub.", release.version);
    let data = release.setup.as_ref().ok_or_else(missing)?.get()?;
    let own = std::env::temp_dir().join(format!("seamcutter-update-{}", std::process::id()));
    let program = own.join(SETUP);
    let failed = |e: std::io::Error| format!("Couldn't prepare the update: {e}. Nothing was changed.");
    std::fs::create_dir_all(&own).and_then(|()| std::fs::write(&program, &data)).map_err(failed)?;
    let done = Command::new(&program).arg("--update").arg(folder).status();
    let _ = std::fs::remove_dir_all(&own);
    if done.map_err(failed)?.success() {
        return Ok(());
    }
    Err("The update wasn't installed. Windows needs your OK for that, so try again and choose Yes.".into())
}

/// Removes the version that the last update replaced.
pub fn tidy(program: &Path) {
    let _ = std::fs::remove_file(beside(program, "old.exe"));
}
