---
name: using-akapit
description: Drives Akapit, the Markdown editor the user writes in, through its `akapit` command line. Reads the open file, caret and selection, proposes edits as suggestions the writer accepts or rejects, and trades notes on passages. Use when the user is writing or editing a post in Akapit and asks for feedback, a rewrite, a review, or a change to their text, or mentions Akapit, suggestions, or notes in their editor. Not for Markdown files the user does not have open in Akapit.
---

# Using Akapit

Akapit is the Markdown editor the user writes posts in. The `akapit` command talks to the running window, so you can see what the writer sees and work beside them. Every command takes `--json`. `akapit help` lists all of them.

## Propose changes to the writer's prose; do not make them

When the writer has a file open in Akapit, change its prose with `akapit suggest`, not by editing the file and not with `akapit replace`. A suggestion appears as a card under the passage, and the writer accepts or rejects each one. The file on disk stays as it is until they accept, so their site preview never shows text they did not approve.

Write to the file directly (or use `akapit replace`) only when the writer asks you to apply a change without review, for front matter, and for files that are not open. Edits to the file on disk show up in the editor at once.

Never run `akapit accept` on your own suggestions. Accepting is the writer's decision.

## See what the writer sees

- `akapit status --json`: the open file, the caret's line, the section the caret is in, the selection's offsets, the view, and how many suggestions and notes are pending.
- `akapit text`: the text in the editor, including changes not saved yet. Read this, not the file, before you quote a passage.
- `akapit selection`: the selected text. "This", "this paragraph", and "here" in the writer's request mean the selection, or the paragraph at the caret's line when nothing is selected.

Exit code 3 means Akapit is not running. `akapit open FILE` starts it and opens the file; `akapit open FILE --line N` also puts the caret on a line.

## Suggest

Replace one passage:

    akapit suggest --as NAME --find "the passage exactly as it reads now" --why "one short reason" "the passage as it should read"

Rewrite several places at once by sending the whole text. Akapit compares it with the current text and makes one suggestion per change:

    akapit text > /tmp/post.md
    # edit /tmp/post.md
    akapit suggest --as NAME --all --why "one short reason" < /tmp/post.md

Without `--find` or `--all`, the text replaces the writer's selection.

- `--find` takes the passage exactly as `akapit text` prints it, Markdown marks included, and it has to occur once. When it occurs more than once, quote more of the text around it.
- To add text, quote the sentence it goes after and repeat that sentence in the new text.
- Keep each suggestion to one idea, and say why in `--why`; the writer reads the reason on the card.
- `--as` is the name the writer sees on the card. Use your product name, such as Amp or Claude.
- A new suggestion for a passage replaces your pending one for it, so revise by suggesting again.
- Suggestions cover the body only. Change front matter in the file.

## Notes

A note is a comment on a passage. Notes from the writer are requests to you.

- `akapit review --json` lists what is pending under `pending`, each with an `id`, `kind` (`suggestion` or `note`), `from`, `line`, `passage`, and `text`. A note with `"from": "writer"` is the writer asking for something about that passage.
- Answer a writer's note with a suggestion for its passage or a note of your own, then run `akapit resolve ID` for the writer's note.
- `akapit note --as NAME --find "passage" "the note"` leaves a note. Use one for a question or an observation that is not a change to the text, such as a claim that needs a source. `--line N` attaches it to the paragraph at that line instead.
- `closed` in the review lists what became of earlier items: `accepted`, `rejected`, `resolved`, `replaced`, or `outdated` (the writer deleted the passage). Do not suggest a rejected change again unless the writer asks.
- `akapit review --wait --json` returns when the writer adds a note or settles a suggestion, and at once when they did since an agent last read the review. Use it to wait for their answer instead of asking them to tell you. Once you have answered what it returned, run it again, until the writer says they are done. If the command times out, run it again; nothing is lost in between.

## Other commands

- `akapit new "Title" --in COLLECTION` creates a post from the site's template and opens it.
- `akapit view write|preview|site` switches between the editor alone, the rendered Markdown beside it, and the site's page beside it.
- `akapit commands` lists every action of the app by id, and `akapit run ID` runs one.
