# Loading and saving files

[日本語](files.md)

This document describes character encodings, loading, the steps of saving, detecting external changes, and recovery after a crash. For how the text is held, see [text-buffer.en.md](text-buffer.en.md).

The main source files are in `app/crates/encoding/src` and `app/crates/core/src`.

## Principles

- **Bytes that cannot be decoded are not lost. They are written back as they were.** The exceptions are listed in [Bytes that cannot be decoded](#bytes-that-cannot-be-decoded).
- **If saving fails, either the original file or the edited text remains.**
- **Reading and writing are done on background threads.**

## Character encodings

### Supported encodings

UTF-8, UTF-16 (LE and BE), CESU-8, UTF-7, Shift_JIS, EUC-JP, JIS (ISO-2022-JP), Latin1 (Windows-1252), and Windows code pages.

Code pages are converted with the Windows API. The others are converted with `encoding_rs` and code in this repository.

### Automatic detection

The first 32 KB of the file is checked in this order (`detect.rs`):

1. BOM
2. A declaration in the file (`encoding` in XML, `charset` in HTML, or `coding` in the first two lines)
3. An uneven distribution of 0x00 bytes (UTF-16 without a BOM)
4. An encoding that can decode the contents correctly

If none of these match, the file is read as UTF-8. Latin1, and code pages without a declaration, are never chosen automatically.

### Bytes that cannot be decoded

Bytes that cannot be decoded in the chosen encoding are placed in the text one by one as characters in the Unicode private use areas (`escape.rs`). They are turned back into the original bytes when the file is saved.

| Original data | Character in the text |
|---|---|
| A byte that cannot be decoded | U+10FF00 + the byte value |
| Shift_JIS user-defined characters (F040 to F9FC) | U+E000 to U+E757 |
| Shift_JIS characters whose code would change if read and written back | U+100000 + the original code |

The third row is for characters that have more than one code. They are treated as the normal character when displayed, copied, or saved in another encoding.

Characters at U+100000 and above in a UTF-8 file would collide with this mapping, so their bytes are also placed in the text one by one.

In the following cases, saving may change the bytes:

- In code pages where a character can take three or more bytes, bytes that cannot be decoded are not preserved.
- JIS and UTF-7 have more than one way to write the same character. When saved, the file uses the form that Reppuu Editor writes.

### Characters lost when saving

Before saving, the editor looks for characters that the chosen encoding cannot represent. This check is not done for code pages where a character can take three or more bytes. If any are found, the editor asks before saving. If you go ahead, those characters become `?`.

## Loading

A background thread reads the file piece by piece, converts it to UTF-8 chunks, and sends them to the UI thread (`loader.rs`).

- The part read so far is displayed, and you can scroll while loading. You can edit once loading is finished.
- Other apps can open the file while it is being read.
- When reading starts, the modified time, size, and read-only attribute of the file (`DiskStamp`) are recorded. They are used to detect external changes.

Line breaks are not converted. The line break inserted with Enter follows the first line break in the file.

## Saving

A copy of the text is passed to a background thread, which does the saving (`saver.rs`). You can keep editing during a save.

### Normal steps

```mermaid
flowchart TD
    A[Resolve links to the real path] --> B{Read-only?}
    B -- Yes --> X[Do not save]
    B -- No --> C[Check for external changes and characters that would be lost]
    C --> D[Write to a temporary file in the same folder]
    D --> E[Wait until it is written to the disk]
    E --> F[Make a backup, if turned on]
    F --> G[Replace the original file with the temporary file]
```

The original file is touched only in the last step. If saving fails or is canceled before that, the original file is unchanged.

- The replacement uses `ReplaceFileW`, which keeps the attributes, access rights, and creation time of the original file.
- The check for external changes is made before writing starts, again before the backup, and again just before the replacement.
- If the replacement fails and the original file is gone, the temporary file with the edited text is kept, and the editor shows where it is.

### Writing directly to the file

The original file is written directly in these cases:

- It has two or more hard links, because replacing it would break the link.
- A temporary file cannot be created in the same folder.

In these cases, the original file is first copied to another place.

- If saving succeeds, the copy is deleted.
- If saving is canceled, the original is restored from the copy.
- If writing fails, the copy is kept, and the editor shows where it is.

### Backups

If turned on, a copy of the original file is kept before it is replaced (`backup.rs`). There are four ways to name it: change the extension to `.bak`, use numbers, add the date, or use a custom format.

The copy is written to a temporary file first and then renamed, so a failure does not leave an incomplete backup.

## External changes

While the window is active, the editor checks every five seconds whether the open file has been changed by another app (`watch.rs`). It compares the modified time and size with the recorded values.

A difference is not reported right away. The editor waits a little and checks again, and reports the change if the values have settled. This avoids reloading a file while another app is still writing it.

For each document, you can choose to be asked, reload automatically, show a message in the status bar only, or do nothing. Automatic reloading happens only if the document has no changes.

By default, other apps cannot write to the file while it is open (`app/crates/app/src/lock.rs`). A setting changes this to block reading as well, or to block nothing.

## Recovery after a crash

Unsaved changes are written to a recovery folder (`recovery.rs`).

- They are written 30 seconds after the last edit.
- For documents over 64 MB, the second and later writes happen five minutes after the previous one.
- They are deleted when the document is saved or closed.

If data from a process that has ended is found at the next start, the editor asks whether to recover it. Data from other running instances of Reppuu Editor is left alone.

### Format

Two files are created for each document.

| File | Contents |
|---|---|
| `<name>.<number>.body` | The text, as the internal UTF-8 |
| `<name>.info` | The original path, encoding, line break, caret position, the number and size of the matching text file, and so on |

Each time, the editor writes the text with a new number, then the information, and then deletes the old text. Wherever this stops, the text that the information file points to still exists, so either the previous or the current version can always be read.

## Autosave

If turned on, documents with changes are saved at a set interval. The steps are the same as for a normal save.

If a confirmation would be needed, such as when the file has been changed externally or characters would be lost, the save is skipped and a message appears in the status bar.
