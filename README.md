# Margin

A Markdown editor for writing blog posts. It opens at once, shows the text and nothing else when
you want that, and puts the post's real page from your site's dev server beside the text when
you want that. Everything a person can do in it, an agent can do from the command line.

Built on [Rune](https://github.com/anomalyco/rune). macOS is the main platform; it also builds
and runs on Linux, without the embedded web view.

## Install

On macOS, with Rust installed:

```sh
scripts/install-mac.sh
```

This builds a release binary and installs `Margin.app` in `~/Applications` and the `margin`
command in `~/.local/bin`. Elsewhere, `cargo build --release` gives `target/release/margin`.

## Writing

`margin post.md` opens a file, and `margin ~/blog` opens a folder. The window has three views,
switched in the top bar or with ⌘1, ⌘2 and ⌘3:

| View | Shows |
| --- | --- |
| Write | The editor alone. |
| Preview | The editor beside the rendered Markdown, which follows the caret. |
| Site | The editor beside the post's page on your site's dev server. |

The editor styles Markdown as you type and keeps the syntax visible but quiet. Front matter is
shown as properties above the text: one row per key, a checkbox for `true` and `false`, lists
as comma-separated values. Editing a property rewrites only its own line of YAML. Lines it does
not understand are shown as they are.

Focus mode (⇧⌘F, Escape to leave) hides everything but the text, dims all but the paragraph you
are in, and keeps the line you are writing in the middle of the window.

⌘P goes to a file, a heading, a command or a theme. ⇧⌘P lists commands only. ⌘N starts a new
post from the collection's template.

The text saves itself a quarter of a second after you stop typing. A change made to the file
by something else, such as an agent or `git checkout`, shows up in the editor at once and is
highlighted for a moment.

## The site beside the text

A site is a folder with a `margin.toml`. `margin init` writes one from what it finds:

```toml
[site]
dev = "pnpm dev"                 # how to start the dev server
url = "http://localhost:4321"    # where it listens

[[collection]]
name = "Blog"
dir = "src/content/blog"
route = "/{slug}"                # the page of a file in dir
template = """
---
title: "{title}"
date: {date}
draft: true
---

"""
```

In a route, `{slug}` is the front matter `slug`, or the file name without `.md`, and `{path}`
is the file's path inside `dir`. In a template, `{title}`, `{slug}` and `{date}` are filled in.

Opening the Site view starts the dev server if nothing answers at `url` yet. A server Margin
started stops when Margin quits. The page reloads through the dev server's own hot reload as the text saves,
and scrolls to the section the caret is in. The collections are also what the sidebar lists.

## From the command line

`margin help` lists everything. The commands an agent is most likely to want:

```sh
margin open post.md --line 40      # open a file, put the caret on a line
margin open post.md --wait         # return when the file is closed (works as $EDITOR)
margin new "A title" --in Blog     # create a post from the template and open it
margin status --json               # file, title, words, caret, section, view, page address
margin text                        # the editor's text, unsaved changes included
margin selection                   # what is selected
margin replace "new words"         # replace the selection, or pipe the text in
margin view site                   # write | preview | site
margin focus on
margin theme ink
margin run site.reload             # any command by id; `margin commands` lists them
margin snap out.png post.md --view preview --theme paper   # render the window to a PNG
```

Commands that open something start Margin when it is not running. The others fail with exit
code 3. An agent can also just edit the file on disk: the editor picks the change up.

## Themes and settings

Settings are in `~/.config/margin/settings.toml` (⌘, opens it), and saving the file applies
it: the themes for light and dark mode, the font, its size and line height, the text width,
autosave and typewriter scrolling.

A theme is a TOML file. Four are built in (`paper`, `ink`, `chalk`, `graphite`). A file in
`~/.config/margin/themes/` adds a theme, or replaces a built-in one of the same name:

```toml
name = "Paper"
background = "#f6f3ea"
text = "#1b1b2f"
accent = "#ff48b0"
# Optional: dark = true, muted, heading, link, selection, font, mono
```

## Development

```sh
cargo test
cargo run -- --snap /tmp/window.png --open post.md --view preview   # render without a window
```
