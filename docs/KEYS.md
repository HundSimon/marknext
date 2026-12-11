# Keys

`mod` is Ctrl on Linux and Windows and Cmd on macOS. Every command is also in the palette (Ctrl+Shift+P), with its
active shortcut shown beside it as keycaps; press `mod+shift+/` to see all of them on the **Shortcuts**
page, which you can filter.

Two keys differ on macOS, where the system already uses Cmd+H (hide the app) and Cmd+Shift+` (switch windows): find
and replace is Cmd+Alt+F there, and inline code is Cmd+E.

## Anywhere

These work whether the document or the agent panel has the focus.

| Key | Command |
|---|---|
| mod+shift+p | Show all commands |
| mod+shift+/ | Shortcuts page |
| mod+, | Settings |
| ctrl+` | Toggle the agent panel |
| mod+shift+l | Toggle the sidebar |
| mod+shift+e | Show the files in the sidebar |
| mod+alt+], mod+alt+[ | Make the text column wider or narrower |
| mod+alt+=, mod+alt+- | Make the agent panel's text larger or smaller |
| mod+alt+0 | Put the agent panel's text back to its size |
| ctrl+shift+` | Start an agent in a new tab |
| ctrl+pagedown, ctrl+pageup | Next and previous agent tab |
| f6, shift+f6 | Move the focus between the sidebar, the document and the agent panel |

## In the document

These work while the document (rich text or source) has the focus. In the agent panel the same keys go to the program
running there, so Ctrl+P, Ctrl+S or Ctrl+O reach the shell or the agent untouched.

| Key | Command |
|---|---|
| mod+n | New file |
| mod+o | Open file |
| mod+s | Save |
| mod+shift+s | Save as |
| mod+p | Go to a file: recent files, then the folder's |
| mod+shift+o | Go to a heading |
| mod+shift+f | Search the folder's Markdown files |
| mod+f | Find |
| mod+h | Find and replace (Cmd+Alt+F on macOS) |
| mod+/ | Toggle source mode |
| mod+0 | Paragraph |
| mod+1 to mod+6 | Heading 1 to 6 |
| mod+b | Bold |
| mod+i | Italic |
| alt+shift+5 | Strikethrough |
| mod+shift+` | Inline code (Cmd+E on macOS) |
| mod+shift+k | Code block |
| mod+shift+q | Quote |
| mod+shift+] | Bullet list |
| mod+shift+[ | Ordered list |
| mod+shift+x | Task list |
| mod+t | Insert a table |
| mod+enter | In a table: add a row below (elsewhere: a line break) |
| mod+shift+backspace | In a table: delete the row |
| mod+shift+i | Insert an image from a file |
| f8 | Focus mode: dim every block but the one being written |
| mod+alt+r | Send a reference to the current block or selection to the agent |
| mod+alt+s | Send the current block or selection itself to the agent |
| mod+j | Ask AI about the current block or selection |
| mod+alt+n | New post (in a blog) |
| mod+alt+k, or `[[` | Link to another post |
| mod+alt+t | Insert a shortcode |
| mod+alt+m | Insert the summary divider (`<!--more-->`) |

A reference is the file and line range in the agent's own syntax (`@note.md#L12-14` for Claude Code), pasted at its
prompt without Enter, so you can finish the question. The document is saved first so the lines match the file. Agent
profiles and their reference formats can be changed in `settings.json`; see `src/agent/profiles.rs`.

The editor's own keys (arrows, Home and End, undo and redo, Enter and Backspace in lists) work as usual.

The other table commands (add a column, delete a column or the table, toggle the header row) are in the palette under
"Table:". The status line's right end shows the Markdown around the caret, such as `> Quote · ## Heading 2 · **Bold**`,
so the syntax stays visible while the text shows formatted.

## Right-click menus

Each menu shows the keys of the commands in it, unless shortcut hints are off in Settings. Shift+F10 opens the menu of
whatever has the focus: at the caret in the document, or on the selected row in the sidebar.

| Right-click on | What the menu has |
|---|---|
| Selected text | Cut, copy, paste, a Format submenu, Ask AI, and Send to Agent |
| Text with nothing selected | Paste, Select All and Ask AI, where you clicked |
| A link | Open, copy or remove the link. A Markdown file it goes to opens here, anything else in the system's app |
| A table cell | A Table submenu to add and delete rows and columns |
| An image | Copy the image, show it in its folder, or take it out of the document |
| A file | New file beside it, rename, copy its path, show it in its folder, send a reference to the agent, move it to the trash |
| A folder | New file in it, copy its path, show it in the file manager |
| The empty part of the files | New File and Open Folder |
| A post | Mark it as a draft or as ready, copy a link to it, and the file's own menu |
| An agent tab | Close it, close the others, or open a new one |

In source mode the menu has cut, copy, paste and Select All.

A file is renamed in its row: Enter takes the new name, Escape keeps the old one, and `.md` is added when you leave it
out. Links to the file in other documents are not changed, and a renamed post may get a new web address. For Hexo and
Jekyll, where drafts are a folder, use Publish Post instead of the draft mark.

These keys work while the file tree has the focus:

| Key | Command |
|---|---|
| f2 | Rename the file |
| delete | Move the file to the system's trash |

From the palette, Rename File and Move File to Trash are about the file selected in the files, or the open document
when the files are hidden.

## Images, math and export

Images show from their links, and a link relative to the document is read from the document's folder. An image pasted,
dropped on the document or picked with Insert Image is copied into an `assets` folder beside the document and linked by
a relative path, so the two move together; an image already in the document's folder is linked where it is. The
document needs a file first, so its images have a folder to go in. A Markdown file dropped on the window opens. In a
blog, images go where the site serves them instead (see below).

A math block (`$$ … $$`) shows the formula typeset. With the caret in it, or after a press on the formula, it shows its
source to edit, with the formula under it. Inline math and footnote references keep their source, in a look of their
own.

Export as HTML (in the palette) writes the document as one web page with its own light and dark style. Math stays TeX in
the page, and images keep their links, so a page saved beside the document shows them.

## Writing for a blog

A file inside a Hugo, Hexo, Jekyll, Zola, Astro, Eleventy or Docusaurus site is a post. Marknext finds the site by
looking up from the file (or the open folder) for the generator's config file, such as `hugo.toml`, `_config.yml`,
`config.toml` with `base_url`, or `astro.config.mjs`. A file outside any site gets none of this, except the fields
when it has front matter.

**The post's header & details.** A post's front matter shows at the top of the page as a borderless title and compact metadata strip — draft/published status pill, short date, inline `#tags`, and a **Details** toggle. Expanding **Details** (or clicking the date or tags in the strip) reveals the full borderless fields: date (with one-click "Now", keeping its existing format), slug, tags and categories (with site-wide counts and Tab completion), description, and rows for any other keys, using the keys the generator reads (Astro's `pubDate`, Zola's `[taxonomies]`). A value no field can write, such as a nested list, shows as plain monospace text. Typing in a field changes that one line of the front matter, so comments, key order and quoting style elsewhere stay as they were. YAML (`---`) and TOML (`+++`) both work. The caret stays out of the front matter: Ctrl+Home, Up and Backspace stop at the first line after it. **Edit as text** (inside Details) or **Edit Front Matter as Text** in the palette shows its source to edit by hand, and the header comes back once the caret leaves it.

**New Post** (mod+alt+n) asks for a title and makes the file. Hugo and Zola posts go in the section of the open post,
or in `content/posts` (or `content/blog`), and can be a folder with `index.md`, so images sit beside the text. Hexo
and Jekyll posts start in `_drafts`; the others start with `draft: true`. Hugo's archetype or Hexo's scaffold is used
when there is one.

**Publish Post** (in the palette) sets `draft` to false and the date to now. Hexo
and Jekyll drafts move from `_drafts` into the posts folder (Jekyll's get the date in their name). A Hexo
post's asset folder moves with it; if either cannot move, both stay in `_drafts` and nothing is deployed. If `settings.json`
has a publish command, it runs next in the agent panel, from the site's folder. `{title}`, `{file}` and `{path}` in it
stand for the post's:

```json
{ "blog": { "publish": ["sh", "-c", "git add -A && git commit -m 'Publish {title}' && git push"] } }
```

**Links between posts.** Typing `[[` in a post, or mod+alt+k, lists the site's posts. Picking one writes a link the
generator resolves: `{{< ref "posts/a.md" >}}` in Hugo, `@/blog/a.md` in Zola, `{% post_link a %}` in Hexo,
`{% post_url 2026-01-02-a %}` in Jekyll, and a relative path elsewhere.

**Shortcodes.** Hugo's `{{< >}}` and `{{% %}}`, and Liquid's and Zola's `{% %}` and `{{ }}`, are kept exactly as
written, so saving never escapes a `<` or `_` inside them. A paragraph that holds only shortcodes shows as source.
Insert Shortcode (mod+alt+t) lists the generator's own shortcodes along with the site's and its themes'
(`layouts/shortcodes`, `templates/shortcodes`, `_includes`), and puts one in at the caret. One with a closing tag
gets a line of its own for the text in between.

**The summary divider** (mod+alt+m) puts in the generator's marker: `<!--more-->` (Hugo, Jekyll), `<!-- more -->`
(Hexo, Zola) or `<!-- truncate -->` (Docusaurus). It shows as a rule labelled "Summary ends here".

**Images** pasted or dropped into a post go where the site serves them. A Hugo or Zola page bundle keeps them beside
`index.md`. Any other Hugo or Zola post puts them in `static/images/<post>/` and links them as `/images/<post>/a.png`.
Hexo uses the post's asset folder when `post_asset_folder` is on, and `source/images/<post>/` when it is off. Jekyll
uses `assets/images/<post>/`. Links that start with `/` show the image from those folders.

**The posts list** ("Show Posts", or the Posts tab of the sidebar) lists the site's posts, newest first by date and time, with date,
draft state and tags. Type in its filter to narrow it: words match titles, `#tag` matches a tag, and `draft` shows
drafts. The status line's right end counts the words and reading time of the text, leaving out front matter and
shortcodes.

## Find and replace

Ctrl+F opens a bar above the document with the selected text, or the last search. Every match is highlighted as you
type, and the bar counts them. Enter or F3 goes to the next match and Shift+F3 to the one before. Ctrl+H adds a
replace field: Enter there replaces the current match and goes to the next, and Ctrl+Alt+Enter (or "All") replaces
every match in one step that Ctrl+Z takes back. Escape closes the bar, from its fields or from the document. Case is
ignored unless the search has capitals.

Text that is nowhere in the document as typed is looked for by how it is typed on a keyboard, and then misspelled (see
below). The count starts with ≈ when the matches are only close. While the replace field shows, only text as typed is
found, so a replacement never changes a word you did not write.

## How searches match

This goes for Find, Search in Files, Go to File, Go to Heading, the palette, the posts filter, the post picker and tag
suggestions. The Shortcuts filter only forgives misspellings.

| Text | Found by |
|---|---|
| Chinese: 北京 | pinyin without tones (`beijing`, `bei jing`, `beij`) or first letters (`bj`); every reading of a character counts, and ü is `v` or `u` |
| Japanese: 日本語, カード | romaji (`nihongo`, `ka-do`); kanji are read in Japanese only where there is kana beside them |
| Korean: 한글 | romanization (`hangeul`), the keys of the two-set layout (`gksrmf`) or first consonants (`ㅎㄱ`) |
| Accented letters: café, Việt | the plain letters (`cafe`, `viet`) |

Text as typed always comes first. A word of four letters or more may have a letter wrong, missing, extra or swapped (two
from eight letters on), and pinyin may mix up `z`/`zh`, `c`/`ch`, `s`/`sh` and `n`/`ng`, but such matches show only when
there are no others. Tag suggestions leave them out, so that Tab does not change a new tag into an old one.

Go to File, Go to Heading, the post picker and the palette also take letters that are apart (`gthead` for Go to
Heading), the best match first. Search in Files also finds lines that hold all the words in another order.

## The workspace

The workspace is the folder the sidebar, Go to File and Search in Files look in. It is the folder given on the command
line or opened with Open Folder (in the palette), or else the git repository the file is in, or else the file's
folder. In a repository the files are those git lists, so ignored files stay out. Agents start there too.

The sidebar shows the folder's Markdown files or the document's outline. In the files, Enter opens a file and the
arrows move and open folders. In the outline, moving to a heading scrolls the document there and Enter puts the
cursor in it. With the focus on the sidebar's tabs (Shift+Tab from the files or the outline), the left and right
arrows switch between them and Enter goes into the list. Search in Files uses `rg` where it is
installed and reads the files itself for the rest; picking a result opens the file with the match selected.

Started without a file, Marknext opens the last workspace and file, with the cursor where it was. On Linux it runs
once: `marknext notes.md` while it runs opens `notes.md` in the window that is already open.

## Settings

mod+, (or "Settings…" in the palette) shows Settings in the document's place, in the same text column. It sets the
theme, the reading width (a preset or 80-point steps), the agent panel's text size, whether keycap hints and tooltips
show, the model and effort each installed agent starts with, and which agent answers Ask AI. Inside a blog it also lists
the blog's folder and its publish command.

In a model or effort field, the rest of a known word shows in grey: Tab takes it and moves on, Enter takes it and stays.
Up and Down step through an agent's efforts. A field left empty shows what applies instead: the agent's own default or,
for Ask AI, what its agent has above. The command that will run is below, with the part you are editing in color. A
choice is saved when you leave its field, and an effort the agent does not have is not saved. Picking another agent for
Ask AI clears the model and effort it had.

mod+shift+/ shows Shortcuts the same way: every key, grouped by the keys you hold down with it, following your
`keymap.json`. A dot marks the ones that also work in the agent panel. Type to filter by command (`table`), key (`f3`)
or whole shortcut (`ctrl+b`); the filter also finds commands that have no key. The up, down and page keys scroll the
list while you type.

The page's title switches between the two. Escape goes back to the document as you left it, with the same caret,
scroll position and undo history; on Shortcuts it clears the filter first. Pressing a page's own key again also goes
back, and so does opening a file or running a command that works on the text. In the agent panel, Escape still goes to
the program running there.

Each change takes effect immediately. Theme, shortcut hints (`shortcut_hints`) and the agents' choices are written to
`settings.json` in the config folder, preserving every other key; the column width and agent text size are kept with
the session. Custom agents, AI commands and actions, and the publish command are in `settings.json`, and keys are in
`keymap.json`. Each page links to its file, and changes to the files take effect at the next start.

## Changing keys

Put a `keymap.json` in the config folder (`~/.config/marknext/`, or `$XDG_CONFIG_HOME/marknext/`; the palette's "Open
Settings Folder" opens it). It holds a list of bindings read over the defaults when the app starts:

```json
[
  { "key": "ctrl+alt+s", "command": "file::SaveAs" },
  { "key": "mod+p", "command": "-file::QuickOpen" }
]
```

A binding gives a key to a command and takes that key from any command that had it. A command with a leading `-`
removes that key from it. Command names are the ids in `src/commands/mod.rs`, such as `file::Save`, `edit::Heading2`
and `view::ToggleAgentPanel`. A broken file or an unknown command is reported in the status line, and the defaults stay.

## When another program changes the file

The file is checked a few times a second. If the document has no unsaved edits, the changed blocks are swapped in
place and highlighted for a moment; Ctrl+Z takes the change back. If you have unsaved edits to other blocks, both sets
of changes are kept and saved together. If you and the other program changed the same block, a bar above the document
offers three choices, also in the palette under "Conflict": compare the two versions, take the version on disk, or keep
yours and write it over the file. Nothing is saved over the file until you choose.

## Ask AI

mod+j opens a line under the blocks the selection touches (or the block at the cursor). Type what should change or come
next; an AI command-line tool runs once with that text and your request. On an empty line, what it writes goes there.

| Key | While you type | While it runs | With a reply | When it failed |
| --- | --- | --- | --- | --- |
| enter | Rewrite the text | | Put the reply in | Try again |
| alt+enter | Write something to go below it | | Put it in the other way | |
| up | Bring back the last request (empty line only) | | | |
| mod+j | | Ask again, words kept | Ask again, words kept | Ask again, words kept |
| escape | Close the line | Stop | Discard the reply | Close the line |

Enter replaces the text or, if you asked with alt+enter, puts the reply below it. Text that would be replaced is dimmed.
Putting a reply in is one step that Ctrl+Z takes back. If you edit the text after asking, the reply can only go below it.
Clicking back into the document closes a line with nothing typed in it; otherwise the line stays, and mod+j in its text
returns to it.

There are no built-in actions. Ones you add under `ai` in `settings.json` are in the palette as "AI: …".

The first agent found on PATH does the work, looked for in the order of `src/agent/cli.rs`: `claude -p`, `codex exec`,
`opencode run`, `pi -p` and so on. Settings (mod+,) can pick another and give it a model and an effort. The `ai` section
of `settings.json` holds those, and can add commands of your own and actions; see `src/agent/actions.rs`. The app keeps no
keys and calls no service itself.
