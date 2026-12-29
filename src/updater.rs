//! JACK's per-user equivalent of LTAC's scheduled updater. Only the installed
//! copy stages files. The task owns installation and survives tray shutdown.
use crate::Event;
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use minisign_verify::{PublicKey, Signature};
use reqwest::blocking::Client;
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    os::windows::process::CommandExt,
    path::PathBuf,
    sync::{Mutex, OnceLock, mpsc},
    time::{Duration, Instant},
};
use winreg::{RegKey, enums::*};

const INSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\JACK";
const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Deserialize)]
struct Release {
    version: String,
    platforms: Platforms,
}
#[derive(Deserialize)]
struct Platforms {
    #[serde(rename = "windows-x86_64")]
    windows: Artifact,
}
#[derive(Deserialize)]
struct Artifact {
    url: String,
    signature: String,
}

fn decode(text: &str) -> Result<String> {
    Ok(String::from_utf8(STANDARD.decode(text.trim())?)?)
}

fn config() -> Result<(String, PublicKey)> {
    let config: serde_json::Value =
        serde_json::from_str(include_str!("../installer/release.json"))?;
    let updater = &config["updater"];
    let url = updater["endpoint"]
        .as_str()
        .context("Missing update endpoint")?;
    let key = decode(
        updater["publicKey"]
            .as_str()
            .context("Missing release key")?,
    )?;
    Ok((url.into(), PublicKey::decode(&key)?))
}

fn bounded(reader: impl Read, limit: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= limit, "Oversized update response");
    Ok(bytes)
}

fn download(client: &Client, url: &str, limit: usize) -> Result<Vec<u8>> {
    let response = client.get(url).send()?.error_for_status()?;
    ensure!(
        response.status().is_success()
            && response.content_length().is_none_or(|n| n <= limit as u64),
        "Invalid response"
    );
    bounded(response, limit)
}

fn client() -> Result<Client> {
    Ok(Client::builder()
        .https_only(true)
        .user_agent(concat!("JACK/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(90))
        .build()?)
}

fn latest(client: &Client, endpoint: &str) -> Result<Release> {
    Ok(serde_json::from_slice(&download(
        client,
        endpoint,
        1024 * 1024,
    )?)?)
}

fn newer(release: &Release) -> Result<Option<String>> {
    let version = Version::parse(&release.version)?;
    if !version.cmp_precedence(&Version::parse(VERSION)?).is_gt() {
        return Ok(None);
    }
    let file = format!("JACK-{version}-x64-Setup.exe");
    ensure!(
        release.platforms.windows.url
            == format!("https://github.com/mightyidler/Jack/releases/download/v{version}/{file}"),
        "Unexpected release URL"
    );
    Ok(Some(file))
}

fn verify(key: &PublicKey, signature: &str, file: &str, bytes: &[u8]) -> Result<()> {
    let signature = Signature::decode(&decode(signature)?)?;
    key.verify(bytes, &signature, true)?;
    let expected = format!("file:{file}");
    ensure!(
        signature
            .trusted_comment()
            .split_whitespace()
            .any(|part| part == expected),
        "Unexpected signed file name"
    );
    Ok(())
}

fn installation() -> Result<(RegKey, PathBuf)> {
    ensure!(
        !crate::arg("--demo") && !crate::arg("--observe"),
        "Not an installed session"
    );
    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(INSTALL, KEY_READ | KEY_SET_VALUE)?;
    let root = PathBuf::from(key.get_value::<std::ffi::OsString, _>("InstallLocation")?);
    ensure!(
        std::env::current_exe()?
            .as_os_str()
            .eq_ignore_ascii_case(root.join("JACK.exe").as_os_str()),
        "Not the installed executable"
    );
    Ok((key, root))
}

// Called before the single-instance and audio paths. Never accept an arbitrary
// destination or an installer URL from the calling process.
pub fn stage(run: &str) -> Result<bool> {
    ensure!(
        run.len() == 32 && run.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid run"
    );
    let (reg, root) = installation()?;
    ensure!(
        reg.get_value::<String, _>("UpdateStatus")? == format!("{run}:checking"),
        "Inactive update"
    );
    let (endpoint, key) = config()?;
    let client = client()?;
    let release = latest(&client, &endpoint)?;
    let Some(file) = newer(&release)? else {
        return Ok(false);
    };
    let target = release.platforms.windows;
    reg.set_value("UpdateStatus", &format!("{run}:downloading"))?;
    let bytes = download(&client, &target.url, 128 * 1024 * 1024)?;
    verify(&key, &target.signature, &file, &bytes)?;
    let staged = root.join(format!("update-{run}.exe"));
    std::fs::File::create_new(staged)?.write_all(&bytes)?;
    reg.set_value("UpdateHash", &STANDARD.encode(Sha256::digest(&bytes)))?;
    reg.set_value("UpdateVersion", &release.version)?;
    Ok(true)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Idle,
    Checking,
    Installing,
    Installed,
    Latest,
    Retry,
}
impl Status {
    pub fn busy(self) -> bool {
        matches!(self, Self::Checking | Self::Installing)
    }
    pub fn label(self, english: bool) -> &'static str {
        let (ko, en) = match self {
            Self::Idle => ("업데이트 확인", "Check for updates"),
            Self::Checking => ("확인 중", "Checking"),
            Self::Installing => ("업데이트 진행 중", "Installing update"),
            Self::Installed => ("업데이트 완료", "Update complete"),
            Self::Latest => ("최신 버전", "Up to date"),
            Self::Retry => ("다시 확인", "Check again"),
        };
        if english { en } else { ko }
    }
}

static STATUS: Mutex<Status> = Mutex::new(Status::Idle);
static REQUEST: OnceLock<mpsc::SyncSender<()>> = OnceLock::new();

pub fn status() -> Status {
    *STATUS.lock().unwrap()
}

fn report(ui: &async_channel::Sender<Event>, next: Status) {
    *STATUS.lock().unwrap() = next;
    let _ = ui.try_send(Event::Update);
}

fn run_task(key: &RegKey) -> Result<()> {
    let name: String = key.get_value("UpdateTask")?;
    ensure!(name.starts_with("JACK Update S-1-"), "Invalid task");
    let system =
        PathBuf::from(std::env::var_os("SystemRoot").context("Missing Windows directory")?);
    let exit = std::process::Command::new(system.join(r"System32\schtasks.exe"))
        .args(["/Run", "/TN", &name])
        .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
        .status()?;
    ensure!(exit.success(), "Update task unavailable");
    Ok(())
}

pub fn start(ui: async_channel::Sender<Event>) {
    let Ok((key, _)) = installation() else { return };
    if key
        .get_value::<String, _>("CompletedVersion")
        .is_ok_and(|v| v == VERSION)
    {
        let _ = key.delete_value("CompletedVersion");
        report(&ui, Status::Installed);
    }
    let read = |reg: &RegKey| {
        reg.get_value::<String, _>("UpdateStatus")
            .unwrap_or_default()
    };
    let mut last = read(&key);
    let (tx, rx) = mpsc::sync_channel(1);
    REQUEST.set(tx).unwrap();
    std::thread::spawn(move || {
        let mut started = None;
        loop {
            let interval = if started.is_some() { 500 } else { 2000 };
            match rx.recv_timeout(Duration::from_millis(interval)) {
                Ok(()) => {
                    if run_task(&key).is_err() {
                        report(&ui, Status::Retry);
                        continue;
                    }
                    started = Some(Instant::now());
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            let current = read(&key);
            if current != last {
                last = current;
                let phase = last.split_once(':').map(|(_, phase)| phase);
                let state = match phase {
                    Some("installing") => {
                        let _ = ui.try_send(Event::Quit);
                        return;
                    }
                    // LTAC's periodic checks leave the button alone. Only an
                    // explicit request shows progress or a retry prompt.
                    _ if started.is_none() => continue,
                    Some("checking") => Status::Checking,
                    Some("downloading") => Status::Installing,
                    Some("latest") => Status::Latest,
                    Some("installed") => Status::Installed,
                    _ => Status::Retry,
                };
                if !state.busy() {
                    started = None;
                }
                report(&ui, state);
            }
            if started.is_some_and(|at| at.elapsed() > Duration::from_secs(360)) {
                started = None;
                report(&ui, Status::Retry);
            }
        }
    });
}

pub fn request(ui: async_channel::Sender<Event>) {
    if status().busy() {
        return;
    }
    report(&ui, Status::Checking);
    if let Some(tx) = REQUEST.get() {
        if tx.try_send(()).is_err() {
            report(&ui, Status::Retry);
        }
    } else {
        // A development or portable copy may check metadata, but can never
        // replace an installed application or run its task.
        std::thread::spawn(move || {
            let check = || -> Result<bool> {
                let (url, _) = config()?;
                let release = latest(&client()?, &url)?;
                Ok(newer(&release)?.is_none())
            };
            report(
                &ui,
                if matches!(check(), Ok(true)) {
                    Status::Latest
                } else {
                    Status::Retry
                },
            );
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(version: &str) -> Release {
        Release {
            version: version.into(),
            platforms: Platforms {
                windows: Artifact {
                    signature: String::new(),
                    url: format!(
                        "https://github.com/mightyidler/Jack/releases/download/v{version}/JACK-{version}-x64-Setup.exe"
                    ),
                },
            },
        }
    }

    #[test]
    fn only_newer_jack_setups_from_the_matching_tag_are_eligible() {
        assert!(newer(&release("0.1.13")).unwrap().is_none());
        assert!(newer(&release(VERSION)).unwrap().is_none());
        assert!(
            newer(&release(&format!("{VERSION}+rebuilt")))
                .unwrap()
                .is_none()
        );
        assert!(newer(&release("not-a-version")).is_err());
        let mut candidate = release("99.1.2");
        assert_eq!(
            newer(&candidate).unwrap().unwrap(),
            "JACK-99.1.2-x64-Setup.exe"
        );
        candidate.platforms.windows.url = release("99.1.1").platforms.windows.url;
        assert!(newer(&candidate).is_err());
        candidate.platforms.windows.url = release("99.1.2")
            .platforms
            .windows
            .url
            .replace("mightyidler/Jack", "mightyidler/LTAC");
        assert!(newer(&candidate).is_err());
    }

    #[test]
    fn bound_chunked_responses_and_reject_unsigned_updates() {
        assert_eq!(bounded(&b"abcd"[..], 4).unwrap(), b"abcd");
        assert!(bounded(&b"abcde"[..], 4).is_err());
        let (url, key) = config().unwrap();
        assert_eq!(
            url,
            "https://github.com/mightyidler/Jack/releases/latest/download/latest.json"
        );
        assert!(verify(&key, "", "JACK.exe", b"unsigned").is_err());
        assert!(stage("../other").is_err());
    }

    #[test]
    #[ignore = "requires the signed installer and manifest created by release CI"]
    fn check_release_assets() -> Result<()> {
        let (_, key) = config()?;
        let dir = std::path::Path::new("artifacts");
        let manifest = std::fs::read(dir.join("latest.json"))?;
        let candidate: Release = serde_json::from_slice(&manifest)?;
        assert_eq!(candidate.version, VERSION);
        assert_eq!(
            candidate.platforms.windows.url,
            release(VERSION).platforms.windows.url
        );
        let json: serde_json::Value = serde_json::from_slice(&manifest)?;
        assert_eq!(
            json["platforms"]["windows-x86_64"],
            json["platforms"]["windows-x86_64-nsis"]
        );
        let file = format!("JACK-{VERSION}-x64-Setup.exe");
        let signature = std::fs::read_to_string(dir.join(format!("{file}.sig")))?;
        assert_eq!(candidate.platforms.windows.signature, signature.trim());
        verify(
            &key,
            &signature,
            &file,
            &std::fs::read(dir.join(file.as_str()))?,
        )
    }

    #[test]
    #[ignore = "network check of the published JACK installer, in memory only"]
    fn check_published_signature() -> Result<()> {
        let client = client()?;
        let (url, key) = config()?;
        let release = latest(&client, &url)?;
        let version = Version::parse(&release.version)?;
        let file = if version.major == 0 {
            format!("Jack_{version}_x64-setup.exe")
        } else {
            format!("JACK-{version}-x64-Setup.exe")
        };
        let target = release.platforms.windows;
        assert_eq!(
            target.url,
            format!("https://github.com/mightyidler/Jack/releases/download/v{version}/{file}")
        );
        let mut bytes = download(&client, &target.url, 128 * 1024 * 1024)?;
        verify(&key, &target.signature, &file, &bytes)?;
        assert!(verify(&key, &target.signature, "renamed.exe", &bytes).is_err());
        bytes.push(0);
        assert!(verify(&key, &target.signature, &file, &bytes).is_err());
        Ok(())
    }
}
