//! Every action the app has, in one table. The menu bar, the keyboard, the palette and
//! `akapit run <id>` all go through [`run`], so anything a person can do, an agent can too.

use std::sync::OnceLock;

use rune::{Chord, FileDialogOptions, FileDialogResult, Key, KeyEvent, MenuItem, Shortcut, Tx};

use crate::state::{PaletteMode, State, ViewMode};

pub struct Command {
    pub id: &'static str,
    pub title: &'static str,
    /// The shortcut as a chord, or empty. `mod` is ⌘ on macOS and Ctrl elsewhere.
    pub keys: &'static str,
    /// The menu bar menu that lists it, or empty for palette-only commands.
    pub menu: &'static str,
}

const fn command(id: &'static str, title: &'static str, keys: &'static str, menu: &'static str) -> Command {
    Command { id, title, keys, menu }
}

pub const OPEN_FILE: Command = command("file.open", "Open File…", "mod+o", "File");
pub const OPEN_FOLDER: Command = command("file.open-folder", "Open Folder…", "mod+shift+o", "File");
pub const NEW_POST: Command = command("file.new", "New Post…", "mod+n", "File");
pub const ADD_NOTE: Command = command("note.add", "Add Note", "mod+shift+m", "Review");

pub const COMMANDS: &[Command] = &[
    OPEN_FILE,
    OPEN_FOLDER,
    NEW_POST,
    command("palette.open", "Go to File or Command…", "mod+p", "File"),
    command("file.save", "Save", "mod+s", "File"),
    command("properties.add", "Add Property", "", "File"),
    command("file.reveal", "Reveal in Finder", "", "File"),
    command("file.copy-path", "Copy File Path", "", "File"),
    command("settings.open", "Open Settings", "mod+comma", "File"),
    command("edit.undo", "Undo", "", ""),
    command("edit.redo", "Redo", "", ""),
    command("find.open", "Find…", "mod+f", "Edit"),
    command("find.replace", "Find and Replace…", "mod+alt+f", "Edit"),
    command("find.next", "Find Next", "mod+g", "Edit"),
    command("find.previous", "Find Previous", "mod+shift+g", "Edit"),
    command("spell.toggle", "Check Spelling While Typing", "", "Edit"),
    command("palette.commands", "Command Palette…", "mod+shift+p", "View"),
    command("view.write", "Editor Only", "mod+1", "View"),
    command("view.preview", "Preview Beside", "mod+2", "View"),
    command("view.site", "Site Beside", "mod+3", "View"),
    command("focus.toggle", "Focus Mode", "mod+shift+f", "View"),
    command("focus.on", "Enter Focus Mode", "", ""),
    command("focus.off", "Leave Focus Mode", "", ""),
    command("sidebar.toggle", "Show or Hide Sidebar", "mod+backslash", "View"),
    command("view.marks", "Show or Hide Markdown Marks", "", "View"),
    command("text.bigger", "Bigger Text", "mod+equal", "View"),
    command("text.smaller", "Smaller Text", "mod+minus", "View"),
    command("text.reset", "Actual Size", "mod+0", "View"),
    command("theme.next", "Next Theme", "mod+shift+t", "View"),
    command("format.bold", "Bold", "mod+b", "Format"),
    command("format.italic", "Italic", "mod+i", "Format"),
    command("format.code", "Code", "mod+e", "Format"),
    command("format.link", "Link", "mod+k", "Format"),
    command("review.next", "Next Suggestion or Note", "mod+alt+down", "Review"),
    command("review.previous", "Previous Suggestion or Note", "mod+alt+up", "Review"),
    command("review.accept", "Accept Suggestion", "mod+enter", "Review"),
    command("review.reject", "Reject Suggestion", "mod+shift+backspace", "Review"),
    command("review.accept-all", "Accept All Suggestions", "", "Review"),
    command("review.reject-all", "Reject All Suggestions", "", "Review"),
    ADD_NOTE,
    command("site.reload", "Reload Page", "mod+r", "Site"),
    command("site.browser", "Open Page in Browser", "mod+shift+b", "Site"),
    command("site.start", "Start Dev Server", "", "Site"),
    command("site.stop", "Stop Dev Server", "", "Site"),
    command("app.update", "Restart to Update", "", ""),
    command("app.quit", "Quit Akapit", "mod+q", ""),
];

pub fn run(s: &mut State, id: &str, tx: &mut Tx) -> Result<(), String> {
    match id {
        "palette.open" => match s.palette {
            Some(_) => s.palette = None,
            None => s.open_palette(PaletteMode::Go),
        },
        "palette.commands" => match s.palette {
            Some(_) => s.palette = None,
            None => s.open_palette(PaletteMode::Commands),
        },
        "file.open" => {
            let options = FileDialogOptions { title: "Open File".into(), ..Default::default() }.filter("Markdown", crate::disk::MARKDOWN_EXTENSIONS);
            s.picking_file = true;
            tx.open_file(options, open_selected);
        }
        "file.open-folder" => {
            s.picking_file = true;
            tx.open_folder(FileDialogOptions { title: "Open Folder".into(), ..Default::default() }, open_selected);
        }
        "file.new" => s.open_palette(PaletteMode::NewPost),
        "properties.add" => {
            s.set_focus_mode(false, tx);
            s.adding_property = true;
            tx.scroll_to("editor-scroll", 0.0, 0.0);
            tx.focus_when_shown("prop-add", false);
        }
        "file.save" => s.save_now(),
        "file.reveal" => {
            let path = s.doc.path.clone().ok_or("This text has no file yet.")?;
            tx.reveal_path(&path).map_err(|e| e.to_string())?;
        }
        "file.copy-path" => {
            let path = s.doc.path.clone().ok_or("This text has no file yet.")?;
            tx.copy(path.to_string_lossy());
            s.show_toast("Copied the file path", tx);
        }
        "settings.open" => {
            let file = s.config_dir.join("settings.toml");
            if !file.exists() {
                std::fs::create_dir_all(&s.config_dir).and_then(|()| std::fs::write(&file, crate::settings::SETTINGS_TEMPLATE)).map_err(|e| e.to_string())?;
            }
            s.open(&file, tx)?;
        }
        "edit.undo" => s.undo(false, tx),
        "edit.redo" => s.undo(true, tx),
        "find.open" => s.open_find(false, tx),
        "find.replace" => s.open_find(true, tx),
        "find.next" => s.find_step(true, tx),
        "find.previous" => s.find_step(false, tx),
        "spell.toggle" => {
            s.set_spellcheck(!s.session.spellcheck);
            s.show_toast(if s.session.spellcheck { "Spelling is checked as you type" } else { "Spelling is not checked" }, tx);
        }
        "view.marks" => s.toggle_marks(tx),
        "review.next" => s.review_step(true, tx),
        "review.previous" => s.review_step(false, tx),
        "review.accept" => s.settle_at_caret(true, tx),
        "review.reject" => s.settle_at_caret(false, tx),
        "review.accept-all" => s.settle_suggestions(true, true, tx),
        "review.reject-all" => s.settle_suggestions(false, true, tx),
        "note.add" => s.start_note(tx),
        "view.write" => s.set_view(ViewMode::Write, tx),
        "view.preview" => s.set_view(ViewMode::Preview, tx),
        "view.site" => s.set_view(ViewMode::Site, tx),
        "focus.toggle" => s.set_focus_mode(!s.focus_mode, tx),
        "focus.on" => s.set_focus_mode(true, tx),
        "focus.off" => s.set_focus_mode(false, tx),
        "sidebar.toggle" => s.toggle_sidebar(),
        "text.bigger" => s.zoom(1.0),
        "text.smaller" => s.zoom(-1.0),
        "text.reset" => s.zoom(0.0),
        "theme.next" => {
            let ids: Vec<String> = s.themes.all.iter().map(|t| t.id.clone()).collect();
            let at = ids.iter().position(|id| *id == s.session.theme);
            let next = at.map_or(0, |i| (i + 1) % ids.len());
            s.set_theme(&ids[next])?;
            let name = s.themes.all[next].name.clone();
            s.show_toast(format!("Theme: {name}"), tx);
        }
        "format.bold" => edit(s, tx, |s| s.doc.toggle_wrap("**")),
        "format.italic" => edit(s, tx, |s| s.doc.toggle_wrap("_")),
        "format.code" => edit(s, tx, |s| s.doc.toggle_wrap("`")),
        "format.link" => edit(s, tx, |s| s.doc.insert_link()),
        "site.reload" => {
            s.refresh_site();
            s.web.reload();
        }
        "site.browser" => {
            let url = s.page_url().ok_or("This file is not part of a site. Run `akapit init` in the site's folder to set one up.")?;
            tx.open_url(&url).map_err(|e| e.to_string())?;
        }
        "site.start" => {
            s.refresh_site();
            if s.site.is_none() {
                return Err(s.site_error.clone().unwrap_or_else(|| "This file is not part of a site. Run `akapit init` in the site's folder to set one up.".into()));
            }
            s.ensure_server();
        }
        "site.stop" => s.stop_server(),
        "app.update" => s.install_update(false, tx)?,
        "app.quit" => {
            s.release_waiters();
            tx.quit();
        }
        _ => return Err(format!("No command named {id}. `akapit commands` lists them.")),
    }
    Ok(())
}

fn open_selected(s: &mut State, result: FileDialogResult, tx: &mut Tx) {
    s.picking_file = false;
    match result {
        Ok(Some(path)) => {
            if let Err(error) = s.open(&path, tx) {
                s.show_toast(error, tx);
            }
        }
        Ok(None) => {}
        Err(error) => s.show_toast(error.to_string(), tx),
    }
}

fn edit(s: &mut State, tx: &mut Tx, change: impl FnOnce(&mut State)) {
    change(s);
    s.text_changed(tx);
    tx.focus("editor", false);
}

fn chords() -> &'static [(Chord, &'static str)] {
    static CHORDS: OnceLock<Vec<(Chord, &'static str)>> = OnceLock::new();
    CHORDS.get_or_init(|| COMMANDS.iter().filter(|c| !c.keys.is_empty()).filter_map(|c| Chord::parse(c.keys).ok().map(|chord| (chord, c.id))).collect())
}

/// The shortcut of a command the way the platform writes it (`⌘S`), or empty.
pub fn shortcut_label(command: &Command) -> String {
    chords().iter().find(|(_, id)| *id == command.id).map(|(chord, _)| chord.label()).unwrap_or_default()
}

/// Sees every key before the focused control does. On macOS the menu bar takes the shortcuts
/// first; this is what makes them work everywhere else, and in scripted runs.
pub fn on_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if s.palette.is_some() {
        return palette_key(s, ev, tx);
    }
    // Escape closes the innermost thing that is open.
    if ev.key == Key::Escape && ev.mods.is_empty() {
        if s.note_draft.is_some() {
            s.finish_note(false, tx);
        } else if s.find.is_some() {
            s.close_find(tx);
        } else if s.focus_mode {
            s.set_focus_mode(false, tx);
        } else {
            return false;
        }
        return true;
    }
    // The text and the properties share one history, so undo is the document's, not the field's.
    let in_document = tx.focused().is_some_and(|key| key == "editor" || key.starts_with("prop"));
    if in_document && ev.is_command('z') && !ev.mods.alt && !ev.mods.ctrl {
        s.undo(ev.mods.shift, tx);
        return true;
    }
    let Some((_, id)) = chords().iter().find(|(chord, _)| chord.matches_tx(ev, tx)) else { return false };
    // Formatting belongs to the editor; elsewhere the keys keep their usual meaning.
    if id.starts_with("format.") && tx.focused() != Some("editor") {
        return false;
    }
    if let Err(error) = run(s, id, tx) {
        s.show_toast(error, tx);
    }
    true
}

fn palette_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(palette) = &mut s.palette else { return false };
    let count = palette.hits.len();
    match &ev.key {
        Key::Down if count > 0 => palette.active = (palette.active + 1) % count,
        Key::Up if count > 0 => palette.active = (palette.active + count - 1) % count,
        Key::Enter => s.palette_choose(tx),
        Key::Escape => s.close_palette(tx),
        // The list is driven from the field, so focus stays in it.
        Key::Tab => {}
        _ if ev.is_command('p') => s.close_palette(tx),
        _ => return false,
    }
    true
}

/// Return in the find field goes to the next match, and with Shift to the previous. In the
/// replace field it replaces the match and goes on.
pub fn find_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.key != Key::Enter {
        return false;
    }
    if tx.focused() == Some("find-with") {
        s.find_replace(false, tx);
    } else {
        s.find_step(!ev.mods.shift, tx);
    }
    true
}

/// Return in the note field keeps the note. Shift and Return starts a new line in it.
pub fn note_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let keep = ev.key == Key::Enter && ev.mods.is_empty();
    if keep {
        s.finish_note(true, tx);
    }
    keep
}

/// Return in a property's field goes on to the next one, as Tab does.
pub fn property_key(_: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let next = ev.key == Key::Enter && ev.mods.is_empty();
    if next {
        tx.focus_next_in("properties", false);
    }
    next
}

/// Return in the field that adds a property adds it.
pub fn add_property_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let add = ev.key == Key::Enter && ev.mods.is_empty();
    if add {
        s.add_property(tx);
    }
    add
}

/// Keys the editor handles itself before its default: lists continue on Return, and Tab
/// indents instead of moving focus away from the text.
pub fn editor_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let handled = match &ev.key {
        Key::Enter if ev.mods.is_empty() => s.doc.continue_list(),
        Key::Tab if ev.mods.is_empty() => {
            s.doc.indent(false);
            true
        }
        Key::Tab if ev.mods.shift => {
            s.doc.indent(true);
            true
        }
        _ => false,
    };
    if handled {
        s.text_changed(tx);
    }
    handled
}

/// The menu bar: every command that names a menu, with its shortcut.
pub fn menu_items() -> Vec<MenuItem<State>> {
    COMMANDS
        .iter()
        .filter(|c| !c.menu.is_empty())
        .map(|c| {
            let id = c.id;
            let item = MenuItem::with_action(c.title, move |s: &mut State, tx: &mut Tx| {
                if let Err(error) = run(s, id, tx) {
                    s.show_toast(error, tx);
                }
            })
            .id(c.id)
            .menu(c.menu);
            match c.keys.parse::<Shortcut>() {
                Ok(shortcut) if !c.keys.is_empty() => item.key_equivalent(shortcut),
                _ => item,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shortcut_parses_and_none_is_used_twice() {
        let with_keys: Vec<&Command> = COMMANDS.iter().filter(|c| !c.keys.is_empty()).collect();
        for command in &with_keys {
            assert!(Chord::parse(command.keys).is_ok(), "{} has a shortcut that does not parse: {}", command.id, command.keys);
            assert!(command.keys.parse::<Shortcut>().is_ok(), "{} has a shortcut the menu bar cannot take: {}", command.id, command.keys);
        }
        let mut keys: Vec<&str> = with_keys.iter().map(|c| c.keys).collect();
        keys.sort_unstable();
        let before = keys.len();
        keys.dedup();
        assert_eq!(keys.len(), before, "two commands share a shortcut");
        let mut ids: Vec<&str> = COMMANDS.iter().map(|c| c.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), COMMANDS.len(), "two commands share an id");
    }
}
