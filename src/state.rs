//! Everything the window shows and the things that change it.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use rune::{AppHandle, Family, ScrollAlign, ScrollGlide, TextEdit, Tx, WakeKey};
use rune_kit::MarkdownStyle;
use serde_json::{Value, json};

use crate::commands;
use crate::disk::{self, Disk, Root, Section};
use crate::doc::Doc;
use crate::find::{self, Find};
use crate::front;
use crate::ipc::{self, Reply, Request, Target};
use crate::md;
use crate::review::{self, Review};
use crate::settings::{Session, Settings};
use crate::site::{self, DevServer, ServerEvent, Site};
use crate::theme::{Theme, Themes, Typography};
use crate::webview::WebPane;

const AUTOSAVE: WakeKey = WakeKey::new(1);
const TOAST: WakeKey = WakeKey::new(2);
const FLASH: WakeKey = WakeKey::new(3);
const WEB: WakeKey = WakeKey::new(4);
const REVEAL: WakeKey = WakeKey::new(5);

/// How long after the last keystroke the text is saved. Short enough that a dev server's reload
/// feels like part of typing, long enough not to save on every letter.
const AUTOSAVE_AFTER: Duration = Duration::from_millis(250);
const TOAST_FOR: f64 = 4.0;
const FLASH_FOR: f64 = 2.5;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ViewMode {
    /// The editor alone.
    Write,
    /// The editor beside the rendered Markdown.
    Preview,
    /// The editor beside the page on the site's dev server.
    Site,
}

impl ViewMode {
    pub const ALL: [ViewMode; 3] = [ViewMode::Write, ViewMode::Preview, ViewMode::Site];

    pub fn id(self) -> &'static str {
        match self {
            ViewMode::Write => "write",
            ViewMode::Preview => "preview",
            ViewMode::Site => "site",
        }
    }

    pub fn from_id(id: &str) -> Option<ViewMode> {
        ViewMode::ALL.into_iter().find(|v| v.id() == id)
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ServerStatus {
    Stopped,
    Starting,
    Ready,
    Failed(String),
}

impl ServerStatus {
    pub fn id(&self) -> &'static str {
        match self {
            ServerStatus::Stopped => "stopped",
            ServerStatus::Starting => "starting",
            ServerStatus::Ready => "ready",
            ServerStatus::Failed(_) => "failed",
        }
    }
}

/// The list that goes to files, commands, headings and themes, or asks for a new post's title.
pub struct Palette {
    pub mode: PaletteMode,
    pub items: Vec<PaletteItem>,
    /// Indexes into `items` that match the query, best first.
    pub hits: Vec<usize>,
    pub active: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PaletteMode {
    /// Files, headings, commands and themes.
    Go,
    /// Commands and themes only.
    Commands,
    NewPost,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaletteItem {
    /// `file:<path>`, `cmd:<id>`, `head:<byte offset>`, `theme:<id>`, `new:<collection>` or `choose-folder:`.
    pub id: String,
    pub label: String,
    pub detail: String,
}

pub struct State {
    pub handle: Option<AppHandle<State>>,
    pub config_dir: PathBuf,
    pub update: Option<crate::update::Update>,
    pub picking_file: bool,
    pub settings: Settings,
    pub session: Session,
    pub themes: Themes,
    /// The preview style of each theme, in the order of `themes.all`.
    pub md_styles: Vec<MarkdownStyle>,
    pub doc: Doc,
    pub disk: Option<Disk>,
    pub sections: Vec<Section>,
    pub site: Option<Site>,
    /// Why `akapit.toml` could not be read, when it is there but broken.
    pub site_error: Option<String>,
    pub server: Option<DevServer>,
    pub server_status: ServerStatus,
    pub view: ViewMode,
    pub focus_mode: bool,
    /// Shows the field that adds a property on a document that has none yet.
    pub adding_property: bool,
    pub palette: Option<Palette>,
    /// What is typed in the palette. It lives outside `palette` so the field always has a text
    /// to bind to, even in the frame the palette closes.
    pub palette_query: TextEdit,
    pub toast: Option<String>,
    /// `akapit open --wait` callers, answered when their file is closed.
    pub waiters: Vec<(PathBuf, Reply)>,
    pub web: WebPane,
    /// The passage a note is being written about, and what is typed for it so far.
    pub note_draft: Option<Range<usize>>,
    pub note_text: TextEdit,
    /// `akapit review --wait` callers, answered when the writer adds or settles something.
    review_waiters: Vec<Reply>,
    /// Whether the writer added or settled something no agent has read yet. The next
    /// `akapit review --wait` is answered at once then.
    review_unread: bool,
    /// Whether a review of the open document is on disk, to remove once nothing is pending.
    review_stored: bool,
    /// The find bar, when it is open, and what is typed in its two fields.
    pub find: Option<Find>,
    pub find_query: TextEdit,
    pub find_with: TextEdit,
    save_due: Option<f64>,
    /// The block of the text the preview was last scrolled to.
    preview_at: Option<usize>,
    /// The heading the site's page was last scrolled to, and whether it still has to be once
    /// the page has loaded.
    site_at: Option<String>,
    site_follow_due: bool,
    /// Set when the caret should be brought into view by the next frame, for changes made
    /// where there is no frame to ask.
    reveal_due: bool,
    toast_until: f64,
    flash_until: f64,
    /// What the window's title bar currently says, to change it only when it differs.
    title_shown: String,
    edited_shown: bool,
}

/// What the app should show when it starts.
#[derive(Default, Clone, Debug, PartialEq)]
pub struct Launch {
    pub open: Option<PathBuf>,
    /// Do everything on the calling thread and start nothing in the background, so a headless
    /// render shows the finished window in its first frame.
    pub headless: bool,
    /// What a headless render shows instead of what the last session left.
    pub view: Option<ViewMode>,
    pub theme: Option<String>,
    pub focus: bool,
    pub palette: bool,
}

impl State {
    pub fn new(handle: Option<AppHandle<State>>, launch: &Launch) -> State {
        let config_dir = crate::settings::config_dir();
        let (settings, settings_error) = Settings::load(&config_dir);
        let session = if launch.headless { Session::default() } else { Session::load(&config_dir) };
        let (themes, theme_errors) = Themes::load(&config_dir.join("themes"));
        let view = launch.view.or_else(|| ViewMode::from_id(&session.view)).unwrap_or(ViewMode::Write);
        if !session.spell_languages.is_empty() {
            rune::spell::set_languages(&session.spell_languages);
        }
        // A press on text in the site's page puts the caret on that text here.
        let on_press = handle.clone().map(|handle| -> crate::webview::OnPress { Box::new(move |text, before| handle.update(move |s: &mut State, tx| s.site_pressed(&text, &before, tx))) });
        let mut state = State {
            handle,
            config_dir,
            update: None,
            picking_file: false,
            settings,
            session,
            themes,
            md_styles: Vec::new(),
            doc: Doc::scratch(),
            disk: None,
            sections: Vec::new(),
            site: None,
            site_error: None,
            server: None,
            server_status: ServerStatus::Stopped,
            view,
            focus_mode: launch.focus,
            adding_property: false,
            palette: None,
            palette_query: TextEdit::new(""),
            toast: settings_error.or_else(|| theme_errors.into_iter().next()),
            waiters: Vec::new(),
            web: WebPane::new(on_press),
            note_draft: None,
            note_text: TextEdit::new(""),
            review_waiters: Vec::new(),
            review_unread: false,
            review_stored: false,
            find: None,
            find_query: TextEdit::new(""),
            find_with: TextEdit::new(""),
            save_due: None,
            preview_at: None,
            site_at: None,
            site_follow_due: false,
            reveal_due: launch.focus,
            toast_until: f64::MAX,
            flash_until: 0.0,
            title_shown: String::new(),
            edited_shown: false,
        };
        state.restyle();

        if !launch.headless
            && let Some(handle) = state.handle.clone()
        {
            state.disk = Some(Disk::start(move |event| handle.update(move |s: &mut State, tx| s.disk_event(event, tx))));
        }
        // Only an explicit path can name a file that hasn't been created yet.
        state.session.folder = state.session.folder.filter(|path| path.is_dir());
        state.session.file = state.session.file.filter(|file| file.is_file() && state.session.folder.as_ref().is_none_or(|dir| file.starts_with(dir)));
        let start = launch.open.clone().or_else(|| state.session.file.clone()).or_else(|| state.session.folder.clone());
        if let Some(path) = start
            && let Err(error) = state.show_path(&path)
        {
            state.toast = Some(error);
        }
        if launch.headless {
            state.sections = disk::list_now(&state.roots());
        }
        if let Some(theme) = &launch.theme
            && let Err(error) = state.set_theme(theme)
        {
            state.toast = Some(error);
        }
        if launch.palette {
            state.open_palette(PaletteMode::Go);
        }
        state
    }

    // ---------------------------------------------------------------- appearance

    pub fn typography(&self) -> Typography {
        Typography {
            size: (self.settings.font_size + self.session.zoom).clamp(10.0, 48.0),
            line_height: self.settings.line_height,
            font: self.settings.font.as_deref().map(Family::intern),
        }
    }

    /// Rebuilds what depends on the themes and the type size.
    fn restyle(&mut self) {
        let typography = self.typography();
        self.md_styles = self.themes.all.iter().map(|theme| theme.markdown_style(&typography)).collect();
    }

    /// The theme to draw with, and its preview style.
    pub fn theme(&self, system_dark: bool) -> (&Rc<Theme>, &MarkdownStyle) {
        let theme = self.themes.resolve(&self.session.theme, &self.settings.light, &self.settings.dark, system_dark);
        let index = self.themes.all.iter().position(|t| Rc::ptr_eq(t, theme)).unwrap_or(0);
        (theme, &self.md_styles[index])
    }

    pub fn set_theme(&mut self, choice: &str) -> Result<(), String> {
        if choice != "auto" && self.themes.get(choice).is_none() {
            let known: Vec<&str> = self.themes.all.iter().map(|t| t.id.as_str()).collect();
            return Err(format!("No theme named {choice}. Themes: auto, {}", known.join(", ")));
        }
        self.session.theme = self.themes.get(choice).map_or_else(|| "auto".to_string(), |t| t.id.clone());
        self.persist();
        Ok(())
    }

    /// Reads settings and themes again, after the user (or an agent) edited them.
    pub fn reload_config(&mut self) {
        let (settings, settings_error) = Settings::load(&self.config_dir);
        let (themes, theme_errors) = Themes::load(&self.config_dir.join("themes"));
        self.settings = settings;
        self.themes = themes;
        self.restyle();
        if let Some(error) = settings_error.or_else(|| theme_errors.into_iter().next()) {
            self.toast = Some(error);
            self.toast_until = f64::MAX;
        }
    }

    pub fn zoom(&mut self, by: f32) {
        self.session.zoom = if by == 0.0 { 0.0 } else { (self.session.zoom + by).clamp(-6.0, 16.0) };
        self.restyle();
        self.persist();
    }

    pub fn show_toast(&mut self, message: impl Into<String>, tx: &mut Tx) {
        self.toast = Some(message.into());
        self.toast_until = tx.clock() + TOAST_FOR;
        tx.wake_after_key(TOAST, Duration::from_secs_f64(TOAST_FOR));
    }

    // ---------------------------------------------------------------- opening

    /// An empty file is still a document. Only the unused scratch buffer gets the start screen.
    pub fn welcoming(&self) -> bool {
        self.doc.path.is_none() && !self.doc.dirty() && !self.focus_mode && !self.adding_property && self.find.is_none()
    }

    /// Opens a file or folder and brings the editor to it.
    pub fn open(&mut self, path: &Path, tx: &mut Tx) -> Result<(), String> {
        let was = self.doc.path.clone();
        self.show_path(path)?;
        if !self.welcoming() {
            tx.focus_when_shown("editor", false);
        }
        if self.doc.path != was {
            tx.scroll_to_instant("editor-scroll", 0.0, 0.0);
        }
        self.reveal_caret(tx);
        Ok(())
    }

    fn show_path(&mut self, path: &Path) -> Result<(), String> {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        if path.is_dir() {
            self.session.folder = Some(path.clone());
            let inside = self.doc.path.as_ref().is_some_and(|p| p.starts_with(&path));
            if !inside {
                // Look in the new site's collections before committing the new session.
                self.sync_site(&path);
                if let Some(file) = disk::list_now(&self.roots()).into_iter().flat_map(|s| s.entries).next() {
                    return self.show_file(file.path);
                }
                // An empty folder has no document to replace the previous folder's file.
                if self.doc.path.is_some() {
                    self.close_doc();
                    self.doc = Doc::scratch();
                    self.review_stored = false;
                    self.review_unread = false;
                    self.adding_property = false;
                    self.find = None;
                    self.focus_mode = false;
                }
                self.session.file = None;
            }
            self.sync_place();
            return Ok(());
        }
        if self.session.folder.as_ref().is_some_and(|folder| !path.starts_with(folder)) {
            self.session.folder = None;
        }
        self.show_file(path)
    }

    fn show_file(&mut self, path: PathBuf) -> Result<(), String> {
        if self.doc.path.as_ref() == Some(&path) {
            self.refresh_site();
            return Ok(());
        }
        // A path that does not exist yet opens empty and is created by the first save.
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(format!("Could not open {}: {e}", path.display())),
        };
        self.close_doc();
        self.adding_property = false;
        self.doc = Doc::from_text(Some(path.clone()), text);
        let review = Review::load(&self.config_dir, &path, self.doc.body());
        self.review_stored = !review.items.is_empty();
        self.review_unread = review.items.iter().any(review::Item::by_writer);
        self.doc.set_review(review);
        self.refind();
        self.sync_site(&path);
        self.session.file = Some(path);
        self.sync_place();
        Ok(())
    }

    /// Saves and lets go of the open document, answering anyone waiting for it.
    fn close_doc(&mut self) {
        self.save_now();
        self.save_due = None;
        self.note_draft = None;
        let closed = self.doc.path.clone();
        let (done, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut self.waiters).into_iter().partition(|(path, _)| Some(path) == closed.as_ref());
        self.waiters = waiting;
        for (path, reply) in done {
            reply(ipc::ok(json!({ "closed": path })));
        }
    }

    /// Answers every waiting caller, before the app goes away.
    pub fn release_waiters(&mut self) {
        self.save_now();
        for (path, reply) in std::mem::take(&mut self.waiters) {
            reply(ipc::ok(json!({ "closed": path })));
        }
        let review = self.review_json();
        for reply in std::mem::take(&mut self.review_waiters) {
            reply(ipc::ok(review.clone()));
        }
    }

    fn sync_site(&mut self, anchor: &Path) {
        let found = Site::find(anchor);
        let (site, error) = match found {
            Some(Ok(site)) => (Some(site), None),
            Some(Err(error)) => (None, Some(error)),
            None => (None, None),
        };
        let server = |site: &Option<Site>| site.as_ref().map(|s| (s.root.clone(), s.config.site.clone()));
        if server(&site) != server(&self.site) {
            self.server = None;
            self.server_status = ServerStatus::Stopped;
        }
        self.site = site;
        self.site_error = error;
    }

    /// Reads the site's `akapit.toml` again, for one written or changed while its file was open.
    pub fn refresh_site(&mut self) {
        let Some(anchor) = self.doc.path.clone().or_else(|| self.session.folder.clone()) else { return };
        self.sync_site(&anchor);
        if self.view == ViewMode::Site {
            self.ensure_server();
        }
        if let Some(disk) = &self.disk {
            disk.send(disk::Request::List(self.roots()));
        }
    }

    /// Update the sidebar, watcher and saved session once the file and folder are settled.
    fn sync_place(&mut self) {
        if self.view == ViewMode::Site {
            self.ensure_server();
        }
        if let Some(disk) = &self.disk {
            disk.send(disk::Request::List(self.roots()));
            match &self.doc.path {
                Some(path) => disk.send(disk::Request::Watch { path: path.clone(), text_hash: disk::text_hash(&self.doc.text()) }),
                None => disk.send(disk::Request::Unwatch),
            }
        }
        self.persist();
    }

    /// The folders the sidebar lists: the site's collections, else the opened folder, else the
    /// folder of the open file.
    pub fn roots(&self) -> Vec<Root> {
        let folder = self.session.folder.as_ref();
        if let Some(site) = self.site.as_ref().filter(|site| !site.config.collections.is_empty() && folder.is_none_or(|f| *f == site.root)) {
            return site.config.collections.iter().map(|c| Root { title: c.name.clone(), dir: site.root.join(&c.dir), recursive: true }).collect();
        }
        let name = |dir: &Path| dir.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if let Some(folder) = folder {
            return vec![Root { title: name(folder), dir: folder.clone(), recursive: true }];
        }
        match self.doc.path.as_deref().and_then(Path::parent) {
            Some(dir) => vec![Root { title: name(dir), dir: dir.to_path_buf(), recursive: false }],
            None => Vec::new(),
        }
    }

    fn persist(&self) {
        if let Some(disk) = &self.disk {
            let session = Session { view: self.view.id().into(), ..self.session.clone() };
            disk.send(disk::Request::Persist { dir: self.config_dir.clone(), session });
        }
    }

    // ---------------------------------------------------------------- editing

    /// Runs after every change to the text, typed or made by a command.
    pub fn text_changed(&mut self, tx: &mut Tx) {
        self.doc.refresh();
        self.doc.touched = None;
        self.refind();
        self.follow_caret(tx);
        if self.settings.autosave && self.doc.path.is_some() {
            self.save_due = Some(tx.clock() + AUTOSAVE_AFTER.as_secs_f64());
            tx.wake_after_key(AUTOSAVE, AUTOSAVE_AFTER);
        }
    }

    /// Runs after the field of property `index` changed.
    pub fn props_changed(&mut self, index: usize, tx: &mut Tx) {
        self.doc.props.revision += 1;
        self.doc.typed_in_property(index);
        self.text_changed(tx);
    }

    /// Takes back the last change to the text or a property, or with `again` makes it again.
    pub fn undo(&mut self, again: bool, tx: &mut Tx) {
        let review = self.doc.review.revision;
        let changed = if again { self.doc.redo() } else { self.doc.undo() };
        if changed {
            self.text_changed(tx);
            self.reveal_caret(tx);
        }
        // Undoing an accept brings its suggestion back; an agent waiting for news hears of it.
        if self.doc.review.revision != review {
            self.review_changed(true);
        }
    }

    pub fn toggle_property(&mut self, index: usize, tx: &mut Tx) {
        self.doc.props.toggle(index);
        self.text_changed(tx);
    }

    pub fn remove_property(&mut self, index: usize, tx: &mut Tx) {
        self.doc.props.remove(index);
        self.text_changed(tx);
    }

    /// Adds what is typed in the add field and moves on to the new row's value. With nothing
    /// typed, Return goes on to the text.
    pub fn add_property(&mut self, tx: &mut Tx) {
        match self.doc.props.add_typed() {
            Some(index) => {
                self.text_changed(tx);
                let empty = self.doc.props.rows[index].edit.text.is_empty();
                tx.focus_when_shown(if empty { format!("prop:{index}") } else { "prop-add".to_string() }, false);
            }
            None => tx.focus("editor", false),
        }
    }

    /// Runs after the caret moves.
    pub fn caret_moved(&mut self, tx: &mut Tx) {
        if self.focus_mode && self.settings.typewriter {
            self.reveal_caret(tx);
        }
        self.follow_caret(tx);
    }

    /// The key of the preview's rendering of block `index` of the text.
    pub fn preview_key(index: usize) -> String {
        format!("preview-block-{index}")
    }

    /// Scrolls the preview to the paragraph the caret is in, and the site's page to the section
    /// it is in, when the caret moved to another.
    fn follow_caret(&mut self, tx: &mut Tx) {
        let caret = self.doc.edit.focus;
        if self.view == ViewMode::Site && !self.focus_mode {
            let heading = self.doc.scan.heading_path(caret).last().map(|h| h.title.clone());
            if heading != self.site_at {
                self.site_at = heading;
                self.site_follow_due = true;
                tx.request_poll();
            }
        }
        if self.view != ViewMode::Preview || self.focus_mode {
            return;
        }
        let blocks = &self.doc.scan.blocks;
        // Between two paragraphs, the one above is the one being left.
        let at = blocks.partition_point(|block| block.start <= caret).checked_sub(1);
        if at != self.preview_at {
            self.preview_at = at;
            if let Some(index) = at {
                tx.scroll_key_glide(State::preview_key(index), ScrollAlign::Center, ScrollGlide::new());
            }
        }
    }

    /// Glides the editor so the caret's line sits in the middle.
    pub fn reveal_caret(&mut self, tx: &mut Tx) {
        tx.scroll_key_glide("caret-line", ScrollAlign::Center, ScrollGlide::new());
    }

    /// Hands the text to the disk thread if it differs from the file.
    pub fn save_now(&mut self) {
        let (Some(path), Some(disk)) = (&self.doc.path, &self.disk) else { return };
        if self.doc.dirty() && self.doc.conflict.is_none() {
            disk.send(disk::Request::Save { path: path.clone(), text: self.doc.text(), revision: self.doc.revision() });
            // The passages moved with the text, so what is stored about them has to follow.
            self.store_review();
        }
    }

    // ---------------------------------------------------------------- review

    /// Writes the pending suggestions and notes beside the settings, or removes what was
    /// written once nothing is pending.
    fn store_review(&mut self) {
        let (Some(path), Some(disk)) = (&self.doc.path, &self.disk) else { return };
        let text = self.doc.review.stored(&self.doc.edit.text);
        if text.is_some() || self.review_stored {
            self.review_stored = text.is_some();
            disk.send(disk::Request::Keep { path: Review::file(&self.config_dir, path), text });
        }
    }

    /// Runs after a suggestion or note was added or settled. The writer's own changes are news
    /// for an agent that waits for them.
    fn review_changed(&mut self, by_writer: bool) {
        self.store_review();
        if by_writer {
            let review = self.review_json();
            let mut read = false;
            for reply in std::mem::take(&mut self.review_waiters) {
                // A caller that gave up waiting has not read anything.
                read |= reply(ipc::ok(review.clone()));
            }
            self.review_unread = !read;
        }
    }

    /// Accepts, or rejects and resolves, one suggestion or note.
    pub fn settle(&mut self, id: u32, accept: bool, by_writer: bool, tx: &mut Tx) -> Result<(), String> {
        let outcome = self.doc.settle(id, accept).ok_or_else(|| format!("Nothing pending has the id {id}. `akapit review` lists what is."))?;
        if outcome == "accepted" {
            self.text_changed(tx);
        }
        self.review_changed(by_writer);
        Ok(())
    }

    /// Accepts or rejects every suggestion. Notes stay.
    pub fn settle_suggestions(&mut self, accept: bool, by_writer: bool, tx: &mut Tx) {
        // Last first, so accepting one does not move the passages still to come.
        let ids: Vec<u32> = self.doc.review.items.iter().rev().filter(|item| item.suggestion().is_some()).map(|item| item.id).collect();
        for id in ids {
            self.doc.settle(id, accept);
        }
        if accept {
            self.text_changed(tx);
        }
        self.review_changed(by_writer);
    }

    /// Accepts or rejects the suggestion (or resolves the note) the caret is on and moves on to
    /// the next. With the caret on none, it goes to the next one first, so nothing is settled
    /// unseen.
    pub fn settle_at_caret(&mut self, accept: bool, tx: &mut Tx) {
        self.doc.refresh();
        match self.doc.review.at(self.doc.edit.focus).map(|item| item.id) {
            Some(id) => {
                self.settle(id, accept, true, tx).ok();
                if let Some(next) = self.doc.review.step(self.doc.edit.focus, true).map(|item| item.start) {
                    self.go_to(next, tx);
                }
            }
            None => self.review_step(true, tx),
        }
    }

    /// Moves the caret to the next or the previous suggestion or note.
    pub fn review_step(&mut self, forward: bool, tx: &mut Tx) {
        self.doc.refresh();
        match self.doc.review.step(self.doc.edit.focus, forward).map(|item| item.start) {
            Some(at) => self.go_to(at, tx),
            None => self.show_toast("No suggestions or notes here.", tx),
        }
    }

    fn go_to(&mut self, at: usize, tx: &mut Tx) {
        self.doc.edit.set_caret(at);
        tx.focus("editor", false);
        self.reveal_caret(tx);
        self.follow_caret(tx);
    }

    /// Opens the field that takes a note about the selection, or the caret's paragraph.
    pub fn start_note(&mut self, tx: &mut Tx) {
        self.doc.refresh();
        self.set_focus_mode(false, tx);
        self.note_draft = Some(self.doc.passage_at_caret());
        self.note_text = TextEdit::new("");
        tx.focus_when_shown("note-field", false);
    }

    /// Keeps the note being written, or with `keep` false (or nothing typed) drops it.
    pub fn finish_note(&mut self, keep: bool, tx: &mut Tx) {
        let Some(range) = self.note_draft.take() else { return };
        let text = self.note_text.text.trim().to_string();
        let len = self.doc.body().len();
        if keep && !text.is_empty() && range.end <= len && self.doc.body().is_char_boundary(range.start) && self.doc.body().is_char_boundary(range.end) {
            self.doc.note(range, review::WRITER, &text);
            self.review_changed(true);
            self.show_toast(if self.review_unread { "Kept for the agent's next review" } else { "Sent to the agent" }, tx);
        }
        tx.focus("editor", false);
    }

    /// The review as an answer to an agent, which has then read all there is.
    fn read_review(&mut self) -> Value {
        self.review_unread = false;
        self.review_json()
    }

    /// The pending suggestions and notes and what became of the last ones, for `akapit review`.
    pub fn review_json(&self) -> Value {
        let doc = &self.doc;
        let pending: Vec<Value> = doc
            .review
            .items
            .iter()
            .map(|item| {
                let mut entry = json!({
                    "id": item.id,
                    "kind": item.kind.id(),
                    "from": item.from,
                    "line": doc.line_of(item.start),
                    "passage": doc.body().get(item.range()).unwrap_or_default(),
                    "text": item.text,
                });
                if let Some(new) = item.suggestion() {
                    entry["new"] = json!(new);
                }
                entry
            })
            .collect();
        json!({ "file": doc.path, "pending": pending, "closed": doc.review.closed })
    }

    /// Answers `akapit suggest`.
    fn suggest(&mut self, text: String, find: Option<String>, all: bool, why: Option<String>, from: Option<String>) -> Result<Value, String> {
        let from = agent_name(from)?;
        let (range, new) = if all {
            let (front, body) = text.split_at(md::body_start(&text));
            if !front.is_empty() && front.trim_end() != self.doc.props.text().trim_end() {
                return Err("Suggestions cover the body only. Send the front matter as it is, or leave it out; to change a property, edit the file.".into());
            }
            (0..self.doc.body().len(), body.to_string())
        } else if let Some(passage) = find {
            (self.doc.find_passage(&passage)?, text)
        } else {
            let (start, end) = self.doc.edit.range();
            (start..end, text)
        };
        // Text piped in ends in a line break the passage it replaces may not have.
        let old = &self.doc.body()[range.clone()];
        let new = match (old.ends_with('\n'), new.ends_with('\n')) {
            (true, false) => format!("{new}\n"),
            (false, true) => new.trim_end_matches(['\n', '\r']).to_string(),
            _ => new,
        };
        let added = self.doc.suggest(range, &new, &from, why.as_deref().unwrap_or("").trim());
        if added.is_empty() {
            return Err("The text already reads that way, so there is nothing to suggest.".into());
        }
        self.review_changed(false);
        let mut answer = self.read_review();
        answer["added"] = json!(added);
        Ok(answer)
    }

    /// Answers `akapit note`.
    fn note(&mut self, text: String, find: Option<String>, line: Option<usize>, from: Option<String>) -> Result<Value, String> {
        let from = agent_name(from)?;
        let text = text.trim();
        if text.is_empty() {
            return Err("The note has no text.".into());
        }
        let range = match (find, line) {
            (Some(passage), _) => self.doc.find_passage(&passage)?,
            (None, Some(line)) => self.doc.block_at_line(line),
            (None, None) => self.doc.passage_at_caret(),
        };
        let id = self.doc.note(range, &from, text);
        self.review_changed(false);
        let mut answer = self.read_review();
        answer["added"] = json!([id]);
        Ok(answer)
    }

    // ---------------------------------------------------------------- find

    /// Opens the find bar on what is selected, with the replace field when asked.
    pub fn open_find(&mut self, replacing: bool, tx: &mut Tx) {
        let selected = self.doc.edit.selected();
        if !selected.is_empty() && !selected.contains('\n') {
            self.find_query = TextEdit::new(selected);
        }
        let len = self.find_query.text.len();
        self.find_query.set_selection(0, len);
        self.set_focus_mode(false, tx);
        self.find = Some(Find { replacing: replacing || self.find.as_ref().is_some_and(|f| f.replacing), ..Find::default() });
        self.refind();
        tx.focus_when_shown("find-field", false);
    }

    pub fn close_find(&mut self, tx: &mut Tx) {
        self.find = None;
        tx.focus("editor", false);
    }

    /// Looks for the query again, after it or the text changed. The current match is the first
    /// at or after the caret.
    pub fn refind(&mut self) {
        let Some(find) = &mut self.find else { return };
        find.matches = find::matches(&self.doc.edit.text, &self.find_query.text);
        let caret = self.doc.edit.range().0;
        find.current = find.matches.iter().position(|m| m.start >= caret).or(if find.matches.is_empty() { None } else { Some(0) });
    }

    /// Runs after the query changed: looks again and shows the first match.
    pub fn find_typed(&mut self, tx: &mut Tx) {
        self.refind();
        self.show_match(tx);
    }

    /// Goes to the next or the previous match, round at the ends.
    pub fn find_step(&mut self, forward: bool, tx: &mut Tx) {
        let Some(find) = &mut self.find else { return self.open_find(false, tx) };
        let count = find.matches.len();
        if count == 0 {
            return;
        }
        find.current = Some(match find.current {
            Some(at) if forward => (at + 1) % count,
            Some(at) => (at + count - 1) % count,
            None => 0,
        });
        self.show_match(tx);
    }

    /// Selects the current match in the text and brings it into view.
    fn show_match(&mut self, tx: &mut Tx) {
        let Some(found) = self.find.as_ref().and_then(|find| find.current.map(|at| find.matches[at].clone())) else { return };
        self.doc.edit.set_selection(found.start, found.end);
        tx.scroll_key_glide("find-current", ScrollAlign::Center, ScrollGlide::new());
    }

    /// Replaces the current match, or with `all` every match, with what the replace field holds.
    pub fn find_replace(&mut self, all: bool, tx: &mut Tx) {
        let Some(find) = &self.find else { return };
        let targets: Vec<Range<usize>> = match (all, find.current) {
            (true, _) => find.matches.clone(),
            (false, Some(at)) => vec![find.matches[at].clone()],
            (false, None) => Vec::new(),
        };
        let Some(last) = targets.last().cloned() else { return };
        let with = self.find_with.text.clone();
        self.doc.edit.undo_group(|edit| {
            // Last first, so the matches still to come stay where they were found.
            for target in targets.iter().rev() {
                edit.set_selection(target.start, target.end);
                edit.insert(&with);
            }
        });
        if all {
            self.show_toast(format!("Replaced {}", plural(targets.len(), "match", "matches")), tx);
        } else {
            // On to the match after the one replaced.
            self.doc.edit.set_caret(last.start + with.len());
        }
        self.text_changed(tx);
        self.show_match(tx);
    }

    fn disk_event(&mut self, event: disk::Event, tx: &mut Tx) {
        match event {
            disk::Event::Saved { path, revision, error } => {
                if let Some(error) = error {
                    self.show_toast(error, tx);
                } else if self.doc.path.as_ref() == Some(&path) {
                    self.doc.mark_saved(revision);
                    if path.starts_with(&self.config_dir) {
                        self.reload_config();
                    }
                }
            }
            disk::Event::Changed { path, text } => {
                if self.doc.path.as_ref() != Some(&path) {
                    return;
                }
                if text == self.doc.text() {
                    self.doc.mark_saved(self.doc.revision());
                } else if self.doc.dirty() {
                    self.doc.conflict = Some(text);
                } else {
                    self.doc.apply_disk(&text);
                    self.flash_until = tx.clock() + FLASH_FOR;
                    tx.wake_after_key(FLASH, Duration::from_secs_f64(FLASH_FOR));
                }
            }
            disk::Event::Listed(sections) => {
                self.sections = sections;
                // The list arriving just after launch should not animate in.
                tx.instant();
            }
        }
    }

    /// Settles a conflict between unsaved edits and a file that changed on disk.
    pub fn resolve_conflict(&mut self, take_disk: bool, tx: &mut Tx) {
        let Some(disk_text) = self.doc.conflict.take() else { return };
        if take_disk {
            self.doc.apply_disk(&disk_text);
        } else {
            self.save_now();
        }
        tx.focus("editor", false);
    }

    // ---------------------------------------------------------------- views

    pub fn set_view(&mut self, view: ViewMode, tx: &mut Tx) {
        self.view = view;
        self.preview_at = None;
        (self.site_at, self.site_follow_due) = (None, view == ViewMode::Site);
        self.follow_caret(tx);
        if view == ViewMode::Site {
            self.refresh_site();
            tx.wake_after_key(WEB, Duration::from_millis(30));
        }
        self.persist();
    }

    pub fn set_focus_mode(&mut self, on: bool, tx: &mut Tx) {
        self.focus_mode = on;
        tx.focus("editor", false);
        if on && self.settings.typewriter {
            self.reveal_caret(tx);
        }
    }

    pub fn toggle_sidebar(&mut self) {
        self.session.sidebar = !self.session.sidebar;
        self.persist();
    }

    /// Shows the Markdown marks everywhere, or only around the caret.
    pub fn toggle_marks(&mut self, tx: &mut Tx) {
        self.session.hide_marks = !self.session.hide_marks;
        self.show_toast(if self.session.hide_marks { "Markdown marks show only where the caret is" } else { "Markdown marks always show" }, tx);
        self.persist();
    }

    pub fn set_spellcheck(&mut self, on: bool) {
        self.session.spellcheck = on;
        self.persist();
    }

    /// Checks spelling in these languages from now on. None means the system's.
    pub fn set_spell_languages(&mut self, languages: Vec<String>) {
        rune::spell::set_languages(&languages);
        self.session.spell_languages = languages;
        self.persist();
    }

    // ---------------------------------------------------------------- site

    /// The dev server address of the open file's page.
    pub fn page_url(&self) -> Option<String> {
        let site = self.site.as_ref()?;
        Some(site.url_for(self.doc.path.as_deref()?, self.doc.front.slug.as_deref()))
    }

    pub fn ensure_server(&mut self) {
        let (Some(site), Some(handle)) = (&self.site, self.handle.clone()) else { return };
        if self.server.is_some() {
            return;
        }
        self.server_status = ServerStatus::Starting;
        let root = site.root.clone();
        self.server = Some(DevServer::start(&site.root, &site.config.site.dev, &site.config.site.url, move |event| {
            let root = root.clone();
            handle.update(move |s: &mut State, tx| s.server_event(&root, event, tx));
        }));
    }

    fn server_event(&mut self, root: &Path, event: ServerEvent, tx: &mut Tx) {
        // An answer about a site that is no longer the open one is stale.
        if self.site.as_ref().map(|s| s.root.as_path()) != Some(root) {
            return;
        }
        match event {
            ServerEvent::Ready { .. } => {
                self.server_status = ServerStatus::Ready;
                tx.wake_after_key(WEB, Duration::from_millis(30));
            }
            ServerEvent::Failed(message) => {
                self.server_status = ServerStatus::Failed(message);
                self.server = None;
            }
        }
    }

    /// Puts the caret where the writer pressed in the site's page: on the passage that reads
    /// `shown`, as far into it as `before` goes.
    pub fn site_pressed(&mut self, shown: &str, before: &str, tx: &mut Tx) {
        self.doc.refresh();
        let Some(at) = self.doc.scan.locate(self.doc.body(), shown, before) else { return };
        self.doc.edit.set_caret(at);
        // The page is already where the writer is looking, so it is not scrolled to follow.
        self.site_at = self.doc.scan.heading_path(at).last().map(|h| h.title.clone());
        self.site_follow_due = false;
        tx.focus("editor", false);
        self.reveal_caret(tx);
    }

    pub fn stop_server(&mut self) {
        self.server = None;
        self.server_status = ServerStatus::Stopped;
    }

    pub fn server_log(&self) -> String {
        self.server.as_ref().map(|s| s.log_tail(8)).unwrap_or_default()
    }

    /// A link pressed in the preview: web addresses go to the browser, a link to another
    /// Markdown file opens it.
    pub fn follow_link(&mut self, url: &str, tx: &mut Tx) {
        let result = if url.contains("://") || url.starts_with("mailto:") {
            tx.open_url(url).map_err(|e| e.to_string())
        } else if let Some(dir) = self.doc.path.as_deref().and_then(Path::parent).filter(|_| disk::is_markdown(Path::new(url))) {
            let target = dir.join(url);
            self.open(&target, tx)
        } else if let (Some(site), true) = (&self.site, url.starts_with('/')) {
            let page = format!("{}{url}", site.config.site.url.trim_end_matches('/'));
            tx.open_url(&page).map_err(|e| e.to_string())
        } else {
            Ok(())
        };
        if let Err(error) = result {
            self.show_toast(error, tx);
        }
    }

    // ---------------------------------------------------------------- new posts

    /// Creates a file for `title` and opens it. In a site the file goes in `collection` (or the
    /// open file's collection, or the first one) and starts from its template; elsewhere it goes
    /// next to the open file, or in `cwd`.
    pub fn new_post(&mut self, title: &str, collection: Option<&str>, cwd: Option<&Path>, tx: &mut Tx) -> Result<PathBuf, String> {
        let site = self.site.clone().or_else(|| cwd.and_then(Site::find).and_then(Result::ok));
        let (dir, template) = match (&site, collection) {
            (Some(site), Some(name)) => {
                let names: Vec<&str> = site.config.collections.iter().map(|c| c.name.as_str()).collect();
                let c = site.collection_named(name).ok_or_else(|| format!("No collection named {name}. This site has: {}", names.join(", ")))?;
                (site.root.join(&c.dir), c.template.clone())
            }
            (None, Some(name)) => return Err(format!("There is no site here to hold a collection named {name}. Run `akapit init` in the site's folder first.")),
            (Some(site), None) => {
                let current = self.doc.path.as_deref().and_then(|p| site.collection_of(p));
                match current.or(site.config.collections.first()) {
                    Some(c) => (site.root.join(&c.dir), c.template.clone()),
                    None => (site.root.clone(), None),
                }
            }
            (None, None) => {
                let beside = self.doc.path.as_deref().and_then(Path::parent).map(Path::to_path_buf);
                let dir = self.session.folder.clone().or(beside).or_else(|| cwd.map(Path::to_path_buf));
                (dir.ok_or("Open a folder or a file first, so the new post has somewhere to go.")?, None)
            }
        };
        self.create_post(title, &dir, template.as_deref(), tx)
    }

    pub fn create_post(&mut self, title: &str, dir: &Path, template: Option<&str>, tx: &mut Tx) -> Result<PathBuf, String> {
        let slug = front::slugify(title);
        if slug.is_empty() {
            return Err("The title needs at least one letter or number to make a file name.".into());
        }
        let path = dir.join(format!("{slug}.md"));
        if path.exists() {
            return Err(format!("{} already exists.", path.display()));
        }
        let text = front::fill_template(template.unwrap_or(site::DEFAULT_TEMPLATE), title, &slug);
        std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&path, text)).map_err(|e| format!("Could not create {}: {e}", path.display()))?;
        self.open(&path, tx)?;
        self.doc.edit.set_caret(self.doc.body().len());
        Ok(path)
    }

    // ---------------------------------------------------------------- the control socket

    /// Answers one request from the `akapit` command line.
    pub fn request(&mut self, request: Request, reply: Reply, tx: &mut Tx) {
        // Offsets in a request are read against the text as it is now.
        self.doc.refresh();
        let answer = match request {
            Request::Open { path, line, wait } => {
                let opened = path.as_deref().map_or(Ok(()), |p| self.open(p, tx));
                if let Some(handle) = &self.handle {
                    handle.open();
                    handle.focus();
                }
                match opened {
                    Err(error) => Err(error),
                    Ok(()) => {
                        if let Some(line) = line {
                            self.doc.go_to_line(line);
                            // A file that was just opened is laid out by the next frame, and
                            // only then has a line to scroll to.
                            self.reveal_due = true;
                            tx.request_poll();
                        }
                        match self.doc.path.clone().filter(|_| wait) {
                            Some(path) => {
                                self.waiters.push((path, reply));
                                return;
                            }
                            None => Ok(self.status()),
                        }
                    }
                }
            }
            Request::New { title, collection, cwd } => self.new_post(&title, collection.as_deref(), cwd.as_deref(), tx).map(|_| self.status()),
            Request::Status => Ok(self.status()),
            Request::Text => Ok(json!({ "file": self.doc.path, "text": self.doc.text() })),
            Request::Selection => {
                // Offsets count from the top of the file, like the text `akapit text` prints.
                let front = self.doc.props.text().len();
                let (start, end) = self.doc.edit.range();
                let (line, column) = self.doc.caret_position();
                Ok(json!({ "file": self.doc.path, "text": self.doc.edit.selected(), "start": front + start, "end": front + end, "line": line, "column": column }))
            }
            Request::Replace { text, target } => {
                match target {
                    Target::Selection => self.doc.replace_selection(&text),
                    Target::All => self.doc.replace_all(&text),
                }
                self.text_changed(tx);
                Ok(self.status())
            }
            Request::Suggest { text, find, all, why, from } => self.suggest(text, find, all, why, from),
            Request::Note { text, find, line, from } => self.note(text, find, line, from),
            Request::Review { wait: true } if !self.review_unread => {
                self.review_waiters.push(reply);
                return;
            }
            Request::Review { .. } => Ok(self.read_review()),
            Request::Settle { ids, all, accept } => {
                let unknown: Vec<String> = ids.iter().filter(|id| self.doc.review.get(**id).is_none()).map(u32::to_string).collect();
                if !unknown.is_empty() {
                    Err(format!("Nothing pending has the id {}. `akapit review` lists what is.", unknown.join(", ")))
                } else {
                    if all {
                        self.settle_suggestions(accept, false, tx);
                    }
                    // Last first, so accepting one does not move the passages still to come.
                    let mut ids = ids;
                    ids.sort_by_key(|id| std::cmp::Reverse(self.doc.review.get(*id).map_or(0, |item| item.start)));
                    for id in ids {
                        self.settle(id, accept, false, tx).ok();
                    }
                    Ok(self.read_review())
                }
            }
            Request::Run { id } => commands::run(self, &id, tx).map(|()| self.status()),
            Request::Commands => Ok(json!({ "commands": commands::COMMANDS.iter().map(|c| json!({ "id": c.id, "title": c.title, "keys": c.keys })).collect::<Vec<_>>() })),
            Request::Theme { name } => match name {
                Some(name) => self.set_theme(&name).map(|()| self.status()),
                None => Ok(json!({
                    "theme": self.session.theme,
                    "themes": self.themes.all.iter().map(|t| json!({ "id": t.id, "name": t.name, "dark": t.dark })).collect::<Vec<_>>(),
                })),
            },
        };
        reply(match answer {
            Ok(fields) => ipc::ok(fields),
            Err(message) => ipc::error(message),
        });
    }

    /// What the writer is looking at, for `akapit status`.
    pub fn status(&self) -> Value {
        let (line, column) = self.doc.caret_position();
        let front = self.doc.props.text().len();
        let (start, end) = self.doc.edit.range();
        let section: Vec<&str> = self.doc.scan.heading_path(start).iter().map(|h| h.title.as_str()).collect();
        json!({
            "file": self.doc.path,
            "folder": self.session.folder,
            "title": self.doc.title(),
            "draft": self.doc.front.draft,
            "saved": !self.doc.dirty(),
            "words": self.doc.scan.words,
            "minutes": reading_minutes(self.doc.scan.words),
            "line": line,
            "column": column,
            "selection": { "start": front + start, "end": front + end },
            "section": section,
            "view": self.view.id(),
            "focus": self.focus_mode,
            "sidebar": self.session.sidebar,
            "theme": self.session.theme,
            "review": {
                "suggestions": self.doc.review.items.iter().filter(|item| item.suggestion().is_some()).count(),
                "notes": self.doc.review.items.iter().filter(|item| item.suggestion().is_none()).count(),
            },
            "site": self.site.as_ref().map(|site| json!({
                "root": site.root,
                "page": self.page_url(),
                "server": self.server_status.id(),
            })),
        })
    }

    fn restart_blocker(&self) -> Option<&'static str> {
        if self.doc.conflict.is_some() {
            Some("Resolve the file conflict before updating.")
        } else if self.doc.dirty() || self.save_due.is_some() {
            Some("Save your changes before updating.")
        } else if self.note_draft.is_some() || !self.doc.props.add.text.is_empty() {
            Some("Finish your note or property before updating.")
        } else if self.palette.is_some() || self.picking_file || self.find.is_some() {
            Some("Close the open dialog or search before updating.")
        } else if !self.waiters.is_empty() || !self.review_waiters.is_empty() {
            Some("A command is waiting for this document. Finish it before updating.")
        } else {
            None
        }
    }

    pub fn install_update(&mut self, automatic: bool, tx: &mut Tx) -> Result<(), String> {
        if let Some(message) = self.restart_blocker() {
            return Err(message.into());
        }
        let update = self.update.as_mut().filter(|u| u.tag().is_some()).ok_or("No update is ready.")?;
        // A failed flush must not be retried on every frame. Wait for the next loss of focus.
        update.cancel_restart(tx);
        if let Some(disk) = &self.disk {
            disk.flush()?;
        }
        update.install(automatic)?;
        tx.quit();
        Ok(())
    }

    // ---------------------------------------------------------------- timers

    /// Runs at the start of every frame: timers that came due, and work that waits for the
    /// window. Returns whether anything visible changed.
    pub fn poll(&mut self, clock: f64, tx: &mut Tx) -> bool {
        let mut changed = false;
        // A scan that lags the text would paint styles at the wrong offsets.
        self.doc.refresh();
        if let (Some(update), Some(handle)) = (&mut self.update, &self.handle)
            && update.poll(handle, clock, tx)
            && self.server.is_none()
            && self.restart_blocker().is_none()
            && let Err(error) = self.install_update(true, tx)
        {
            eprintln!("akapit update: {error}");
        }
        if self.reveal_due {
            // The caret has a place to scroll to only once a frame has laid the text out.
            if clock > 0.0 {
                self.reveal_due = false;
                self.reveal_caret(tx);
                // The preview and the site's page go where `akapit open --line` put the caret.
                self.follow_caret(tx);
            } else {
                tx.wake_after_key(REVEAL, Duration::from_millis(1));
            }
        }
        if self.save_due.is_some_and(|due| clock >= due) {
            self.save_due = None;
            self.save_now();
        }
        if self.toast.is_some() && clock >= self.toast_until {
            self.toast = None;
            changed = true;
        }
        if self.doc.touched.is_some() && clock >= self.flash_until {
            self.doc.touched = None;
            changed = true;
        }
        if self.view == ViewMode::Site && self.server_status == ServerStatus::Ready
            && let Some(url) = self.page_url()
        {
            if self.web.show(&url) {
                tx.wake_after_key(WEB, Duration::from_millis(30));
            } else if self.site_follow_due {
                // A page that is still loading has nothing to scroll to yet.
                if self.web.loading() {
                    tx.wake_after_key(WEB, Duration::from_millis(100));
                } else {
                    self.site_follow_due = false;
                    self.web.scroll_to_heading(self.site_at.as_deref());
                }
            }
        }
        let title = if self.welcoming() { "Akapit".into() } else { format!("{} — Akapit", self.doc.title()) };
        if title != self.title_shown {
            tx.set_title(title.clone());
            self.title_shown = title;
        }
        if self.doc.dirty() != self.edited_shown {
            self.edited_shown = self.doc.dirty();
            tx.set_document_edited(self.edited_shown);
            changed = true;
        }
        changed
    }
}

/// The name a suggestion or note from the command line carries. The writer's own name is taken.
fn agent_name(from: Option<String>) -> Result<String, String> {
    let name = from.map(|name| name.trim().to_string()).filter(|name| !name.is_empty()).unwrap_or_else(|| "agent".into());
    if name.eq_ignore_ascii_case(review::WRITER) {
        return Err("`writer` is the person at the keyboard. Pass --as with the agent's own name.".into());
    }
    Ok(name)
}

/// `1 match`, `3 matches`.
pub fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// Minutes to read `words` at 220 a minute, the pace peelar.dev prints under a title.
pub fn reading_minutes(words: usize) -> usize {
    words.div_ceil(220)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_waits_for_edits_prompts_and_waiting_commands() {
        let mut s = State::new(None, &Launch { headless: true, ..Default::default() });
        assert!(s.restart_blocker().is_none());
        s.doc.replace_all("Unsaved work");
        assert!(s.restart_blocker().is_some());
        s.doc.mark_saved(s.doc.revision());
        s.doc.conflict = Some("External edit".into());
        assert!(s.restart_blocker().is_some());
        s.doc.conflict = None;
        s.note_draft = Some(0..3);
        assert!(s.restart_blocker().is_some());
        s.note_draft = None;
        s.doc.props.add = TextEdit::new("title");
        assert!(s.restart_blocker().is_some());
        s.doc.props.add = TextEdit::new("");
        s.open_palette(PaletteMode::NewPost);
        assert!(s.restart_blocker().is_some());
        s.palette = None;
        s.picking_file = true;
        assert!(s.restart_blocker().is_some());
        s.picking_file = false;
        s.review_waiters.push(Box::new(|_| true));
        assert!(s.restart_blocker().is_some());
        s.review_waiters.clear();
        assert!(s.restart_blocker().is_none());
    }
}
