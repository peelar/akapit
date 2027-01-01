//! An installed Mac app checks GitHub off the UI thread. A downloaded update waits for
//! an explicit restart or two uninterrupted minutes in the background.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use rune::{AppHandle, Tx, WakeKey};

use crate::cli::VERSION;
use crate::state::State;

const CHECK: WakeKey = WakeKey::new(6);
const RESTART: WakeKey = WakeKey::new(7);
const CHECK_EVERY: f64 = 300.0;
const QUIET: Duration = Duration::from_secs(120);
const RELEASES: &str = "https://github.com/peelar/akapit/releases";
const HELPER: &str = include_str!("../scripts/update-mac.sh");

pub struct Update {
    bundle: PathBuf,
    cache: PathBuf,
    ready: Option<Release>,
    checking: bool,
    next_check: f64,
    background: Option<Instant>,
    failed: Option<String>,
}

struct Release {
    tag: String,
    work: PathBuf,
}

impl Drop for Release {
    fn drop(&mut self) {
        // After handoff the helper owns this directory, including the rollback copy.
        if !self.work.as_os_str().is_empty() {
            let _ = std::fs::remove_dir_all(&self.work);
        }
    }
}

fn version(text: &str) -> Option<[u64; 3]> {
    let mut parts = text.strip_prefix('v').unwrap_or(text).split('.');
    let mut numbers = [0; 3];
    for number in &mut numbers {
        let part = parts.next()?;
        if !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *number = part.parse().ok()?;
    }
    parts.next().is_none().then_some(numbers)
}

fn output(cmd: &mut Command) -> Result<String, String> {
    let out = cmd.output().map_err(|error| error.to_string())?;
    if !out.status.success() {
        return Err(format!("{}: {}", out.status, String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn helper(mode: &str, bundle: &Path, tag: &str, cache: &Path) -> Command {
    let mut cmd = Command::new("/bin/sh");
    cmd.env("AKAPIT_RELEASES", RELEASES).args(["-c", HELPER, "akapit-update", mode]).arg(bundle).arg(tag).arg(cache);
    cmd
}

enum Check {
    Current,
    Unchanged,
    Ready(Release),
}

fn check(bundle: &Path, cache: &Path, staged: Option<&str>) -> Result<Check, String> {
    let url = output(Command::new("/usr/bin/curl")
        .args(["-q", "-fsSLI", "--proto", "=https", "-m", "20", "-o", "/dev/null", "-w", "%{url_effective}"])
        .arg(format!("{RELEASES}/latest")))?;
    let tag = url.strip_prefix(&format!("{RELEASES}/tag/")).ok_or("Unexpected release URL")?;
    let latest = version(tag).ok_or("Unrecognized release tag")?;
    if latest <= version(VERSION).ok_or("Unknown installed version")? {
        return Ok(Check::Current);
    }
    if Some(tag) == staged {
        return Ok(Check::Unchanged);
    }
    let work = PathBuf::from(output(helper("stage", bundle, tag, cache).arg(std::process::id().to_string()))?);
    if work.parent() != bundle.parent() || !work.file_name().is_some_and(|s| s.as_encoded_bytes().starts_with(b".akapit-update.")) {
        return Err("Unexpected staging directory".into());
    }
    Ok(Check::Ready(Release { tag: tag.into(), work }))
}

impl Update {
    pub fn installed(config: &Path) -> Option<Self> {
        if !cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            return None;
        }
        version(option_env!("AKAPIT_VERSION")?)?;
        let exe = std::env::current_exe().ok()?;
        if !exe.ends_with("Akapit.app/Contents/MacOS/akapit") {
            return None;
        }
        let bundle = exe.ancestors().nth(3)?.to_owned();
        let cache = config.join("updates");
        let failed = std::fs::read_to_string(cache.join("failed")).ok().map(|s| s.trim().to_owned());
        Some(Self { bundle, cache, failed, ready: None, checking: false, next_check: 0.0, background: None })
    }

    pub fn tag(&self) -> Option<&str> {
        Some(&self.ready.as_ref()?.tag)
    }

    pub fn focus(&mut self, focused: bool, tx: &mut Tx) {
        if focused {
            self.cancel_restart(tx);
        } else {
            self.background = Some(Instant::now());
            tx.wake_after_key(RESTART, QUIET);
        }
    }

    pub fn cancel_restart(&mut self, tx: &mut Tx) {
        self.background = None;
        tx.cancel_wake(RESTART);
    }

    fn should_restart(&self, now: Instant) -> bool {
        self.ready.is_some() && self.tag() != self.failed.as_deref()
            && self.background.is_some_and(|at| now.duration_since(at) >= QUIET)
    }

    pub fn poll(&mut self, handle: &AppHandle<State>, clock: f64, tx: &mut Tx) -> bool {
        if clock >= self.next_check && !self.checking {
            self.next_check = clock + CHECK_EVERY;
            tx.wake_at_key(CHECK, self.next_check);
            let (bundle, cache, staged) = (self.bundle.clone(), self.cache.clone(), self.tag().map(str::to_owned));
            let handle = handle.clone();
            self.checking = rune::task::spawn("akapit-update", move || {
                let result = check(&bundle, &cache, staged.as_deref());
                handle.update(move |s: &mut State, tx| {
                    let Some(update) = &mut s.update else { return };
                    update.checking = false;
                    match result {
                        Ok(Check::Ready(release)) => {
                            let failed = update.failed.as_deref() == Some(&release.tag);
                            update.ready = Some(release);
                            if failed {
                                s.show_toast("The update failed. Akapit restored the previous version.", tx);
                            }
                        }
                        Ok(Check::Current) => update.ready = None,
                        Ok(Check::Unchanged) => {}
                        Err(error) => eprintln!("akapit update: {error}"),
                    }
                    tx.request_poll();
                });
            }).is_ok();
        }
        self.should_restart(Instant::now())
    }

    pub fn install(&mut self, automatic: bool) -> Result<(), String> {
        let release = self.ready.as_mut().ok_or("No update is ready.")?;
        if !release.work.join("Akapit.app").is_dir() {
            self.ready = None;
            return Err("The downloaded update is missing. Akapit will check again.".into());
        }
        let mut cmd = helper("install", &self.bundle, &release.tag, &self.cache);
        cmd.arg(&release.work).arg(std::process::id().to_string()).arg(VERSION);
        if automatic {
            cmd.arg("-g");
        }
        for key in ["AKAPIT_CONFIG_DIR", "AKAPIT_SOCKET", "XDG_CONFIG_HOME", "XDG_RUNTIME_DIR"] {
            if let Ok(value) = std::env::var(key) {
                cmd.arg("--env").arg(format!("{key}={value}"));
            }
        }
        cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
            .spawn().map_err(|e| format!("Could not restart Akapit: {e}"))?;
        release.work.clear();
        self.ready = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_compare_numeric_release_versions() {
        assert_eq!(version("v1.2.3"), version("1.2.3"));
        assert!(version("v0.10.0").unwrap() > version("0.9.9").unwrap());
        for tag in ["v0.1", "v1.2.3.4", "v1..3", "v1.2.3-beta", "v1.2.+3", "v0.1.0/download"] {
            assert_eq!(version(tag), None);
        }
    }

    #[test]
    fn automatic_restart_needs_two_minutes_away_and_never_retries_a_failed_release() {
        let start = Instant::now();
        let mut update = Update {
            bundle: PathBuf::new(),
            cache: PathBuf::new(),
            ready: Some(Release { tag: "v1.2.3".into(), work: PathBuf::new() }),
            checking: false,
            next_check: 0.0,
            background: Some(start),
            failed: None,
        };
        let due = start + Duration::from_secs(120);
        assert!(!update.should_restart(due - Duration::from_millis(1)));
        assert!(update.should_restart(due));
        update.failed = Some("v1.2.3".into());
        assert!(!update.should_restart(due));
        update.failed = None;
        update.background = None;
        assert!(!update.should_restart(due));
    }
}
