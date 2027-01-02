# Text buffer

[日本語](text-buffer.md)

This document describes how the text is held in memory, how edits and undo are recorded, and how long lines and wrapping are handled. For the overall structure, see [architecture.en.md](architecture.en.md).

The main source files are in `app/crates/core/src`.

## How the text is held

The text (`TextBuffer`, `buffer.rs`) is always held as UTF-8, whatever the encoding of the file. It is not one long string, but a sequence of chunks (`Chunk`, `chunk.rs`) of up to 64 KB each.

```mermaid
flowchart LR
    subgraph TextBuffer
        direction LR
        C0["Chunk 0<br>up to 64 KB"] --- C1["Chunk 1"] --- C2["Chunk 2"]
    end
    I["For each chunk: start position<br>and running total of line breaks"] --> TextBuffer
```

- **Positions are byte offsets from the start of the text.**
- A chunk never ends in the middle of a character, or between CR and LF. This allows line breaks to be counted within each chunk.
- Each chunk holds the number of line breaks it contains, by type.
- `TextBuffer` holds the start position of each chunk and the running total of line breaks.

### Converting between line numbers and positions

There is no table of the positions of all lines. To find the position of a line, the running total of line breaks is used to pick a chunk, and only that chunk is scanned. Finding the line number of a position works the same way.

### Editing

An edit rewrites only the chunks at that position.

| Size of the chunk | What happens |
|---|---|
| Over 64 KB | It is split into pieces of about 32 KB |
| Under 16 KB | It is merged with a neighbor if they fit |

### Copies

Chunks are shared with `Arc`. Copying a `TextBuffer` does not copy the characters, and only the chunks changed by later edits are created anew.

Background threads for saving, searching, syntax highlighting, and so on receive such a copy. The text they see does not change even if editing continues.

### Line breaks

CRLF, LF, and CR are treated as line breaks. An option for each document (`EolMode`) adds NEL (U+0085), LS (U+2028), and PS (U+2029). The option is fixed when the document is opened and does not change while it is open.

If a document contains several types of line breaks, they are kept as they are.

## Editing and history

All changes to the text go through `Editor` (`editor.rs`). `Editor` also holds the selection and the caret position, and records each change in the history (`History`, `history.rs`).

### What is recorded

A normal edit is recorded as one entry with the following:

- The position
- The text removed and the text inserted
- The selection and caret position before and after the edit

Consecutive typing, consecutive Backspace, and consecutive Delete are each merged into one entry. Pasting and Enter are not merged.

Operations that change many places at once have their own forms.

| Operation | What is recorded |
|---|---|
| Replace All, box editing | The distance from the previous replacement, the text removed, and the text inserted. If all the strings are the same, only one is kept |
| Unifying line breaks | The original type of each changed line break, and the distance between them |
| Editing with multiple cursors | The list of replacements, and the positions of all cursors before and after |

### Limit

There is no limit on the number of entries. There is a limit of 32 MB on memory, and the oldest entries are discarded when it is exceeded. Before running a single operation that would exceed the limit, the editor warns that it cannot be undone and asks for confirmation.

### Modified or not

The history remembers how many entries it had when the document was saved. If the current number is the same, the document is unmodified. Undoing back to the saved state also clears the modified mark.

## Large edits

Replace All is calculated on a background thread. So are box editing, indenting, and line operations over a large range.

1. A copy of the text is passed to a background thread.
2. The thread creates the list of replacements and the new text. Chunks that do not change are shared with the original text.
3. The UI thread swaps in the new text and records it in the history as one edit.

You cannot edit the text during the calculation, but you can scroll. Pressing Esc cancels it: the result is discarded, and the text stays as it was.

Operations other than Replace All run in the background when they cover 50,000 lines or more, or 16 MB or more (`boxplan.rs`). Smaller edits are done right away on the UI thread.

## Things that remember positions

Bookmarks, marks for modified lines, and the jump history remember positions or line numbers in the text. On every edit, those after the changed range are moved by the amount added or removed (`track.rs`, `bookmarks.rs`, `modlines.rs`).

## Long lines

A line longer than 4 KB is managed in segments of about 4 KB (`segments.rs`).

Each segment holds its size in bytes and its width in columns. The width of a tab depends on the column where it starts. For this reason, the widths before and after the first tab are held separately, so the total can be calculated from any starting column.

This means that even a very long line can be displayed by looking only at the visible part. When the line is edited, only the segments near the change are rebuilt.

## Wrapping

A **logical line** is the text up to a line break. A **display row** is one row on the screen after wrapping. The location of a display row is given by the logical line number and the index of the row within that line.

When wrapping is on, the scroll bar needs the number of display rows in the whole document. It is found as follows (`app/crates/view/src/rowindex.rs`):

- Logical lines are divided into blocks of about 128 lines, and only the number of display rows in each block is held.
- Blocks that have not been counted are estimated from the average of those that have.
- The rest are counted on a background thread, and the results replace the estimates.
- After an edit, only the changed blocks are counted again. Results for the other blocks are kept.

## Syntax highlighting states

Some highlighting spans lines, such as block comments. To color the top of the screen, the editor needs to know the state before that point.

The highlighting state is recorded at about every 4 KB of text (`app/crates/syntax/src/marks.rs`). Drawing starts from the nearest record, so the document does not have to be read again from the beginning.

After an edit, states are recalculated in order from the changed position. Once a calculated state matches the record, the records after that point can be used as they are.

Quoted fields in CSV can also span lines, so they use the same mechanism.
