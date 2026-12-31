# Akapit

A Markdown editor for writing blog posts. It opens at once, shows the text and nothing else when
you want that, and puts the post's real page from your site's dev server beside the text when
you want that. Everything a person can do in it, an agent can do from the command line, and
an agent's edits arrive as suggestions you accept or reject.

Built on [Rune](https://github.com/anomalyco/rune). macOS is the main platform; it also builds
and runs on Linux, without the embedded web view.

## Install

On macOS, with Rust installed:

```sh
scripts/install-mac.sh
```

This builds a release binary and installs `Akapit.app` in `~/Applications` and the `akapit`
command in `~/.local/bin`. Elsewhere, `cargo build --release` gives `target/release/akapit`.

## Writing

`akapit post.md` opens a file, and `akapit ~/blog` opens a folder. The window has three views,
switched in the top bar or with ⌘1, ⌘2 and ⌘3:

| View | Shows |
| --- | --- |
| Write | The editor alone. |
| Preview | The editor beside the rendered Markdown, which follows the caret. |
| Site | The editor beside the post's page on your site's dev server. |

The editor styles Markdown as you type. The marks (`**`, `#`, `>`, backticks, a link's address)
are hidden until the caret or the selection touches what they mark; View > Show or Hide
Markdown Marks turns that off.

Front matter is shown as properties above the text: one row per key, a checkbox for `true` and
`false`, lists as comma-separated values. Editing a property rewrites only its own line of
YAML. Lines it does not understand are shown as they are. ⌘Z takes back the last change
wherever it was made, in the text or in a property.

Focus mode (⇧⌘F, Escape to leave) hides everything but the text, dims all but the paragraph you
are in, and keeps the line you are writing in the middle of the window.

⌘P goes to a file, a heading, a command or a theme. ⇧⌘P lists commands only. ⌘N starts a new
post from the collection's template.

⌘F finds in the text and ⌥⌘F also replaces; ⌘G and ⇧⌘G step through the matches. A search in
lower case ignores case. Replacing all matches is one step to undo.

Spelling is checked by the system's checker. Right-click a word for guesses, to learn it, to
pick languages, or to switch the check off (also Edit > Check Spelling While Typing).

The text saves itself a quarter of a second after you stop typing. A change made to the file
by something else, such as an agent or `git checkout`, shows up in the editor at once and is
highlighted for a moment.

## The site beside the text

A site is a folder with an `akapit.toml`. `akapit init` writes one from what it finds:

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

Opening the Site view starts the dev server if nothing answers at `url` yet. A server Akapit
started stops when Akapit quits; one you started yourself is left alone, and if it goes away
Akapit starts its own. The page reloads through the dev server's own hot reload as the text saves,
and scrolls to the section the caret is in. Clicking a paragraph in the page puts the caret
at that spot in the text. The collections are also what the sidebar lists.

## Working with an agent

An agent does not write into your post. It proposes, and you decide:

```sh
akapit suggest --as Amp --find "doing its thing" --why "Names the limit." "working inside its context window"
akapit suggest --as Amp --all < rewritten.md      # one suggestion per change in a whole rewrite
akapit note --as Amp --find "this line stopped me" "Link the post here."
akapit review --wait --json                       # returns when you accept, reject, resolve or add a note
```

Each suggestion is a card under its paragraph, with the old words struck through in the text,
the new words, who suggests them and why. Accept or Reject on the card, or from the keyboard:

| Key | Does |
| --- | --- |
| ⌥⌘↓ and ⌥⌘↑ | Go to the next or previous suggestion or note |
| ⌘↩ | Accept the suggestion at the caret and go on to the next |
| ⇧⌘⌫ | Reject it |
| ⇧⌘M | Leave a note on the selection, or on the paragraph the caret is in |

⌘Z after accepting brings the suggestion back. Review > Accept All and Reject All settle
everything at once.

A note is a comment on a passage. Yours are requests to the agent: it reads them with
`akapit review`, answers with a suggestion or a note, and resolves yours. Suggestions and notes
are kept in `~/.config/akapit/review/`, never in the Markdown file, so the site only ever shows
text you accepted. They follow their passages as you edit around them.

`akapit skill install` writes a skill into `.agents/skills/using-akapit/` of the current
project that teaches an agent all of this (`--global` installs it for every project, and
`akapit skill` prints it).

## From the command line

`akapit help` lists everything. Besides the review commands above, the ones an agent is most
likely to want:

```sh
akapit open post.md --line 40      # open a file, put the caret on a line
akapit open post.md --wait         # return when the file is closed (works as $EDITOR)
akapit new "A title" --in Blog     # create a post from the template and open it
akapit status --json               # file, title, words, caret, section, view, page address
akapit text                        # the editor's text, unsaved changes included
akapit selection                   # what is selected
akapit replace "new words"         # replace the selection, or pipe the text in
akapit view site                   # write | preview | site
akapit focus on
akapit theme ink
akapit run site.reload             # any command by id; `akapit commands` lists them
akapit snap out.png post.md --view preview --theme paper   # render the window to a PNG
```

Commands that open something start Akapit when it is not running. The others fail with exit
code 3. An agent can also just edit the file on disk: the editor picks the change up.

## Themes and settings

Settings are in `~/.config/akapit/settings.toml` (⌘, opens it), and saving the file applies
it: the themes for light and dark mode, the font, its size and line height, the text width,
autosave and typewriter scrolling.

A theme is a TOML file. Four are built in (`paper`, `ink`, `chalk`, `graphite`). A file in
`~/.config/akapit/themes/` adds a theme, or replaces a built-in one of the same name:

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
