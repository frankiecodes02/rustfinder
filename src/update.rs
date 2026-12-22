//! Windows only: noticing a newer release on GitHub, and installing it when asked.

use std::{
    env,
    ffi::OsStr,
    fmt, fs, io,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc,
        mpsc::{Receiver, channel},
    },
    thread,
    time::Duration,
};

const RELEASES: &str = "https://github.com/frankiecodes02/rustfinder/releases";
const CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
/// After a failed check. Right after signing in there is often no network yet.
const RETRY_INTERVAL: Duration = Duration::from_secs(10 * 60);
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Version([u32; 3]);

impl Version {
    fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.').map(|part| part.parse().ok());
        let version = [parts.next()??, parts.next()??, parts.next()??];
        parts.next().is_none().then_some(Self(version))
    }

    fn current() -> Self {
        Self::parse(env!("CARGO_PKG_VERSION")).expect("Cargo.toml has a plain version")
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let [major, minor, patch] = self.0;
        write!(f, "{major}.{minor}.{patch}")
    }
}

#[derive(Clone, Copy)]
pub enum State {
    Available(Version),
    Installing(Version),
}

enum Event {
    Found(Version),
    Failed(Version, io::Error),
}

pub struct Updates {
    /// `None` while this is the newest version, as far as is known.
    pub state: Option<State>,
    events: Receiver<Event>,
    send: Arc<dyn Fn(Event) + Send + Sync>,
}

impl Updates {
    /// Look for a newer release now and then. `wake` is called when there is
    /// something to `poll`.
    pub fn watch(wake: impl Fn() + Send + Sync + 'static) -> Self {
        let (outbox, events) = channel();
        let send: Arc<dyn Fn(Event) + Send + Sync> = Arc::new(move |event| {
            let _ = outbox.send(event);
            wake();
        });
        let found = send.clone();
        thread::spawn(move || {
            // Left over if this version was installed by an update.
            let _ = fs::remove_file(setup_path(Version::current()));
            loop {
                let newest = newest();
                if let Ok(Some(version)) = newest
                    && version > Version::current()
                {
                    found(Event::Found(version));
                }
                thread::sleep(if newest.is_ok() { CHECK_INTERVAL } else { RETRY_INTERVAL });
            }
        });
        Self { state: None, events, send }
    }

    /// Take in what happened since the last call. Returns why an update failed.
    pub fn poll(&mut self) -> Option<String> {
        let mut error = None;
        while let Ok(event) = self.events.try_recv() {
            match event {
                Event::Found(_) if matches!(self.state, Some(State::Installing(_))) => {}
                Event::Found(version) => self.state = Some(State::Available(version)),
                Event::Failed(version, e) => {
                    self.state = Some(State::Available(version));
                    error = Some(format!("Could not update: {e}"));
                }
            }
        }
        error
    }

    /// Install the available version. The installer closes this program and
    /// starts the new one.
    pub fn install(&mut self) {
        let Some(State::Available(version)) = self.state else { return };
        self.state = Some(State::Installing(version));
        let send = self.send.clone();
        thread::spawn(move || {
            let error = match run_setup(version) {
                Ok(()) => io::Error::other("the installer did not finish"),
                Err(e) => e,
            };
            send(Event::Failed(version, error));
        });
    }
}

/// The version of the latest release, if there is one.
fn newest() -> io::Result<Option<Version>> {
    // GitHub redirects this address to the page of the latest release. It also
    // redirects from the old name of a renamed project, so follow all the way.
    let latest = format!("{RELEASES}/latest");
    let output = curl(&[
        "--head",
        "--location",
        "--max-time",
        "60",
        "--output",
        "NUL",
        "--write-out",
        "%{url_effective}",
        &latest,
    ])?;
    Ok(version_in(&String::from_utf8_lossy(&output)))
}

fn version_in(release_page: &str) -> Option<Version> {
    Version::parse(release_page.trim().rsplit_once("/tag/v")?.1)
}

fn setup_path(version: Version) -> PathBuf {
    env::temp_dir().join(format!("rustfinder-setup-{version}.exe"))
}

/// Returns once the installer has ended, which it normally outlives us to do.
fn run_setup(version: Version) -> io::Result<()> {
    let path = setup_path(version);
    let url = format!("{RELEASES}/download/v{version}/rustfinder-setup.exe");
    curl(&[
        OsStr::new("--location"),
        "--max-time".as_ref(),
        "600".as_ref(),
        "--output".as_ref(),
        path.as_ref(),
        url.as_ref(),
    ])?;
    // Shows its progress, but asks nothing. See `Updating` in rustfinder.iss.
    Command::new(&path).args(["/SILENT", "/NORESTART", "/UPDATE=1"]).status().map(drop)
}

/// Run the curl that comes with Windows. Fails unless the server reports success.
fn curl(args: &[impl AsRef<OsStr>]) -> io::Result<Vec<u8>> {
    let windows = env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let output = Command::new(Path::new(&windows).join(r"System32\curl.exe"))
        // `--disable` ignores the user's own curl settings, and has to be first.
        .args(["--disable", "--silent", "--show-error", "--fail", "--proto", "=https"])
        .args(["--connect-timeout", "20"])
        .args(args)
        .stdin(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(io::Error::other(String::from_utf8_lossy(&output.stderr).trim().to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newer_versions_compare_by_number() {
        let version = |text| Version::parse(text).unwrap();
        assert!(version("0.1.10") > version("0.1.9"));
        assert!(version("0.2.0") > version("0.1.10"));
        assert!(version("1.0.0") > version("0.9.9"));
        assert_eq!(version("0.1.2").to_string(), "0.1.2");
        assert_eq!(Version::current().to_string(), env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn reads_the_version_from_the_release_page_only() {
        let page = |tag: &str| version_in(&format!("{RELEASES}{tag}"));
        assert_eq!(page("/tag/v0.1.2"), Some(Version([0, 1, 2])));
        // What GitHub answers when there are no releases, and tags of other kinds.
        for other in ["", "/tag/v0.1", "/tag/v0.1.2.3", "/tag/v0.1.2-beta", "/tag/v0.1.2/../x"] {
            assert_eq!(page(other), None, "{other}");
        }
        assert_eq!(version_in(""), None);
    }
}
