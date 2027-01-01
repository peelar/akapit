//! The window: a sidebar of files, the editor, and beside it the rendered Markdown or the
//! site's page. Focus mode strips it down to the text.

use std::ops::Range;

use rune::tok::motion;
use rune::{Color, Cursor, Cx, El, LineFill, LineWidgetHeight, PopupItem, PopupMenu, ScrollSpec, Shortcut, Span, TextEdit, TextHighlight, TextStyle, Tx, col, el, icon, row, text, text_input};
use rune_kit::{Checkbox, IconButton, IconButtonVariant, Kit, Markdown, MarkdownStyle, ScrollBar, SegmentedControl, glyphs};

use crate::commands;
use crate::disk::{Entry, Section};
use crate::find::Find;
use crate::md::{LineKind, Style};
use crate::props::{Kind, Row};
use crate::review::Item;
use crate::state::{PaletteItem, PaletteMode, ServerStatus, State, ViewMode, plural, reading_minutes};
use crate::theme::{HEADING_SCALE, Theme, Typography};
use crate::webview::WebPane;

/// The height of the bar across the top, which is also the window's title bar.
pub const TOP: f32 = 44.0;
const STATUS: f32 = 28.0;
const SIDEBAR: f32 = 252.0;
/// Space between the text column and the edges of its pane.
const GUTTER: f32 = 44.0;
/// Rows of one sidebar section. The palette reaches the rest.
const SECTION_ROWS: usize = 200;
const PALETTE_ROWS: usize = 9;

const TITLE: TextStyle = TextStyle::new(13.0, 600.0);
const LABEL: TextStyle = TextStyle::new(12.5, 450.0);
const SMALL: TextStyle = TextStyle::new(11.5, 500.0);
const CAPS: TextStyle = TextStyle::new(10.5, 650.0).tracking(0.7);
/// A property's value, and a row of the palette.
const FIELD: TextStyle = TextStyle::new(13.5, 400.0).lh(20.0);
/// The width of the column of property names.
const PROPERTY_NAMES: f32 = 132.0;

/// What every part of the window is drawn from.
struct Ui<'a> {
    s: &'a State,
    t: &'a Theme,
    k: &'a Kit,
    md: &'a MarkdownStyle,
    type_: Typography,
    /// Room the window's own controls (the traffic lights) take at the top left.
    lights: f32,
    window_height: f32,
}

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let (theme, md) = s.theme(cx.system_dark());
    let ui = Ui { s, t: theme, k: &theme.kit, md, type_: s.typography(), lights: cx.chrome_insets().leading, window_height: cx.window_size().1 };
    let mut layer = Vec::new();
    if let Some(message) = &s.toast {
        layer.push(toast(&ui, message));
    }
    palette(&ui, &mut layer);
    // The text fields' own menu offers the spelling switch and, where the system has several
    // dictionaries, the languages to check.
    let window = row()
        .w_full()
        .h_full()
        .fill(theme.bg)
        .on_spellcheck(s.session.spellcheck, |s: &mut State, on: bool, _: &mut Tx| s.set_spellcheck(on))
        .on_spellcheck_languages(|s: &mut State, languages: Vec<String>, _: &mut Tx| s.set_spell_languages(languages))
        .child(if s.welcoming() { welcome(&ui) } else { workspace(&ui) });
    rune_kit::root(window, layer)
}

fn workspace(ui: &Ui) -> El {
    let s = ui.s;
    let focus = s.focus_mode;

    let sidebar_width = if s.session.sidebar && !focus { SIDEBAR } else { 0.0 };
    let side = el().key("sidebar").h_full().animated_width(sidebar_width, motion::GLIDE).clip_x().fill(ui.k.c.bg_deep).child(sidebar(ui));

    let mut panes = row().grow(1.0).min_h(0.0).w_full().child(editor(ui));
    if !focus {
        panes = match s.view {
            ViewMode::Write => panes,
            ViewMode::Preview => panes.child(rule_vertical(ui)).child(preview(ui)),
            ViewMode::Site => panes.child(rule_vertical(ui)).child(site(ui)),
        };
    }

    let mut main = col().grow(1.0).min_w(0.0).h_full().child(collapsing("top", TOP, focus, top_bar(ui)));
    if s.doc.conflict.is_some() && !focus {
        main = main.child(conflict_banner(ui));
    }
    main = main.child(panes).child(collapsing("status", STATUS, focus, status_bar(ui)));

    row().w_full().h_full().child(side).child(main)
}

fn welcome_content(ui: &Ui, content: El) -> El {
    let t = ui.t;
    // The ruled page on the app icon, in the current theme's ink.
    let line = |width, height| el().size(width, height).radius(height / 2.0).fill(t.heading);
    let mark = row().items_center().gap(4.0)
        .child(el().size(1.5, 48.0).fill(t.accent))
        .child(col().gap(5.0).child(line(34.0, 6.0)).child(line(42.0, 3.0)).child(line(27.0, 3.0)));
    let mut name = match t.display_font {
        Some(font) => text("Akapit").font(TextStyle::new(46.0, 900.0).family(font)).color(t.link),
        None => text("Akapit").font(TextStyle::new(40.0, 700.0).family(t.font)).color(t.text),
    };
    if let Some(shadow) = t.display_shadow {
        name = name.text_shadow(2.0, 1.5, 0.0, shadow);
    }
    let mut start = col().w_full().max_w(380.0).items_center().child(row().items_center().gap(15.0).child(mark).child(name));
    if let Some(folder) = &ui.s.session.folder {
        let name = folder.file_name().unwrap_or(folder.as_os_str()).to_string_lossy();
        let folder = row().key("welcome-folder").mt(12.0).items_center().gap(6.0).help(folder.display().to_string())
            .child(icon(&glyphs::FOLDER, 14.0).color(t.muted))
            .child(text(name.as_ref()).font(LABEL).color(t.muted).truncate().max_w(290.0));
        start = start.child(folder);
    }
    // Reserve the same space for the title prompt as for the three actions.
    start.child(col().w_full().items_center().mt(30.0).min_h(3.0 * 44.0 + 2.0 * 4.0).child(content))
}

fn update_button(ui: &Ui) -> Option<El> {
    let tag = ui.s.update.as_ref()?.tag()?;
    Some(row()
        .key("install-update")
        .role("button")
        .label(format!("Restart to update to {tag}"))
        .help("A new version is ready. Akapit restarts to install it.")
        .focusable(true)
        .focus_ring(2.0, 1.0, ui.t.link)
        .items_center()
        .px(8.0)
        .h(26.0)
        .radius(6.0)
        .cursor(Cursor::Pointer)
        .hover_fill(ui.t.text.alpha(0.08))
        .on_press(|s: &mut State, tx: &mut Tx| run_command(s, "app.update", tx))
        .child(text(format!("Update to {tag}")).font(SMALL).color(ui.t.muted)))
}

fn update_bar(ui: &Ui) -> El {
    row().h(TOP).w_full().items_center().pr(10.0).window_drag().child(el().grow(1.0)).children(update_button(ui))
}

fn welcome(ui: &Ui) -> El {
    let window = col().key("welcome").w_full().h_full().child(update_bar(ui));
    if ui.s.palette.is_some() {
        return window;
    }
    let t = ui.t;
    let mut actions = col().w(310.0).gap(4.0);
    for (command, glyph) in [
        (&commands::OPEN_FILE, &glyphs::FILE_TEXT),
        (&commands::OPEN_FOLDER, &glyphs::FOLDER),
        (&commands::NEW_POST, &glyphs::PLUS),
    ] {
        let id = command.id;
        let action = row()
            .key(format!("run:{id}"))
            .role("button")
            .label(command.title)
            .focusable(true)
            .focus_ring(2.0, 1.0, t.link)
            .w_full()
            .h(44.0)
            .items_center()
            .gap(12.0)
            .px(14.0)
            .radius(8.0)
            .cursor(Cursor::Pointer)
            .fill(t.text.alpha(0.045))
            .hover_fill(t.link.alpha(0.12))
            .on_press(move |s: &mut State, tx: &mut Tx| run_command(s, id, tx))
            .child(icon(glyph, 18.0).color(t.link))
            .child(text(command.title).font(TextStyle::new(14.0, 500.0)).color(t.text).grow(1.0))
            .child(text(commands::shortcut_label(command)).font(LABEL).color(t.muted));
        actions = actions.child(action);
    }
    window.child(col().w_full().grow(1.0).center().pb(TOP).child(welcome_content(ui, actions)))
}

/// A bar that folds away in focus mode.
fn collapsing(key: &'static str, height: f32, hidden: bool, bar: El) -> El {
    el().key(key).w_full().animated_height(if hidden { 0.0 } else { height }, motion::GLIDE).clip_y().child(bar)
}

fn rule_vertical(ui: &Ui) -> El {
    el().w(1.0).h_full().fill(ui.k.c.border_base)
}

fn rule_horizontal(ui: &Ui) -> El {
    el().h(1.0).w_full().fill(ui.k.c.border_base)
}

// -------------------------------------------------------------------- bars

fn top_bar(ui: &Ui) -> El {
    let s = ui.s;
    let toggle = IconButton::new(&rune_kit::shell::SIDEBAR)
        .variant(IconButtonVariant::GhostMuted)
        .label("Show or hide the sidebar")
        .on_press(|s: &mut State| s.toggle_sidebar())
        .build(ui.k)
        .key("sidebar-toggle");
    let mut title = row().gap(8.0).items_center().min_w(0.0).shrink().child(text(s.doc.title()).font(TITLE).color(ui.t.text).truncate());
    // Reserve the space so autosave doesn't move the Draft badge or change title truncation.
    let dot = el().size(8.0, 8.0);
    title = title.child(if s.doc.dirty() {
        dot.key("unsaved").role("status").label("Unsaved changes").help("Unsaved changes").radius(4.0).fill(ui.t.link)
    } else {
        dot
    });
    if s.doc.front.draft {
        title = title.child(tag(ui, "Draft"));
    }
    let selected = ViewMode::ALL.iter().position(|v| *v == s.view);
    let views = SegmentedControl::new(&["Write", "Preview", "Site"], selected)
        .on_pick(|s: &mut State, i: usize, tx: &mut Tx| s.set_view(ViewMode::ALL[i.min(2)], tx))
        .fit()
        .build(ui.k)
        .key("view-switch");
    // With the sidebar closed, the bar starts under the traffic lights and has to clear them.
    let lead = if s.session.sidebar { 10.0 } else { ui.lights.max(10.0) };
    col().w_full().h(TOP).child(
        row().w_full().h(TOP - 1.0).items_center().gap(10.0).pl(lead).pr(12.0).window_drag().child(toggle).child(title).child(el().grow(1.0))
            .children(if s.session.sidebar { None } else { update_button(ui) }).child(views),
    ).child(rule_horizontal(ui))
}

fn tag(ui: &Ui, label: &str) -> El {
    row().h(18.0).px(6.0).radius(4.0).items_center().fill(ui.t.accent.alpha(0.16)).child(text(label.to_uppercase()).font(CAPS).color(ui.t.text))
}

fn status_bar(ui: &Ui) -> El {
    let s = ui.s;
    let doc = &s.doc;
    let (start, end) = doc.edit.range();
    let mut crumbs: Vec<String> = Vec::new();
    if let Some(path) = &doc.path {
        let collection = s.site.as_ref().and_then(|site| site.collection_of(path)).map(|c| c.name.clone());
        let folder = || path.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
        crumbs.extend(collection.or_else(folder));
    }
    crumbs.extend(doc.scan.heading_path(start).iter().map(|h| h.title.clone()));

    let words = if start == end { format!("{} words", grouped(doc.scan.words)) } else { format!("{} of {} words", grouped(doc.edit.selected().split_whitespace().count()), grouped(doc.scan.words)) };
    let (line, column) = doc.caret_position();
    let saved = match (&doc.path, doc.dirty()) {
        (None, _) => "Not in a file",
        (Some(_), true) => "Unsaved",
        (Some(_), false) => "Saved",
    };
    let mut facts = format!("{words}  ·  {} min  ·  {line}:{column}  ·  ", reading_minutes(doc.scan.words));
    let suggestions = doc.review.items.iter().filter(|item| item.suggestion().is_some()).count();
    let notes = doc.review.items.len() - suggestions;
    if notes > 0 {
        facts = format!("{}  ·  {facts}", plural(notes, "note", "notes"));
    }
    if suggestions > 0 {
        facts = format!("{}  ·  {facts}", plural(suggestions, "suggestion", "suggestions"));
    }
    col().w_full().h(STATUS).child(rule_horizontal(ui)).child(
        row()
            .w_full()
            .h(STATUS - 1.0)
            .items_center()
            .gap(16.0)
            .px(14.0)
            .child(text(crumbs.join("  ›  ")).font(SMALL).color(ui.t.muted).truncate().grow(1.0))
            .child(row().items_center()
                .child(text(facts).key("status-facts").font(SMALL).color(ui.t.muted))
                .child(text(saved).min_w(48.0).font(SMALL).color(ui.t.muted))),
    )
}

/// 12345 as 12,345.
fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn conflict_banner(ui: &Ui) -> El {
    row()
        .key("conflict")
        .w_full()
        .items_center()
        .gap(10.0)
        .px(14.0)
        .py(8.0)
        .fill(ui.t.accent.alpha(0.14))
        .child(text("This file changed on disk while you had unsaved edits.").font(LABEL).color(ui.t.text).truncate().grow(1.0))
        .child(button(ui, "Use the file's version").key("conflict-theirs").on_press(|s: &mut State, tx: &mut Tx| s.resolve_conflict(true, tx)))
        .child(button(ui, "Keep mine").key("conflict-mine").on_press(|s: &mut State, tx: &mut Tx| s.resolve_conflict(false, tx)))
}

fn button(ui: &Ui, label: &str) -> El {
    row()
        .role("button")
        .label(label)
        .focusable(true)
        .h(26.0)
        .px(10.0)
        .radius(6.0)
        .items_center()
        .cursor(Cursor::Pointer)
        .fill(ui.t.text.alpha(0.08))
        .hover_fill(ui.t.text.alpha(0.14))
        .child(text(label).font(LABEL).color(ui.t.text))
}

fn toast(ui: &Ui, message: &str) -> El {
    let pill = row()
        .key("toast")
        .role("status")
        .max_w(560.0)
        .px(14.0)
        .py(9.0)
        .radius(10.0)
        .fill(ui.t.text)
        .cursor(Cursor::Pointer)
        .on_press(|s: &mut State| s.toast = None)
        .child(text(message).font(LABEL).color(ui.t.bg).wrap());
    row().pin(Some(0.0), None, Some(0.0), Some(STATUS + 18.0)).justify_center().child(pill)
}

// -------------------------------------------------------------------- sidebar

fn sidebar(ui: &Ui) -> El {
    let s = ui.s;
    let mut list = col().w_full().px(8.0).pb(16.0);
    for section in &s.sections {
        list = list.child(section_header(ui, section));
        for entry in section.entries.iter().take(SECTION_ROWS) {
            list = list.child(file_row(ui, entry));
        }
        if section.entries.len() > SECTION_ROWS {
            list = list.child(hint(ui, &format!("{} more. Find them with ⌘P.", section.entries.len() - SECTION_ROWS)));
        }
        if section.entries.is_empty() {
            list = list.child(hint(ui, "No Markdown files here yet."));
        }
    }
    if s.sections.is_empty() {
        list = list.child(hint(ui, "Open a file or a folder to see its Markdown here: akapit ~/notes"));
    }
    col()
        .w(SIDEBAR)
        .h_full()
        .child(if s.session.sidebar { update_bar(ui) } else { el().h(TOP) })
        .child(col().key("sidebar-scroll").grow(1.0).min_h(0.0).w_full().scroll(ScrollSpec { stick_bottom: false }).child(list).scroll_bar(ui.k))
}

fn section_header(ui: &Ui, section: &Section) -> El {
    let name = section.title.clone();
    let add = row()
        .key(format!("new-in:{}", section.title))
        .role("button")
        .label(format!("New post in {}", section.title))
        .size(20.0, 20.0)
        .radius(5.0)
        .center()
        .cursor(Cursor::Pointer)
        .hover_fill(ui.t.text.alpha(0.1))
        .on_press(move |s: &mut State| s.open_new_post(&name))
        .child(text("+").font(TextStyle::new(15.0, 400.0)).color(ui.t.muted));
    row().w_full().h(28.0).mt(6.0).items_center().pl(10.0).pr(4.0).child(text(section.title.to_uppercase()).font(CAPS).color(ui.t.faint).truncate().grow(1.0)).child(add)
}

fn file_row(ui: &Ui, entry: &Entry) -> El {
    let selected = ui.s.doc.path.as_ref() == Some(&entry.path);
    let path = entry.path.clone();
    let mut line = row()
        .key(format!("file:{}", entry.path.display()))
        .role("button")
        .label(entry.title.as_str())
        .w_full()
        .h(30.0)
        .items_center()
        .gap(8.0)
        .px(10.0)
        .radius(6.0)
        .cursor(Cursor::Pointer)
        .fill(if selected { ui.t.accent.alpha(0.18) } else { Color::TRANSPARENT })
        .hover_fill(if selected { ui.t.accent.alpha(0.22) } else { ui.t.text.alpha(0.06) })
        .on_press(move |s: &mut State, tx: &mut Tx| {
            if let Err(error) = s.open(&path, tx) {
                s.show_toast(error, tx);
            }
        })
        .child(text(entry.title.as_str()).font(LABEL).color(if selected { ui.t.text } else { ui.t.muted }).truncate().grow(1.0));
    if entry.draft {
        line = line.child(el().size(6.0, 6.0).radius(3.0).fill(ui.t.accent).help("Draft"));
    }
    line
}

fn hint(ui: &Ui, message: &str) -> El {
    el().w_full().px(10.0).py(6.0).child(text(message).font(SMALL).color(ui.t.faint).wrap())
}

// -------------------------------------------------------------------- editor

fn editor(ui: &Ui) -> El {
    let s = ui.s;
    let typewriter = s.focus_mode && s.settings.typewriter;
    // Typewriter mode keeps the caret's line in the middle, which the first and last lines can
    // only reach with half a window of room above and below them.
    let room = if typewriter { (ui.window_height * 0.45).round() } else { 56.0 };
    // Room under the last line, so it can be scrolled up from the bottom edge.
    let mut page = col().w_full().max_w(s.settings.width + 2.0 * GUTTER).px(GUTTER).pt(room).pb((ui.window_height * 0.45).round());
    if !s.focus_mode && (s.doc.props.exists() || s.adding_property) {
        page = page.child(properties(ui));
    }
    let styling = styling(ui);
    let field = text_input(&s.doc.edit, ui.t.body(&ui.type_))
        .key("editor")
        .label("Text")
        .w_full()
        .color(ui.t.text)
        .caret(ui.t.accent, ui.t.selection)
        .placeholder("Start writing…", ui.t.faint)
        .return_inserts_newline(true)
        .wrap_anywhere()
        .spellcheck(s.session.spellcheck)
        .spellcheck_skip(styling.unspelled)
        .conceal(styling.hidden)
        .spans(styling.spans)
        .strikes(styling.strikes)
        .line_fills(styling.fills)
        .text_highlights(styling.highlights)
        .line_widgets(cards(ui))
        .on_edit(|s: &mut State| &mut s.doc.edit)
        .on_input_change(|s: &mut State, tx: &mut Tx| s.text_changed(tx))
        .on_input_selection(|s: &mut State, tx: &mut Tx| s.caret_moved(tx))
        .on_input_key(commands::editor_key)
        .field_menu(|_: &mut State, _, menu| with_note_item(menu), |s: &mut State, id, _, tx| run_command(s, id, tx));
    let scroll = col()
        .key("editor-scroll")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .items_center()
        .scroll(ScrollSpec { stick_bottom: false })
        .child(page.child(field))
        .scroll_bar(ui.k);
    let mut pane = col().key("editor-pane").grow(1.0).min_w(0.0).h_full();
    if let Some(find) = s.find.as_ref().filter(|_| !s.focus_mode) {
        pane = pane.child(find_bar(ui, find));
    }
    pane.child(scroll)
}

/// The text's own context menu, with the command that leaves a note on what is selected.
fn with_note_item(menu: PopupMenu) -> PopupMenu {
    let item = PopupItem::new(commands::ADD_NOTE.id, commands::ADD_NOTE.title);
    menu.separator().item(match commands::ADD_NOTE.keys.parse::<Shortcut>() {
        Ok(shortcut) => item.key_equivalent(shortcut),
        Err(_) => item,
    })
}

// -------------------------------------------------------------------- find

/// The bar over the text that finds, and with its second row replaces.
fn find_bar(ui: &Ui, find: &Find) -> El {
    let (s, t) = (ui.s, ui.t);
    let field = |edit: &TextEdit, key: &'static str, label: &'static str| {
        text_input(edit, FIELD)
            .key(key)
            .label(label)
            .grow(1.0)
            .min_w(0.0)
            .h(28.0)
            .px(8.0)
            .py(4.0)
            .radius(6.0)
            .fill(t.text.alpha(0.06))
            .single_line()
            .color(t.text)
            .caret(t.accent, t.selection)
            .placeholder(label, t.faint)
            .on_input_key(commands::find_key)
    };
    let count = match (find.current, find.matches.len()) {
        (_, 0) if s.find_query.text.is_empty() => String::new(),
        (_, 0) => "No matches".to_string(),
        (Some(at), count) => format!("{} of {count}", at + 1),
        (None, count) => plural(count, "match", "matches"),
    };
    let query = field(&s.find_query, "find-field", "Find").on_edit(|s: &mut State| &mut s.find_query).on_input_change(|s: &mut State, tx: &mut Tx| s.find_typed(tx));
    let mut bar = col().key("find-bar").w_full().max_w(s.settings.width + 2.0 * GUTTER).px(GUTTER).pt(10.0).pb(8.0).gap(6.0).child(
        row()
            .w_full()
            .items_center()
            .gap(6.0)
            .child(query)
            .child(text(count).key("find-count").font(SMALL).color(t.muted).min_w(64.0))
            .child(glyph_button(ui, "find-previous", "Previous match", "‹").on_press(|s: &mut State, tx: &mut Tx| s.find_step(false, tx)))
            .child(glyph_button(ui, "find-next", "Next match", "›").on_press(|s: &mut State, tx: &mut Tx| s.find_step(true, tx)))
            .child(glyph_button(ui, "find-close", "Close", "×").on_press(|s: &mut State, tx: &mut Tx| s.close_find(tx))),
    );
    if find.replacing {
        let with = field(&s.find_with, "find-with", "Replace with").on_edit(|s: &mut State| &mut s.find_with);
        bar = bar.child(
            row()
                .w_full()
                .items_center()
                .gap(6.0)
                .child(with)
                .child(button(ui, "Replace").key("find-replace").on_press(|s: &mut State, tx: &mut Tx| s.find_replace(false, tx)))
                .child(button(ui, "All").key("find-replace-all").on_press(|s: &mut State, tx: &mut Tx| s.find_replace(true, tx))),
        );
    }
    col().w_full().items_center().child(bar).child(rule_horizontal(ui))
}

/// A small square button that shows one character.
fn glyph_button(ui: &Ui, key: &'static str, label: &str, glyph: &str) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .size(24.0, 24.0)
        .radius(5.0)
        .center()
        .cursor(Cursor::Pointer)
        .hover_fill(ui.t.text.alpha(0.1))
        .child(text(glyph).font(TextStyle::new(16.0, 400.0)).color(ui.t.muted))
}

// -------------------------------------------------------------------- review

/// A card under each passage that has a suggestion or a note, and the field for a note being
/// written. Focus mode shows none of them.
fn cards(ui: &Ui) -> Vec<(usize, LineWidgetHeight, El)> {
    let s = ui.s;
    let body = s.doc.body();
    let mut cards = Vec::new();
    if s.focus_mode {
        return cards;
    }
    // A card goes under the paragraph its passage ends in, so it does not split the paragraph.
    // A passage that ends in line breaks ends in the paragraph before them.
    let under = |range: &Range<usize>| {
        let end = range.start + body[range.clone()].trim_end_matches(['\n', '\r']).len();
        s.doc.scan.block_at(end).map_or(end, |block| block.end)
    };
    for item in &s.doc.review.items {
        if let Some(passage) = body.get(item.range()) {
            cards.push((under(&item.range()), LineWidgetHeight::Auto, review_card(ui, item, passage)));
        }
    }
    if let Some(range) = s.note_draft.as_ref().filter(|range| body.get((*range).clone()).is_some()) {
        cards.push((under(range), LineWidgetHeight::Auto, note_field(ui)));
    }
    cards
}

fn card(ui: &Ui, key: String, dot: Color, content: El) -> El {
    let frame = row().w_full().gap(10.0).px(12.0).py(10.0).radius(8.0).fill(ui.t.text.alpha(0.05)).child(el().size(7.0, 7.0).radius(3.5).mt(6.0).fill(dot)).child(content);
    el().key(key).w_full().py(8.0).child(frame)
}

fn review_card(ui: &Ui, item: &Item, passage: &str) -> El {
    let t = ui.t;
    let id = item.id;
    let who = if item.by_writer() { "You" } else { item.from.as_str() };
    let (dot, what) = match item.suggestion() {
        Some(_) if passage.is_empty() => (ui.k.c.success.fg, "suggests adding"),
        Some("") => (ui.k.c.danger.fg, "suggests removing this"),
        Some(_) => (ui.k.c.success.fg, "suggests"),
        None => (t.accent, "notes"),
    };
    let settle = |label: &str, key: &str, accept: bool| {
        button(ui, label).key(format!("{key}:{id}")).on_press(move |s: &mut State, tx: &mut Tx| {
            if let Err(error) = s.settle(id, accept, true, tx) {
                s.show_toast(error, tx);
            }
        })
    };
    let mut head = row().w_full().items_center().gap(6.0).child(text(who).font(TextStyle::new(12.5, 650.0)).color(t.text)).child(text(what).font(LABEL).color(t.muted)).child(el().grow(1.0));
    head = match item.suggestion() {
        Some(_) => head.child(settle("Accept", "review-accept", true)).child(settle("Reject", "review-reject", false)),
        None => head.child(settle("Resolve", "review-resolve", false)),
    };
    let mut content = col().grow(1.0).min_w(0.0).gap(6.0).child(head);
    if let Some(new) = item.suggestion().filter(|new| !new.trim().is_empty()) {
        content = content.child(text(new.trim_matches('\n')).font(ui.t.body(&ui.type_)).color(t.text).wrap());
    }
    if !item.text.is_empty() {
        let style = if item.suggestion().is_some() { LABEL.lh(18.0) } else { FIELD };
        content = content.child(text(item.text.as_str()).font(style).color(if item.suggestion().is_some() { t.muted } else { t.text }).wrap());
    }
    card(ui, format!("review:{id}"), dot, content)
}

/// The card a note is typed into.
fn note_field(ui: &Ui) -> El {
    let t = ui.t;
    let field = text_input(&ui.s.note_text, FIELD)
        .key("note-field")
        .label("Note")
        .w_full()
        .wrap_anywhere()
        .color(t.text)
        .caret(t.accent, t.selection)
        .placeholder("A note to the agent about this passage. Return sends it, Escape drops it.", t.faint)
        .on_edit(|s: &mut State| &mut s.note_text)
        .on_input_key(commands::note_key);
    card(ui, "note-draft".to_string(), t.accent, col().grow(1.0).min_w(0.0).child(field))
}

// -------------------------------------------------------------------- properties

/// The front matter as rows of names and values above the text.
fn properties(ui: &Ui) -> El {
    let (s, t) = (ui.s, ui.t);
    let mut rows = col().key("properties").w_full();
    for (index, row) in s.doc.props.rows.iter().enumerate() {
        rows = rows.child(property(ui, index, row));
    }
    let add = text_input(&s.doc.props.add, FIELD)
        .key("prop-add")
        .label("Add property")
        .w_full()
        .py(4.0)
        .single_line()
        .color(t.text)
        .caret(t.accent, t.selection)
        .placeholder("Add property", t.faint)
        .on_edit(|s: &mut State| &mut s.doc.props.add)
        .on_input_key(commands::add_property_key);
    rows.child(add).child(el().h(1.0).w_full().mt(10.0).mb(30.0).fill(ui.k.c.border_base))
}

fn property(ui: &Ui, index: usize, prop: &Row) -> El {
    let t = ui.t;
    let field = |style: TextStyle, label: &str| {
        text_input(&prop.edit, style)
            .key(format!("prop:{index}"))
            .label(label)
            .grow(1.0)
            .min_w(0.0)
            .py(4.0)
            .wrap_anywhere()
            .color(t.text)
            .caret(t.accent, t.selection)
            .placeholder("Empty", t.faint)
            .on_edit(move |s: &mut State| s.doc.props.field(index))
            .on_input_change(move |s: &mut State, tx: &mut Tx| s.props_changed(index, tx))
            .on_input_key(commands::property_key)
    };
    let value = match prop.kind {
        Kind::Raw => return row_of(ui, index, "this line", None, field(TextStyle::new(12.5, 400.0).mono().lh(20.0), "Front matter line")),
        Kind::Group => el().grow(1.0),
        Kind::Bool => row().grow(1.0).h(28.0).items_center().child(
            Checkbox::new(prop.checked())
                .label(prop.key.as_str())
                .hide_label()
                .on_toggle_tx(move |s: &mut State, tx: &mut Tx| s.toggle_property(index, tx))
                .build(ui.k)
                .key(format!("prop:{index}")),
        ),
        Kind::Text | Kind::List { .. } => field(FIELD, &prop.key),
    };
    // Two spaces of YAML indent step a nested name in by one notch.
    let depth = prop.indent.chars().count() as f32 * 7.0;
    let name = text(prop.key.as_str()).font(LABEL).color(t.muted).truncate().w((PROPERTY_NAMES - depth).max(40.0)).ml(depth).mt(5.5);
    row_of(ui, index, &prop.key, Some(name), value)
}

/// One row: the name, the value, and a button that shows on hover and removes the row.
fn row_of(ui: &Ui, index: usize, what: &str, name: Option<El>, value: El) -> El {
    let remove = row()
        .key(format!("prop-remove:{index}"))
        .role("button")
        .label(format!("Remove {what}"))
        .size(20.0, 20.0)
        .mt(4.0)
        .radius(5.0)
        .center()
        .cursor(Cursor::Pointer)
        .group_opacity(0.0, 1.0)
        .hover_fill(ui.t.text.alpha(0.1))
        .on_press(move |s: &mut State, tx: &mut Tx| s.remove_property(index, tx))
        .child(text("×").font(TextStyle::new(14.0, 400.0)).color(ui.t.muted));
    let mut line = row().hover_group().w_full().min_h(28.0).items_start().gap(8.0);
    if let Some(name) = name {
        line = line.child(name);
    }
    line.child(value).child(remove)
}

struct Styling {
    spans: Vec<Span>,
    strikes: Vec<(usize, usize, Option<Color>)>,
    fills: Vec<LineFill>,
    highlights: Vec<TextHighlight>,
    /// Code, addresses and markup, which a spellchecker should leave alone.
    unspelled: Vec<Range<usize>>,
    /// Markup away from the caret, which is not drawn.
    hidden: Vec<Range<usize>>,
}

/// Turns what the scanner found into paint: sizes and weights for headings and emphasis, quiet
/// colours for syntax, and backgrounds behind code.
fn styling(ui: &Ui) -> Styling {
    let (s, t) = (ui.s, ui.t);
    let doc = &s.doc;
    let size = ui.type_.size;
    let mut out = Styling { spans: Vec::with_capacity(doc.scan.runs.len() + 2), strikes: Vec::new(), fills: Vec::new(), highlights: Vec::new(), unspelled: Vec::new(), hidden: Vec::new() };
    // The marker the editor scrolls to when it brings the caret into view.
    out.highlights.push(TextHighlight::caret(doc.edit.focus, Color::TRANSPARENT).key("caret-line"));
    if s.session.hide_marks {
        // Markup shows while the caret or the selection touches what it marks.
        let (from, to) = doc.edit.range();
        out.hidden.extend(doc.scan.hides.iter().filter(|hide| to < hide.scope.start || hide.scope.end < from).map(|hide| hide.range.clone()));
    }

    for run in &doc.scan.runs {
        let style = run.style;
        let mut span = Span::new(run.range.start, run.range.end);
        if run.level > 0 {
            span = span.size((size * HEADING_SCALE[(run.level - 1) as usize]).round()).weight(t.heading_weight).color(t.heading);
        }
        if style.has(Style::STRONG) {
            span = span.weight(700.0);
        }
        if style.has(Style::EMPH) {
            span = span.italic();
        }
        if style.has(Style::QUOTE) {
            span = span.color(t.muted);
        }
        if style.has(Style::LINK) {
            span = span.color(t.link);
            if let Some(color) = t.link_underline {
                span = span.underline(color);
            }
        }
        if style.has(Style::CODE) {
            span = span.mono().size((size * 0.88).round());
            if !style.has(Style::FENCED) {
                span = span.bg(t.code_bg, 2.0);
            }
        }
        if style.has(Style::META) {
            span = span.mono().size((size * 0.88).round()).color(t.muted);
        }
        if style.has(Style::STRIKE) {
            span = span.color(t.muted);
            out.strikes.push((run.range.start, run.range.end, Some(t.muted)));
        }
        if style.has(Style::URL) || style.has(Style::MARKER) {
            span = span.color(t.faint);
        }
        if style.has(Style::CODE) || style.has(Style::URL) || style.has(Style::META) {
            out.unspelled.push(run.range.clone());
        }
        out.spans.push(span);
    }

    // Focus mode leaves only the paragraph being written at full strength. These come last so
    // their colour wins over the syntax colours above.
    if s.focus_mode {
        let dim = t.text.mix(t.bg, 0.68);
        let lit = doc.scan.block_at(doc.edit.focus).cloned().unwrap_or(doc.edit.focus..doc.edit.focus);
        if lit.start > 0 {
            out.spans.push(Span::new(0, lit.start).color(dim));
        }
        if lit.end < doc.body().len() {
            out.spans.push(Span::new(lit.end, doc.body().len()).color(dim));
        }
    }

    // One background per run of code lines, one bar per run of quote lines.
    // In focus mode they fade with the text they sit behind.
    let lit = if s.focus_mode { doc.scan.block_at(doc.edit.focus).cloned() } else { None };
    let lines = &doc.scan.lines;
    let mut i = 0;
    while i < lines.len() {
        let kind = lines[i].kind;
        let mut last = i;
        while last + 1 < lines.len() && lines[last + 1].kind == kind {
            last += 1;
        }
        let (start, end) = (lines[i].range.start, lines[last].range.end);
        let faded = s.focus_mode && !lit.as_ref().is_some_and(|lit| lit.start < end && start < lit.end);
        let strength = if faded { 0.3 } else { 1.0 };
        match kind {
            LineKind::Code => out.fills.push(LineFill::new(start, end).bg(t.code_bg.alpha(t.code_bg.a * strength)).radius(6.0).outset(10.0, 3.0)),
            LineKind::Quote => out.fills.push(LineFill::new(start, end).left_bar(3.0, t.accent.alpha(strength)).outset(14.0, 0.0)),
            _ => {}
        }
        i = last + 1;
    }
    if let Some(touched) = &doc.touched {
        out.fills.push(LineFill::new(touched.start, touched.end).bg(t.accent.alpha(0.16)).radius(6.0).outset(10.0, 2.0));
    }
    if s.focus_mode {
        return out;
    }

    // What a suggestion would replace is struck through; what a note is about is marked.
    for item in doc.review.items.iter().filter(|item| doc.body().get(item.range()).is_some()) {
        let range = item.range();
        match item.suggestion() {
            Some(_) if range.is_empty() => out.highlights.push(TextHighlight::caret(range.start, ui.k.c.success.fg)),
            Some(_) => {
                out.strikes.push((range.start, range.end, Some(ui.k.c.danger.fg)));
                out.highlights.push(TextHighlight::new(range, ui.k.c.danger.fg.alpha(0.13)));
            }
            None if range.is_empty() => {}
            None => out.highlights.push(TextHighlight::new(range, t.accent.alpha(0.16))),
        }
    }
    if let Some(range) = s.note_draft.as_ref().filter(|range| !range.is_empty() && doc.body().get((*range).clone()).is_some()) {
        out.highlights.push(TextHighlight::new(range.clone(), t.accent.alpha(0.16)));
    }
    if let Some(find) = &s.find {
        for (index, found) in find.matches.iter().enumerate() {
            let current = find.current == Some(index);
            let mark = TextHighlight::new(found.clone(), t.accent.alpha(if current { 0.5 } else { 0.2 }));
            out.highlights.push(if current { mark.key("find-current") } else { mark });
        }
    }
    out
}

// -------------------------------------------------------------------- preview

fn pane(key: &'static str) -> El {
    col().key(key).grow(1.0).min_w(0.0).h_full()
}

fn preview(ui: &Ui) -> El {
    let s = ui.s;
    let doc = &s.doc;
    let size = ui.type_.size;
    let mut page = col().w_full().max_w(s.settings.width + 2.0 * GUTTER).px(GUTTER).py(56.0);
    // Front matter is not prose, so the title it holds is set as the page's heading instead.
    if let Some(title) = &doc.front.title {
        let heading = TextStyle::new((size * 1.9).round(), ui.t.heading_weight).family(ui.t.body(&ui.type_).family).lh((size * 2.3).round());
        let mut facts: Vec<String> = doc.front.date.iter().cloned().collect();
        facts.push(format!("{} min read", reading_minutes(doc.scan.words)));
        if doc.front.draft {
            facts.push("Draft".into());
        }
        page = page.child(text(title.as_str()).font(heading).color(ui.t.heading).wrap()).child(text(facts.join("  ·  ")).font(SMALL).color(ui.t.muted).mt(8.0).mb(size * 1.6));
    }
    let mut markdown = Markdown::borrowed();
    if let Some(color) = ui.t.link_underline {
        let link = ui.t.link;
        markdown = markdown.link_style(move |_| Some((Span::new(0, 0).color(link).underline(color), rune::LinkPaint::new().underline(link))));
    }
    let rendered = markdown
        .key("preview")
        .block_keys(doc.scan.blocks.iter().enumerate().map(|(index, block)| (block.start, State::preview_key(index))))
        .windowed(true)
        .selectable(true)
        .on_link_tx(|s: &mut State, url: &str, tx: &mut Tx| s.follow_link(url, tx))
        .render_str(ui.md, doc.body());
    pane("preview-pane").child(col().key("preview-scroll").grow(1.0).min_h(0.0).w_full().items_center().scroll(ScrollSpec { stick_bottom: false }).child(page.child(rendered)).scroll_bar(ui.k))
}

// -------------------------------------------------------------------- site

fn site(ui: &Ui) -> El {
    let s = ui.s;
    let Some(site) = &s.site else {
        let why = s.site_error.clone().unwrap_or_else(|| "This file is not part of a site. A site is a folder with an akapit.toml that says how to start its dev server and where each file's page lives.".into());
        return pane("site-pane").child(message(ui, "No site here", &why, Some("Run `akapit init` in the site's folder to create one."), None));
    };
    let url = s.page_url().unwrap_or_default();
    let body = match &s.server_status {
        ServerStatus::Ready if WebPane::EMBEDS => el().key("site-web").grow(1.0).min_h(0.0).w_full().fill(Color::WHITE).native_view(&s.web.slot),
        ServerStatus::Ready => message(ui, "The page is ready", &url, Some("This build cannot embed a web view, so open the page in your browser. It reloads as you type."), Some(("Open in browser", "site.browser"))),
        ServerStatus::Starting => message(ui, &format!("Starting {}", site.config.site.dev), &s.server_log(), None, None),
        ServerStatus::Stopped => message(ui, "The dev server is stopped", &site.config.site.dev, None, Some(("Start it", "site.start"))),
        ServerStatus::Failed(error) => message(ui, "The dev server did not start", error, None, Some(("Try again", "site.start"))),
    };
    let dot = match &s.server_status {
        ServerStatus::Ready => ui.k.c.success.fg,
        ServerStatus::Starting => ui.k.c.warning.fg,
        ServerStatus::Stopped => ui.t.faint,
        ServerStatus::Failed(_) => ui.k.c.danger.fg,
    };
    let address = row()
        .w_full()
        .h(32.0)
        .items_center()
        .gap(8.0)
        .px(12.0)
        .child(el().size(7.0, 7.0).radius(3.5).fill(dot))
        .child(text(url).key("site-url").font(SMALL).color(ui.t.muted).truncate().grow(1.0))
        .child(button(ui, "Reload").key("site-reload").on_press(|s: &mut State| s.web.reload()))
        .child(button(ui, "Browser").key("site-browser").on_press(|s: &mut State, tx: &mut Tx| run_command(s, "site.browser", tx)));
    pane("site-pane").child(address).child(rule_horizontal(ui)).child(body)
}

fn run_command(s: &mut State, id: &str, tx: &mut Tx) {
    if let Err(error) = commands::run(s, id, tx) {
        s.show_toast(error, tx);
    }
}

/// A centred note for a pane that has nothing to show yet, with an optional button that runs a
/// command.
fn message(ui: &Ui, title: &str, detail: &str, hint: Option<&str>, action: Option<(&str, &'static str)>) -> El {
    let mut note = col().max_w(460.0).gap(10.0).px(24.0).child(text(title).font(TextStyle::new(15.0, 600.0)).color(ui.t.text).wrap());
    if !detail.is_empty() {
        note = note.child(text(detail).font(TextStyle::new(12.0, 400.0).mono().lh(18.0)).color(ui.t.muted).wrap());
    }
    if let Some(hint) = hint {
        note = note.child(text(hint).font(LABEL).color(ui.t.muted).wrap());
    }
    if let Some((label, command)) = action {
        note = note.child(row().mt(4.0).child(button(ui, label).key(format!("run:{command}")).on_press(move |s: &mut State, tx: &mut Tx| run_command(s, command, tx))));
    }
    col().grow(1.0).min_h(0.0).w_full().center().child(note)
}

// -------------------------------------------------------------------- palette

fn palette(ui: &Ui, layer: &mut Vec<El>) {
    let (s, t) = (ui.s, ui.t);
    let Some(palette) = &s.palette else { return };
    let (title, placeholder) = match palette.mode {
        PaletteMode::Go => ("Go to", "Go to a file, heading or command"),
        PaletteMode::Commands => ("Commands", "Run a command"),
        PaletteMode::NewPost => ("New post", "Title of the new post"),
    };
    let field = text_input(&s.palette_query, TextStyle::new(15.0, 400.0).lh(22.0))
        .key("palette-field")
        .label(title)
        .autofocus()
        .w_full()
        .px(16.0)
        .py(13.0)
        .single_line()
        .color(t.text)
        .caret(t.accent, t.selection)
        .placeholder(placeholder, t.faint)
        .on_edit(|s: &mut State| &mut s.palette_query)
        .on_input_change(|s: &mut State, _: &mut Tx| s.refilter_palette());

    let first = (palette.active + 1).saturating_sub(PALETTE_ROWS);
    let mut list = col().w_full().padding(6.0);
    for (i, &hit) in palette.hits.iter().enumerate().skip(first).take(PALETTE_ROWS) {
        list = list.child(palette_row(ui, i, &palette.items[hit], i == palette.active));
    }
    if palette.hits.is_empty() {
        list = list.child(hint(ui, "Nothing matches."));
    }
    // A sheet of the page's own colour, lifted a little, with a hairline under the field.
    let surface = if t.dark { t.bg.mix(t.text, 0.07) } else { t.bg.mix(Color::WHITE, 0.6) };
    let panel = col()
        .w_full().max_w(540.0)
        .radius(12.0)
        .fill(surface)
        .border(1.0, t.text.alpha(0.12))
        .shadow(18.0, 50.0, Color::BLACK.alpha(if t.dark { 0.5 } else { 0.16 }))
        .child(field)
        .child(el().h(1.0).w_full().fill(t.text.alpha(0.08)))
        .child(list);
    let layout = col().items_center().px(16.0);
    let (layout, panel) = if s.welcoming() && palette.mode == PaletteMode::NewPost && palette.items.len() == 1 {
        (layout.justify_center(), welcome_content(ui, panel))
    } else {
        (layout.pt((ui.window_height * 0.16).round()), panel)
    };
    rune_kit::headless::Dialog::new("palette")
        .open(true)
        .label(title)
        .scrim(el())
        .layer_box(layout)
        .content(panel)
        .on_close_tx(|s: &mut State, tx: &mut Tx| s.close_palette(tx))
        .build(layer);
}

fn palette_row(ui: &Ui, index: usize, item: &PaletteItem, active: bool) -> El {
    row()
        .key(format!("palette:{}", item.id))
        .role("option")
        .label(item.label.as_str())
        .w_full()
        .h(30.0)
        .items_center()
        .gap(12.0)
        .px(10.0)
        .radius(6.0)
        .cursor(Cursor::Pointer)
        .fill(if active { ui.t.text.alpha(0.07) } else { Color::TRANSPARENT })
        .hover_fill(ui.t.text.alpha(0.05))
        .on_press(move |s: &mut State, tx: &mut Tx| {
            if let Some(palette) = &mut s.palette {
                palette.active = index;
            }
            s.palette_choose(tx);
        })
        .child(text(item.label.as_str()).font(FIELD).color(ui.t.text).truncate().grow(1.0))
        .child(text(item.detail.as_str()).font(SMALL).color(ui.t.faint))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Launch;
    use rune::{Env, FileDialogKind, Key, KeyEvent, Runtime};

    fn start() -> Runtime<State> {
        let state = State::new(None, &Launch { headless: true, ..Default::default() });
        let mut rt = Runtime::new(state, view, (520.0, 360.0), Env::new(false, 1.0));
        rt.frame(0.0);
        assert!(rt.find("welcome").is_some());
        assert!(rt.find("editor").is_none());
        rt
    }

    /// Right-clicks the text `x`, `y` points into the editor and picks Add Note.
    fn add_note_from_menu(rt: &mut Runtime<State>, x: f32, y: f32) {
        let [left, top, ..] = rt.elements().into_iter().find(|e| e.path.ends_with("/editor")).unwrap().rect;
        rt.pointer_move(left + x, top + y);
        rt.secondary_down(left + x, top + y);
        rt.secondary_up(left + x, top + y);
        rt.frame(0.0);
        assert!(rt.popup_menu().and_then(|menu| menu.find("note.add")).is_some());
        rt.resolve_popup(Some("note.add")).unwrap();
        rt.frame(0.0);
    }

    fn type_note(rt: &mut Runtime<State>, note: &str) {
        rt.key(KeyEvent { key: Key::Text(note.into()), mods: Default::default() });
        rt.key(KeyEvent { key: Key::Enter, mods: Default::default() });
        rt.frame(0.0);
    }

    /// Asks for the review as `akapit review --wait` does. `listening` is whether the caller is
    /// still there when the answer comes.
    fn wait_for_review(rt: &mut Runtime<State>, listening: bool) -> std::sync::mpsc::Receiver<serde_json::Value> {
        let (send, answers) = std::sync::mpsc::channel();
        let reply: crate::ipc::Reply = Box::new(move |value| listening && send.send(value).is_ok());
        rt.update(|s, tx| s.request(crate::ipc::Request::Review { wait: true }, reply, tx));
        answers
    }

    #[test]
    fn a_note_from_the_context_menu_reaches_the_agent() {
        let mut rt = start();
        let path = std::env::temp_dir().join(format!("akapit-note-menu-{}.md", std::process::id()));
        std::fs::write(&path, "First paragraph of the post.\n\nSecond paragraph.\n").unwrap();
        rt.update(|s, tx| s.open(&path, tx).unwrap());
        rt.frame(0.1);

        // An agent that waits gets the note at once, about the selection that was clicked.
        let answers = wait_for_review(&mut rt, true);
        rt.update(|s, _| (s.doc.edit.anchor, s.doc.edit.focus) = (0, 15));
        rt.frame(0.2);
        add_note_from_menu(&mut rt, 20.0, 10.0);
        assert_eq!(rt.state.note_draft, Some(0..15));
        type_note(&mut rt, "Shorter");
        let review = answers.try_recv().unwrap();
        assert_eq!(review["pending"][0]["passage"], "First paragraph");
        assert_eq!((&review["pending"][0]["from"], &review["pending"][0]["text"]), (&"writer".into(), &"Shorter".into()));
        assert_eq!(rt.state.toast.as_deref(), Some("Sent to the agent"));

        // It has read everything, so it waits again. When it gives up before the next note, that
        // note is there for the wait after.
        assert!(wait_for_review(&mut rt, false).try_recv().is_err());
        rt.update(|s, _| (s.doc.edit.anchor, s.doc.edit.focus) = (6, 15));
        rt.frame(0.3);
        rt.update(|s, tx| s.start_note(tx));
        rt.frame(0.4);
        type_note(&mut rt, "Another word");
        assert_eq!(rt.state.toast.as_deref(), Some("Kept for the agent's next review"));
        let review = wait_for_review(&mut rt, true).try_recv().unwrap();
        assert_eq!(review["pending"].as_array().unwrap().len(), 2);
        assert!(wait_for_review(&mut rt, true).try_recv().is_err(), "nothing is new after that");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn unsaved_dot_stays_until_the_latest_edit_is_saved() {
        let mut rt = start();
        let path = std::env::temp_dir().join(format!("akapit-edits-{}.md", std::process::id()));
        rt.update(|s, tx| s.open(&path, tx).unwrap());
        rt.frame(0.1);
        assert!(rt.find("unsaved").is_none());

        rt.key(KeyEvent { key: Key::Text("One".into()), mods: Default::default() });
        rt.frame(0.2);
        assert!(rt.find("unsaved").is_some());
        let first = rt.state.doc.revision();
        rt.key(KeyEvent { key: Key::Text(" more".into()), mods: Default::default() });
        rt.update(|s, _| s.doc.mark_saved(first));
        rt.frame(0.3);
        assert!(rt.find("unsaved").is_some());

        rt.update(|s, _| s.doc.mark_saved(s.doc.revision()));
        rt.frame(0.4);
        assert!(rt.find("unsaved").is_none());
    }

    #[test]
    fn cancel_stays_on_welcome_and_even_a_blank_file_opens_the_editor() {
        let mut rt = start();
        rt.click("run:file.open-folder");
        assert_eq!(rt.file_dialog().unwrap().0, FileDialogKind::Folder);
        rt.resolve_file_dialog(None).unwrap();
        rt.frame(0.1);
        assert!(rt.find("welcome").is_some());

        let path = std::env::temp_dir().join(format!("akapit-blank-{}.md", std::process::id()));
        std::fs::write(&path, "").unwrap();
        rt.click("run:file.open");
        assert_eq!(rt.file_dialog().unwrap().0, FileDialogKind::Open);
        rt.resolve_file_dialog(Some(path.clone())).unwrap();
        rt.frame(0.2);
        assert_eq!(rt.state.doc.path.as_ref(), Some(&path));
        assert!(rt.find("welcome").is_none());
        assert!(rt.find("editor").is_some());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn an_empty_folder_offers_to_create_the_post_there() {
        let mut rt = start();
        let dir = std::env::temp_dir().join(format!("akapit-empty-folder-{}", std::process::id()));
        let empty = dir.join("Notes");
        std::fs::create_dir_all(&empty).unwrap();
        std::fs::write(dir.join("existing.md"), "# Existing").unwrap();
        rt.click("run:file.open-folder");
        rt.resolve_file_dialog(Some(dir.clone())).unwrap();
        rt.frame(0.1);
        assert_eq!(rt.state.doc.path, Some(dir.join("existing.md")));

        rt.update(|s, tx| s.open(&empty, tx).unwrap());
        rt.frame(0.2);
        assert!(rt.state.session.file.is_none());
        rt.click("run:file.new");
        rt.frame(0.3);
        rt.key(KeyEvent { key: Key::Text("Draft".into()), mods: Default::default() });
        rt.frame(0.4);
        rt.click("palette:new:");
        rt.frame(0.5);
        assert!(rt.file_dialog().is_none());
        assert_eq!(rt.state.doc.path, Some(empty.join("draft.md")));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_site_set_up_or_changed_while_its_file_is_open_is_found() {
        let mut rt = start();
        let dir = std::env::temp_dir().join(format!("akapit-late-site-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("post.md");
        std::fs::write(&path, "# Post").unwrap();
        rt.update(|s, tx| s.open(&path, tx).unwrap());
        rt.update(|s, tx| s.set_view(ViewMode::Site, tx));
        assert_eq!(rt.state.page_url(), None);

        let config = |port: u16| format!("[site]\ndev = \"x\"\nurl = \"http://localhost:{port}\"\n[[collection]]\nname = \"Blog\"\ndir = \".\"\n");
        for (port, command) in [(4321, "site.reload"), (4322, "view.site")] {
            std::fs::write(dir.join(crate::site::CONFIG_FILE), config(port)).unwrap();
            rt.update(|s, tx| crate::commands::run(s, command, tx).unwrap());
            assert!(rt.state.page_url().unwrap().starts_with(&format!("http://localhost:{port}/")), "{command}");
        }
        std::fs::write(dir.join(crate::site::CONFIG_FILE), config(4323)).unwrap();
        rt.update(|s, tx| s.open(&path, tx).unwrap());
        assert!(rt.state.page_url().unwrap().starts_with("http://localhost:4323/"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn first_post_keeps_its_title_on_cancel_then_opens_in_the_chosen_folder() {
        let mut rt = start();
        rt.click("run:file.new");
        rt.frame(0.1);
        rt.key(KeyEvent { key: Key::Text("First post".into()), mods: Default::default() });
        rt.frame(0.2);
        rt.click("palette:choose-folder:");
        assert_eq!(rt.file_dialog().unwrap().0, FileDialogKind::Folder);
        rt.resolve_file_dialog(None).unwrap();
        rt.frame(0.3);
        assert_eq!(rt.state.palette_query.text, "First post");

        let dir = std::env::temp_dir().join(format!("akapit-first-post-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("first-post.md");
        std::fs::write(&path, "An earlier draft").unwrap();
        rt.click("palette:choose-folder:");
        rt.resolve_file_dialog(Some(dir.clone())).unwrap();
        rt.frame(0.4);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "An earlier draft");
        assert!(rt.state.toast.as_deref().unwrap().contains("already exists"));
        std::fs::remove_file(&path).unwrap();

        rt.click("palette:choose-folder:");
        rt.resolve_file_dialog(Some(dir.clone())).unwrap();
        rt.frame(0.5);
        assert_eq!(rt.state.doc.path.as_ref(), Some(&path));
        assert!(std::fs::read_to_string(path).unwrap().contains("title: \"First post\""));
        assert!(rt.find("editor").is_some());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
