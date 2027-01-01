//! File work that stays off the UI thread: saving, noticing when the open file changes on disk,
//! and listing the Markdown files for the sidebar.
//!
//! One thread does all three, in order. Because it also does the saving, it knows the text it
//! wrote, so it can tell an outside edit (an agent, another editor, `git checkout`) from the
//! app's own save without racing it.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::{Duration, Instant, SystemTime};

use crate::front;
use crate::settings::Session;

/// How often the open file is checked for outside changes.
const WATCH_EVERY: Duration = Duration::from_millis(200);
/// How often the sidebar folders are listed again.
const LIST_EVERY: Duration = Duration::from_secs(2);
const SKIPPED_DIRS: &[&str] = &["node_modules", "target", "dist", "build", "vendor"];
const MAX_DEPTH: usize = 6;
const MAX_ENTRIES: usize = 2000;

pub enum Request {
    /// Watch this file. `text` is what the editor holds, so a difference on disk is reported
    /// right away.
    Watch { path: PathBuf, text_hash: u64 },
    Unwatch,
    Save { path: PathBuf, text: String, revision: u64 },
    /// Write a small file of the app's own, or remove it when there is nothing to keep.
    Keep { path: PathBuf, text: Option<String> },
    Persist { dir: PathBuf, session: Session },
    Flush(Sender<bool>),
    /// The folders to list in the sidebar.
    List(Vec<Root>),
}

#[derive(Debug, PartialEq)]
pub enum Event {
    Saved { path: PathBuf, revision: u64, error: Option<String> },
    /// The watched file holds text the app did not write.
    Changed { path: PathBuf, text: String },
    Listed(Vec<Section>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Root {
    pub title: String,
    pub dir: PathBuf,
    pub recursive: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    pub title: String,
    pub dir: PathBuf,
    /// Newest first, by front matter date, else by when the file last changed.
    pub entries: Vec<Entry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    pub title: String,
    pub draft: bool,
    pub date: String,
}

pub fn text_hash(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

#[derive(Clone)]
pub struct Disk {
    requests: Sender<Request>,
}

impl Disk {
    pub fn start(on_event: impl Fn(Event) + Send + 'static) -> Disk {
        let (requests, inbox) = mpsc::channel::<Request>();
        std::thread::spawn(move || {
            // A failed write blocks an update until the same file has been saved successfully.
            let mut failed = HashSet::new();
            let mut watched: Option<Watched> = None;
            let mut roots: Vec<Root> = Vec::new();
            // Nothing to list yet is not news; a new set of folders always is.
            let mut listed: Option<Vec<Section>> = Some(Vec::new());
            let mut heads: HashMap<PathBuf, (Stamp, Entry)> = HashMap::new();
            let mut list_due = Instant::now();
            loop {
                match inbox.recv_timeout(WATCH_EVERY) {
                    Ok(Request::Watch { path, text_hash }) => watched = Some(Watched { path, stamp: None, hash: text_hash }),
                    Ok(Request::Unwatch) => watched = None,
                    Ok(Request::Save { path, text, revision }) => {
                        let error = write(&path, &text).err().map(|e| format!("Could not save {}: {e}", path.display()));
                        if let Some(w) = watched.as_mut().filter(|w| w.path == path && error.is_none()) {
                            w.hash = self::text_hash(&text);
                            w.stamp = stamp(&path);
                        }
                        list_due = Instant::now();
                        record_write(&mut failed, &path, error.is_none());
                        on_event(Event::Saved { path, revision, error });
                    }
                    Ok(Request::Keep { path, text }) => {
                        let saved = match text {
                            Some(text) => write(&path, &text).is_ok(),
                            None => match std::fs::remove_file(&path) {
                                Ok(()) => true,
                                Err(error) => error.kind() == std::io::ErrorKind::NotFound,
                            },
                        };
                        record_write(&mut failed, &path, saved);
                    }
                    Ok(Request::Persist { dir, session }) => {
                        record_write(&mut failed, &dir, session.save(&dir).is_ok());
                    }
                    Ok(Request::Flush(reply)) => {
                        let _ = reply.send(failed.is_empty());
                    }
                    Ok(Request::List(new_roots)) => {
                        roots = new_roots;
                        listed = None;
                        list_due = Instant::now();
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
                if let Some(w) = &mut watched {
                    let now = stamp(&w.path);
                    if now != w.stamp {
                        w.stamp = now;
                        // A file that is gone, or caught mid-write, is left alone until it reads.
                        if let Ok(text) = std::fs::read_to_string(&w.path) {
                            let hash = self::text_hash(&text);
                            if hash != w.hash {
                                w.hash = hash;
                                on_event(Event::Changed { path: w.path.clone(), text });
                            }
                        }
                    }
                }
                if Instant::now() >= list_due {
                    list_due = Instant::now() + LIST_EVERY;
                    let sections: Vec<Section> = roots.iter().map(|root| list(root, &mut heads)).collect();
                    if listed.as_ref() != Some(&sections) {
                        listed = Some(sections.clone());
                        on_event(Event::Listed(sections));
                    }
                }
            }
        });
        Disk { requests }
    }

    /// Only used at restart. The worker answers after all previously queued writes.
    pub fn flush(&self) -> Result<(), String> {
        let (reply, result) = mpsc::channel();
        self.send(Request::Flush(reply));
        match result.recv_timeout(Duration::from_millis(500)) {
            Ok(true) => Ok(()),
            Ok(false) => Err("Akapit could not save all changes. Check file permissions before updating.".into()),
            Err(_) => Err("Akapit is still saving. Try again in a moment.".into()),
        }
    }

    pub fn send(&self, request: Request) {
        self.requests.send(request).ok();
    }
}

fn record_write(failed: &mut HashSet<PathBuf>, path: &Path, saved: bool) {
    if saved {
        failed.remove(path);
    } else {
        failed.insert(path.to_owned());
    }
}

struct Watched {
    path: PathBuf,
    stamp: Option<Stamp>,
    hash: u64,
}

type Stamp = (SystemTime, u64);

fn stamp(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

fn write(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, text)
}

/// Lists the folders on the calling thread, for the moments that need the answer at once.
pub fn list_now(roots: &[Root]) -> Vec<Section> {
    let mut heads = HashMap::new();
    roots.iter().map(|root| list(root, &mut heads)).collect()
}

fn list(root: &Root, heads: &mut HashMap<PathBuf, (Stamp, Entry)>) -> Section {
    let mut files = Vec::new();
    walk(&root.dir, root.recursive, 0, &mut files);
    let mut entries: Vec<Entry> = files.into_iter().filter_map(|path| entry(path, heads)).collect();
    entries.sort_by(|a, b| b.date.cmp(&a.date).then_with(|| a.title.cmp(&b.title)));
    Section { title: root.title.clone(), dir: root.dir.clone(), entries }
}

fn walk(dir: &Path, recursive: bool, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(read) = std::fs::read_dir(dir) else { return };
    for item in read.flatten() {
        if out.len() >= MAX_ENTRIES {
            return;
        }
        let path = item.path();
        let name = item.file_name();
        let name = name.to_string_lossy();
        let Ok(kind) = item.file_type() else { continue };
        if kind.is_dir() {
            if recursive && depth < MAX_DEPTH && !name.starts_with('.') && !SKIPPED_DIRS.contains(&&*name) {
                walk(&path, recursive, depth + 1, out);
            }
        } else if is_markdown(&path) {
            out.push(path);
        }
    }
}

pub const MARKDOWN_EXTENSIONS: &[&str] = &["md", "markdown", "mdx"];

pub fn is_markdown(path: &Path) -> bool {
    path.extension().is_some_and(|ext| MARKDOWN_EXTENSIONS.iter().any(|suffix| ext.eq_ignore_ascii_case(suffix)))
}

/// A file's sidebar row. Only the start of the file is read, and only when the file changed
/// since the last listing.
fn entry(path: PathBuf, heads: &mut HashMap<PathBuf, (Stamp, Entry)>) -> Option<Entry> {
    let now = stamp(&path)?;
    if let Some((seen, entry)) = heads.get(&path)
        && *seen == now
    {
        return Some(entry.clone());
    }
    let mut head = Vec::with_capacity(2048);
    std::fs::File::open(&path).ok()?.take(2048).read_to_end(&mut head).ok()?;
    let head = String::from_utf8_lossy(&head);
    let front = head.strip_prefix("---").map(|rest| front::parse(rest.split("\n---").next().unwrap_or(rest))).unwrap_or_default();
    let heading = || head.lines().find_map(|l| l.strip_prefix("# ")).map(|t| t.trim().to_string());
    let entry = Entry {
        title: front.title.or_else(heading).unwrap_or_else(|| crate::doc::file_title(&path)),
        draft: front.draft,
        date: front.date.unwrap_or_else(|| front::date_of(now.0)),
        path: path.clone(),
    };
    heads.insert(path, (now, entry.clone()));
    Some(entry)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::Receiver;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("akapit-disk-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn start() -> (Disk, Receiver<Event>) {
        let (events, inbox) = mpsc::channel();
        (Disk::start(move |event| events.send(event).unwrap()), inbox)
    }

    fn next(inbox: &Receiver<Event>) -> Event {
        inbox.recv_timeout(Duration::from_secs(5)).expect("an event within five seconds")
    }

    #[test]
    fn restart_waits_for_drafts_reviews_and_the_last_session() {
        let dir = temp_dir("restart");
        let (disk, _inbox) = start();
        let file = dir.join("post.md");
        let review = dir.join("review.json");
        let session = Session { file: Some(file.clone()), ..Default::default() };
        disk.send(Request::Save { path: file.clone(), text: "saved".into(), revision: 1 });
        disk.send(Request::Keep { path: review.clone(), text: Some("[]".into()) });
        disk.send(Request::Persist { dir: dir.clone(), session: Session::default() });
        disk.send(Request::Persist { dir: dir.clone(), session: session.clone() });
        disk.flush().unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "saved");
        assert_eq!(std::fs::read_to_string(&review).unwrap(), "[]");
        assert_eq!(Session::load(&dir), session);

        disk.send(Request::Keep { path: file.join("unwritable"), text: Some("[]".into()) });
        assert!(disk.flush().is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn its_own_save_is_not_reported_as_an_outside_change_but_a_real_one_is() {
        let dir = temp_dir("watch");
        let file = dir.join("post.md");
        std::fs::write(&file, "first").unwrap();
        let (disk, inbox) = start();
        disk.send(Request::Watch { path: file.clone(), text_hash: text_hash("first") });

        disk.send(Request::Save { path: file.clone(), text: "second, typed in the app".into(), revision: 7 });
        assert_eq!(next(&inbox), Event::Saved { path: file.clone(), revision: 7, error: None });
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "second, typed in the app");
        assert!(inbox.recv_timeout(WATCH_EVERY * 3).is_err(), "saving must not echo back as a change");

        std::fs::write(&file, "third, written by an agent").unwrap();
        assert_eq!(next(&inbox), Event::Changed { path: file.clone(), text: "third, written by an agent".into() });

        // Text that already differs when watching starts is reported without waiting for a write.
        disk.send(Request::Watch { path: file.clone(), text_hash: text_hash("what the editor holds") });
        assert_eq!(next(&inbox), Event::Changed { path: file.clone(), text: "third, written by an agent".into() });
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_failed_save_says_why() {
        let dir = temp_dir("fail");
        std::fs::write(dir.join("not-a-folder"), "").unwrap();
        let (disk, inbox) = start();
        let path = dir.join("not-a-folder/post.md");
        disk.send(Request::Save { path: path.clone(), text: "x".into(), revision: 1 });
        let Event::Saved { error: Some(error), .. } = next(&inbox) else { panic!("expected a failed save") };
        assert!(error.contains("Could not save") && error.contains("post.md"), "{error}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn listing_reads_titles_and_dates_sorts_newest_first_and_follows_changes() {
        let dir = temp_dir("list");
        std::fs::create_dir_all(dir.join("nested/deeper")).unwrap();
        std::fs::create_dir_all(dir.join("node_modules/pkg")).unwrap();
        std::fs::write(dir.join("old.md"), "---\ntitle: \"Old post\"\ndate: 2024-01-05\n---\nbody").unwrap();
        std::fs::write(dir.join("new.md"), "---\ntitle: New draft\ndate: 2026-12-30\ndraft: true\n---\n").unwrap();
        std::fs::write(dir.join("nested/deeper/untitled.md"), "# From the heading\n").unwrap();
        std::fs::write(dir.join("node_modules/pkg/README.md"), "# Not mine\n").unwrap();
        std::fs::write(dir.join("notes.txt"), "not markdown").unwrap();

        let (disk, inbox) = start();
        disk.send(Request::List(vec![Root { title: "Posts".into(), dir: dir.clone(), recursive: true }]));
        let Event::Listed(sections) = next(&inbox) else { panic!("expected a listing") };
        let rows: Vec<(&str, bool)> = sections[0].entries.iter().map(|e| (e.title.as_str(), e.draft)).collect();
        // The untitled file has no date, so it sorts by today's date, ahead of both dated posts.
        assert_eq!(rows, [("From the heading", false), ("New draft", true), ("Old post", false)]);

        std::fs::write(dir.join("old.md"), "---\ntitle: \"Old post, retitled\"\ndate: 2024-01-05\n---\nbody").unwrap();
        let Event::Listed(sections) = next(&inbox) else { panic!("expected a new listing after the edit") };
        assert_eq!(sections[0].entries[2].title, "Old post, retitled");

        disk.send(Request::List(vec![Root { title: "Flat".into(), dir: dir.clone(), recursive: false }]));
        let Event::Listed(sections) = next(&inbox) else { panic!("expected the flat listing") };
        assert_eq!(sections[0].entries.len(), 2, "a flat listing leaves nested folders out");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
