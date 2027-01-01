# Writing

Akapit reopens your last file or folder. On the first launch, open a Markdown file (⌘O),
open a folder (⇧⌘O), or start a new post (⌘N) and choose where to save it.

From the command line, `akapit post.md` opens a file and `akapit ~/blog` opens a folder.
Switch views in the top bar or with ⌘1, ⌘2 and ⌘3.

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
