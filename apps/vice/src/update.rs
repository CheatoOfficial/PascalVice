//! Official release discovery and side-by-side installation. The old folder
//! is never patched: install into a private staging directory and publish it
//! only after download verification, extraction and copying local settings.

use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek};
use std::os::windows::{fs::MetadataExt, process::CommandExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};
use windows_sys::Win32::Storage::FileSystem::MoveFileW;
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

use crate::engine::Folders;
use crate::system::wide;

pub const RELEASES: &str = "https://github.com/CheatoOfficial/PascalVice/releases";
pub const DISABLE_STARTUP_CHECK: &str = "PascalVice.update-off";
const LATEST: &str = "https://api.github.com/repos/CheatoOfficial/PascalVice/releases/latest";
const MAX_JSON: u64 = 1024 * 1024;
/// The longest a download may take. A slow line gets its time; one that stands
/// still is given up on much sooner, see [`curl`].
const DOWNLOAD_SECONDS: u32 = 2 * 60 * 60;
const MAX_ZIP: u64 = 512 * 1024 * 1024;
const MAX_EXPANDED: u64 = 1024 * 1024 * 1024;
const REPARSE: u32 = 0x0400;

#[derive(Clone, Debug)]
pub struct Offer {
    pub version: String,
    pub bytes: u64,
    url: String,
    digest: String,
}

fn invalid(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

fn version(text: &str) -> Option<[u32; 3]> {
    let mut parts = text.split('.');
    let mut result = [0; 3];
    for part in &mut result {
        let s = parts.next()?;
        if s.is_empty()
            || (s.starts_with('0') && s.len() > 1)
            || !s.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        *part = s.parse().ok()?;
    }
    parts.next().is_none().then_some(result)
}

fn select(json: &Value, installed: &str) -> io::Result<Option<Offer>> {
    if json["draft"].as_bool() != Some(false) || json["prerelease"].as_bool() != Some(false) {
        return Ok(None);
    }
    let tag = json["tag_name"]
        .as_str()
        .ok_or_else(|| invalid("GitHub did not return a release tag."))?;
    let Some((label, next)) = tag.strip_prefix('v').and_then(|s| Some((s, version(s)?))) else {
        return Ok(None);
    };
    if next
        <= version(installed)
            .ok_or_else(|| invalid("This launcher version is not a stable version number."))?
    {
        return Ok(None);
    }
    let name = format!("PascalVice-{label}.zip");
    let url = format!("{RELEASES}/download/{tag}/{name}");
    let asset = json["assets"]
        .as_array()
        .and_then(|items| {
            let mut found = items
                .iter()
                .filter(|a| a["name"].as_str() == Some(name.as_str()));
            let item = found.next()?;
            found.next().is_none().then_some(item)
        })
        .ok_or_else(|| invalid("The newer release has no official PascalVice update ZIP."))?;
    let bytes = asset["size"]
        .as_u64()
        .filter(|n| (1..=MAX_ZIP).contains(n))
        .ok_or_else(|| invalid("The update ZIP size is invalid."))?;
    let digest = asset["digest"]
        .as_str()
        .and_then(|s| s.strip_prefix("sha256:"))
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| invalid("GitHub did not provide a SHA-256 digest for the ZIP."))?;
    if asset["state"].as_str() != Some("uploaded")
        || asset["browser_download_url"].as_str() != Some(&url)
    {
        return Err(invalid(
            "The update ZIP is not an uploaded asset at its official GitHub URL.",
        ));
    }
    Ok(Some(Offer {
        version: label.into(),
        bytes,
        url,
        digest: digest.to_ascii_lowercase(),
    }))
}

/// Windows' own curl, for at most `seconds`. It also gives up after a minute
/// below 1 KB/s.
fn curl(limit: u64, seconds: u32) -> io::Result<Command> {
    let system = std::env::var_os("SystemRoot")
        .ok_or_else(|| invalid("Windows system directory not found."))?;
    let mut c = Command::new(PathBuf::from(system).join("System32").join("curl.exe"));
    c.args([
        "-q",
        "--fail",
        "--silent",
        "--show-error",
        "--location",
        "--max-redirs",
        "4",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--connect-timeout",
        "8",
        "--max-time",
        &seconds.to_string(),
        "--speed-limit",
        "1024",
        "--speed-time",
        "60",
        "--max-filesize",
        &limit.to_string(),
        "--user-agent",
        concat!("PascalVice/", env!("CARGO_PKG_VERSION")),
    ])
    .stdin(Stdio::null())
    .stderr(Stdio::null())
    .creation_flags(CREATE_NO_WINDOW);
    Ok(c)
}

fn receive(command: &mut Command, to: &mut impl io::Write, limit: u64) -> io::Result<u64> {
    let mut child = command.stdout(Stdio::piped()).spawn()?;
    let result = io::copy(&mut child.stdout.take().expect("piped").take(limit + 1), to);
    if !matches!(result, Ok(n) if n <= limit) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(invalid(
            "The GitHub response exceeded the size limit or could not be saved.",
        ));
    }
    if !child.wait()?.success() {
        return Err(io::Error::other("Could not download from GitHub."));
    }
    result
}

pub fn check() -> io::Result<Option<Offer>> {
    let mut body = Vec::new();
    receive(
        curl(MAX_JSON, 20)?.args([
            "--header",
            "Accept: application/vnd.github+json",
            "--",
            LATEST,
        ]),
        &mut body,
        MAX_JSON,
    )?;
    let json = serde_json::from_slice(&body).map_err(io::Error::other)?;
    select(&json, env!("CARGO_PKG_VERSION"))
}

/// Treat Windows device names, alternate streams and normalization aliases as
/// invalid, even if a ZIP library would consider them enclosed.
fn entry_path(name: &str) -> io::Result<PathBuf> {
    let mut parts = name.strip_suffix('/').unwrap_or(name).split('/');
    if parts.next() != Some("PascalVice") {
        return Err(invalid("The ZIP must contain a PascalVice folder."));
    }
    let mut path = PathBuf::new();
    for part in parts {
        let base = part
            .split('.')
            .next()
            .unwrap_or_default()
            .to_ascii_uppercase();
        if part.is_empty()
            || part.ends_with(['.', ' '])
            || !part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b" ._+-()@".contains(&b))
            || matches!(base.trim_end(), "CON" | "PRN" | "AUX" | "NUL")
            || (base.len() == 4
                && (base.starts_with("COM") || base.starts_with("LPT"))
                && base.as_bytes()[3].is_ascii_digit())
        {
            return Err(invalid("The ZIP contains an unsafe Windows path."));
        }
        path.push(part);
    }
    if !path.as_os_str().is_empty() {
        let first = path
            .components()
            .next()
            .unwrap()
            .as_os_str()
            .to_str()
            .unwrap();
        let allowed = if path.components().count() == 1 {
            // Any top-level text: a later release may add one (NOTICE.md), and
            // this launcher must still accept it. None can be settings or saves.
            matches!(
                first,
                "PascalVice.exe" | "LICENSE" | "engine" | "tools" | "docs"
            ) || first.ends_with(".md")
                || first.ends_with(".txt")
        } else {
            matches!(first, "engine" | "tools" | "docs")
        };
        if !allowed {
            return Err(invalid("The ZIP contains an unexpected top-level entry."));
        }
    }
    Ok(path)
}

fn extract(zip: File, stage: &Path) -> io::Result<()> {
    let mut zip = zip::ZipArchive::new(zip).map_err(io::Error::other)?;
    if zip.len() > 8192 {
        return Err(invalid("The ZIP contains too many entries."));
    }
    let mut total = 0;
    let mut paths = HashSet::new();
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index).map_err(io::Error::other)?;
        let relative = entry_path(entry.name())?;
        let directory = entry.is_dir();
        let mode = entry.unix_mode().unwrap_or_default() & 0o170000;
        if !matches!(mode, 0 | 0o040000 | 0o100000)
            || (mode != 0 && directory != (mode == 0o040000))
            || (relative.as_os_str().is_empty() && !directory)
        {
            return Err(invalid("The ZIP contains a link or unexpected file type."));
        }
        if !paths.insert(relative.to_string_lossy().to_ascii_lowercase()) {
            return Err(invalid("The ZIP contains duplicate paths."));
        }
        let to = stage.join(relative);
        if directory {
            fs::create_dir_all(to)?;
            continue;
        }
        let declared = entry.size();
        if declared > MAX_EXPANDED - total {
            return Err(invalid("The unpacked update exceeds its size limit."));
        }
        fs::create_dir_all(to.parent().expect("entry has a staging parent"))?;
        let mut file = OpenOptions::new().write(true).create_new(true).open(to)?;
        let actual = io::copy(&mut (&mut entry).take(declared + 1), &mut file)?;
        if actual != declared {
            return Err(invalid("An unpacked file has an unexpected length."));
        }
        total += actual;
    }
    Ok(())
}

fn copy_data(from: &Path, to: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(from)?;
    if meta.file_attributes() & REPARSE != 0 {
        return Err(invalid(
            "A save path is a link or junction. Please update manually.",
        ));
    }
    if meta.is_dir() {
        fs::create_dir(to)?;
        for item in fs::read_dir(from)? {
            let item = item?;
            copy_data(&item.path(), &to.join(item.file_name()))?;
        }
    } else if meta.is_file() {
        fs::copy(from, to)?;
    } else {
        return Err(invalid("A save path is not a regular file or folder."));
    }
    Ok(())
}

fn copy_state(from: &Folders, to: &Path) -> io::Result<()> {
    let config = from.read_answers()?;
    for (key, value) in crate::choices::extras(&String::from_utf8_lossy(&config)) {
        if matches!(key.as_str(), "LARP_DATA_DIR" | "LARP_CACHE_DIR")
            && !Path::new(&value).is_absolute()
        {
            return Err(invalid(
                "Relative custom save/cache folders need a manual update so their targets don't move.",
            ));
        }
    }
    if !config.is_empty() {
        fs::write(to.join(crate::engine::ANSWERS), config)?;
    }
    if from.root.join(DISABLE_STARTUP_CHECK).exists() {
        fs::write(to.join(DISABLE_STARTUP_CHECK), [])?;
    }
    match fs::symlink_metadata(from.root.join("data")) {
        Ok(_) => copy_data(&from.root.join("data"), &to.join("data")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Room that has to stay free on the drive after the shaders are copied.
const SPARE: u64 = 10 << 30;

/// Takes the prepared shaders along, so that an update does not begin with the
/// long first preparation again. Only what a new engine checks by itself: the
/// translated shaders and the pipelines, which are named after what they were
/// made from. The converted 3D models are named after the title's shaders
/// alone, so they go along only if the parts that made them are the same.
/// `prepared.txt` stays behind: the new copy prepares what is missing.
///
/// Nothing here may stop an update. What cannot be copied is made again.
fn copy_shaders(from: &Folders, to: &Path, free: Option<u64>) {
    let mut parts = vec!["cache/shaders", "cache/pipelines"];
    let same = |part: &str| {
        let part = Path::new("engine").join(part);
        matches!((fs::read(from.root.join(&part)), fs::read(to.join(&part))), (Ok(a), Ok(b)) if a == b)
    };
    if same("d3d12.dll") && same("meshemu/tools/meshemu-conv.exe") {
        parts.push("engine/meshemu/cache");
    }
    parts.retain(|part| from.root.join(part).is_dir() && !to.join(part).exists());
    let needed = parts.iter().try_fold(0, |sum, part| Some(sum + size(&from.root.join(part))?));
    if !matches!((needed, free), (Some(needed), Some(free)) if free >= needed + SPARE) {
        return;
    }
    for part in parts {
        let new = to.join(part);
        let copied = new
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| copy_data(&from.root.join(part), &new));
        if copied.is_err() {
            // Within the private staging folder, and made by this copy.
            let _ = fs::remove_dir_all(&new);
        }
    }
}

/// The bytes of all files in a folder; `None` if a part cannot be read.
fn size(folder: &Path) -> Option<u64> {
    fs::read_dir(folder).ok()?.try_fold(0, |sum, item| {
        let item = item.ok()?;
        let meta = item.metadata().ok()?;
        Some(sum + if meta.is_dir() { size(&item.path())? } else { meta.len() })
    })
}

fn verify(file: &Path, offer: &Offer) -> io::Result<File> {
    let mut file = File::open(file)?;
    if file.metadata()?.len() != offer.bytes {
        return Err(invalid(
            "The update ZIP does not match the advertised size.",
        ));
    }
    let mut hash = Sha256::new();
    io::copy(&mut file, &mut hash)?;
    if format!("{:x}", hash.finalize()) != offer.digest {
        return Err(invalid(
            "The SHA-256 digest does not match GitHub; the update was not installed.",
        ));
    }
    file.rewind()?;
    Ok(file)
}

struct Staging(PathBuf);
impl Drop for Staging {
    fn drop(&mut self) {
        // This is the private sibling folder we successfully created, never
        // the install folder. The ZIP extractor cannot create links within it.
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn install(from: &Folders, offer: &Offer) -> io::Result<PathBuf> {
    let old = fs::canonicalize(&from.root)?;
    let parent = old
        .parent()
        .ok_or_else(|| invalid("Install PascalVice in a folder, not a drive root."))?;
    let destination = parent.join(format!("PascalVice-{}", offer.version));
    match fs::symlink_metadata(&destination) {
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "The new version's folder already exists. Use that copy or choose a separate folder manually.",
            ));
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let work = parent.join(format!(
        ".pascalvice-update-{}-{unique}",
        std::process::id()
    ));
    fs::create_dir(&work)?;
    let stage = Staging(work);
    let zip = stage.0.join("release.zip");
    let layout = stage.0.join("new");
    fs::create_dir(&layout)?;
    {
        let mut file = OpenOptions::new().write(true).create_new(true).open(&zip)?;
        receive(
            curl(offer.bytes, DOWNLOAD_SECONDS)?.args(["--", &offer.url]),
            &mut file,
            offer.bytes,
        )?;
    }
    install_archive(from, offer, &zip, &layout, &destination)
}

fn install_archive(
    from: &Folders,
    offer: &Offer,
    zip: &Path,
    layout: &Path,
    destination: &Path,
) -> io::Result<PathBuf> {
    extract(verify(zip, offer)?, layout)?;
    let staged = Folders {
        root: layout.to_owned(),
    };
    if !layout.join("PascalVice.exe").is_file()
        || !layout.join("engine/vodka-v2.exe").is_file()
        || !staged.has_translator()
        || !staged.missing().is_empty()
    {
        return Err(invalid(
            "The update is missing the launcher or required engine files.",
        ));
    }
    copy_state(from, layout)?;
    copy_shaders(from, layout, crate::system::free_space(layout));
    // MoveFileW refuses an existing destination, including an empty directory.
    // SAFETY: both paths are NUL-terminated and live through the call.
    if unsafe { MoveFileW(wide(layout).as_ptr(), wide(destination).as_ptr()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(destination.join("PascalVice.exe"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    fn release() -> Value {
        json!({
            "tag_name":"v0.10.0","draft":false,"prerelease":false,
            "assets":[{
                "name":"PascalVice-0.10.0.zip","size":123,
                "digest":format!("sha256:{}", "a".repeat(64)),
                "state":"uploaded",
                "browser_download_url":format!("{RELEASES}/download/v0.10.0/PascalVice-0.10.0.zip")
            }]
        })
    }

    #[test]
    #[ignore = "uses the live GitHub Releases API"]
    fn live_github_transport_accepts_current_release_metadata() {
        if let Some(offer) = check().unwrap() {
            assert!(version(&offer.version) > version(env!("CARGO_PKG_VERSION")));
        }
    }

    #[test]
    fn offers_only_newer_stable_releases() {
        let mut r = release();
        assert_eq!(select(&r, "0.9.23").unwrap().unwrap().version, "0.10.0");
        assert!(select(&r, "0.10.0").unwrap().is_none());
        assert!(select(&r, "1.0.0").unwrap().is_none());
        r["prerelease"] = json!(true);
        assert!(select(&r, "0.9.23").unwrap().is_none());
        r["prerelease"] = json!(false);
        r["tag_name"] = json!("v0.10.0-rc.1");
        assert!(select(&r, "0.9.23").unwrap().is_none());
        for name in ["0.09.1", "0.1", "0.1.2.3", "0.+1.2", "0.4294967296.0"] {
            assert_eq!(version(name), None, "{name}");
        }
    }

    #[test]
    fn rejects_ambiguous_unsigned_or_noncanonical_assets() {
        let mut r = release();
        let asset = r["assets"][0].clone();
        r["assets"] = json!([asset.clone(), asset.clone()]);
        assert!(select(&r, "0.9.23").is_err());
        for (key, value) in [
            ("state", json!("new")),
            ("digest", json!(null)),
            ("size", json!(MAX_ZIP + 1)),
            (
                "browser_download_url",
                json!("https://example.test/PascalVice.zip"),
            ),
            ("name", json!("PascalVODKA-0.10.0.7z")),
        ] {
            let mut r = release();
            r["assets"][0][key] = value;
            assert!(select(&r, "0.9.23").is_err(), "{key}");
        }
    }

    #[test]
    fn validates_windows_paths_and_package_root() {
        for name in [
            "PascalVice/engine/../unexpected.exe",
            "PascalVice/engine/C:/bad",
            "PascalVice/engine/file.dll:payload",
            "PascalVice/engine/COM1.txt",
            "PascalVice/engine/NUL .txt",
            "PascalVice/engine/file.dll.",
            "PascalVice/engine/folder ",
            "PascalVice/engine//file.dll",
            r"PascalVice/engine/..\file",
            "/PascalVice/engine/file.dll",
            "PascalVice/data/save.dat",
            "BudgetVice/engine/vodka.exe",
        ] {
            assert!(entry_path(name).is_err(), "{name}");
        }
        for name in [
            "PascalVice.ini",
            "PascalVice.update-off",
            "vice.ini",
            "other.exe",
            "data",
        ] {
            assert!(entry_path(&format!("PascalVice/{name}")).is_err(), "{name}");
        }
        for name in ["README.md", "NOTICE.md", "THIRD-PARTY-NOTICES.txt"] {
            assert!(entry_path(&format!("PascalVice/{name}")).is_ok(), "{name}");
        }
        assert!(entry_path("PascalVice/").unwrap().as_os_str().is_empty());
        assert_eq!(
            entry_path("PascalVice/engine/vodka.exe").unwrap(),
            Path::new("engine/vodka.exe")
        );
    }

    fn temp() -> Staging {
        static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let t = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("pascalvice-test-{}-{t}-{n}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Staging(path)
    }

    fn fixture(zip: &Path, extras: &[&str]) -> Offer {
        let mut writer = zip::ZipWriter::new(File::create(zip).unwrap());
        let opt = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for entry in [
            "PascalVice.exe",
            "engine/vodka.exe",
            "engine/vodka-v2.exe",
            "engine/d3d12.dll",
            "engine/SDL3.dll",
            "engine/ambient-live.txt",
            "engine/D3D12/D3D12Core.dll",
            "engine/fsr/amd_fidelityfx_loader_dx12.dll",
            "engine/fsr/amd_fidelityfx_upscaler_dx12.dll",
            "engine/meshemu/tools/meshemu-conv.exe",
            "engine/meshemu/tools/dxcompiler.dll",
            "engine/shader-replace/fake.dxil",
            "tools/ivb/aot_patch_pe.py",
            "tools/ivb/python/python.exe",
        ]
        .into_iter()
        .chain(extras.iter().copied())
        {
            writer
                .start_file(format!("PascalVice/{entry}"), opt)
                .unwrap();
            writer.write_all(b"fixture not executable").unwrap();
        }
        writer.finish().unwrap();
        let bytes = fs::read(zip).unwrap();
        Offer {
            version: "0.10.0".into(),
            url: String::new(),
            bytes: bytes.len() as u64,
            digest: format!("{:x}", Sha256::digest(bytes)),
        }
    }

    #[test]
    #[ignore = "needs a package from scripts/build.ps1, named in PASCALVICE_ZIP"]
    fn installs_a_real_package() {
        let zip = PathBuf::from(std::env::var_os("PASCALVICE_ZIP").unwrap());
        let bytes = fs::read(&zip).unwrap();
        let offer = Offer {
            version: "0.10.0".into(),
            url: String::new(),
            bytes: bytes.len() as u64,
            digest: format!("{:x}", Sha256::digest(bytes)),
        };
        let t = temp();
        let old = Folders {
            root: t.0.join("old"),
        };
        let stage = t.0.join("stage");
        fs::create_dir(&old.root).unwrap();
        fs::create_dir(&stage).unwrap();
        let exe = install_archive(&old, &offer, &zip, &stage, &t.0.join("new")).unwrap();
        assert!(exe.is_file());
    }

    #[test]
    fn migrates_config_and_saves_without_replacing_the_old_install() {
        let t = temp();
        let old = Folders {
            root: t.0.join("old"),
        };
        let stage = t.0.join("stage");
        let new = t.0.join("new");
        let archive = t.0.join("release.zip");
        fs::create_dir(&stage).unwrap();
        fs::create_dir_all(old.root.join("data/slot")).unwrap();
        fs::write(old.root.join("data/slot/save"), "original").unwrap();
        fs::write(old.root.join("PascalVODKA.ini"), "LARP_HITCH_MS = 70").unwrap();
        fs::write(old.root.join("vice.ini"), "older").unwrap();
        fs::write(old.root.join(DISABLE_STARTUP_CHECK), []).unwrap();
        let offer = fixture(&archive, &[]);
        let exe = install_archive(&old, &offer, &archive, &stage, &new).unwrap();
        assert_eq!(exe, new.join("PascalVice.exe"));
        assert!(exe.is_file() && !new.join("cache").exists());
        assert!(new.join(DISABLE_STARTUP_CHECK).is_file());
        assert_eq!(
            fs::read_to_string(new.join(crate::engine::ANSWERS)).unwrap(),
            "LARP_HITCH_MS = 70"
        );
        assert_eq!(
            fs::read_to_string(new.join("data/slot/save")).unwrap(),
            "original"
        );
        fs::write(new.join("data/slot/save"), "newer").unwrap();
        assert_eq!(
            fs::read_to_string(old.root.join("data/slot/save")).unwrap(),
            "original"
        );
        assert!(!old.answers().exists());
    }

    #[test]
    fn a_destination_created_during_an_update_is_preserved() {
        let t = temp();
        let old = Folders {
            root: t.0.join("old"),
        };
        let stage = t.0.join("stage");
        let new = t.0.join("new");
        let archive = t.0.join("release.zip");
        fs::create_dir_all(old.root.join("data")).unwrap();
        fs::write(old.root.join("data/save"), "original").unwrap();
        fs::create_dir(&stage).unwrap();
        let offer = fixture(&archive, &[]);

        // The destination was free when the update started but appeared before publish.
        fs::create_dir(&new).unwrap();
        assert!(install_archive(&old, &offer, &archive, &stage, &new).is_err());

        assert!(stage.join("PascalVice.exe").is_file());
        assert_eq!(fs::read_to_string(stage.join("data/save")).unwrap(), "original");
        assert_eq!(fs::read_dir(new).unwrap().count(), 0);
        assert_eq!(fs::read_to_string(old.root.join("data/save")).unwrap(), "original");
    }

    #[test]
    fn shaders_go_along_only_where_the_new_engine_can_use_them() {
        let t = temp();
        let old = Folders {
            root: t.0.join("old"),
        };
        let write = |root: &Path, file: &str, text: &str| {
            let file = root.join(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        };
        for file in ["cache/shaders/00/a", "cache/pipelines/blobs/b", "cache/images/c", "cache/dstorage/d",
            "cache/prepared.txt", "engine/meshemu/cache/e"]
        {
            write(&old.root, file, "old");
        }
        let engine = |root: &Path, tool: &str| {
            write(root, "engine/d3d12.dll", "same");
            write(root, "engine/meshemu/tools/meshemu-conv.exe", tool);
        };
        engine(&old.root, "one");
        let (same, other, full) = (t.0.join("same"), t.0.join("other"), t.0.join("full"));
        engine(&same, "one");
        engine(&other, "two");
        engine(&full, "one");
        copy_shaders(&old, &same, Some(u64::MAX));
        copy_shaders(&old, &other, Some(u64::MAX));
        copy_shaders(&old, &full, Some(SPARE));
        for new in [&same, &other] {
            assert!(new.join("cache/shaders/00/a").is_file() && new.join("cache/pipelines/blobs/b").is_file());
            for left in ["images", "dstorage", "prepared.txt"] {
                assert!(!new.join("cache").join(left).exists());
            }
        }
        assert!(same.join("engine/meshemu/cache/e").is_file());
        assert!(!other.join("engine/meshemu/cache").exists(), "models of another converter");
        assert!(!full.join("cache").exists(), "no room on the drive");
        assert!(old.root.join("cache/shaders/00/a").is_file());
    }

    #[test]
    fn wrong_digest_cannot_install_or_extract() {
        let t = temp();
        let archive = t.0.join("release.zip");
        let old = Folders { root: t.0.clone() };
        let stage = t.0.join("stage");
        let new = t.0.join("new");
        fs::create_dir(&stage).unwrap();
        let mut offer = fixture(&archive, &[]);
        offer.digest = "0".repeat(64);
        assert!(install_archive(&old, &offer, &archive, &stage, &new).is_err());
        assert!(!new.exists());
        assert_eq!(fs::read_dir(stage).unwrap().count(), 0);
    }

    #[test]
    fn fails_before_publish_on_aliases_and_relative_state() {
        let t = temp();
        let old = Folders {
            root: t.0.join("old"),
        };
        let first = t.0.join("stage-1");
        let second = t.0.join("stage-2");
        let new = t.0.join("new");
        let archive = t.0.join("release.zip");
        fs::create_dir(&old.root).unwrap();
        fs::create_dir(&first).unwrap();
        fs::create_dir(&second).unwrap();
        let bad = fixture(&archive, &["engine/VODKA.EXE"]);
        assert!(install_archive(&old, &bad, &archive, &first, &new).is_err());
        assert!(!new.exists());
        fs::write(old.answers(), r"LARP_DATA_DIR = ..\other").unwrap();
        let good = fixture(&archive, &[]);
        assert!(install_archive(&old, &good, &archive, &second, &new).is_err());
        assert!(!new.exists());
    }
}
