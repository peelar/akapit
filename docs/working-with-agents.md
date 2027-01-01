# Working with an agent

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

A note is a comment on a passage. Select the passage, right-click it and choose Add Note, or
press ⇧⌘M. Yours are requests to the agent: one that waits with `akapit review --wait` gets the
note as you press Return, and any other finds it the next time it runs `akapit review`. It answers
with a suggestion or a note, and resolves yours. Suggestions and notes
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
