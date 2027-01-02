# Architecture

[日本語](architecture.md)

Reppuu Editor is a text editor for Windows, written in Rust. The source code is a Cargo workspace in the `app` folder, split into 12 crates.

This document describes what each crate does, how processes and windows relate, how work is divided among threads, and what happens between a key press and the screen update.

Other documents:

- [Text buffer](text-buffer.en.md)
- [Loading and saving files](files.en.md)

Comments in the source code are written in Japanese.

## Principles

- **Code that calls the Windows API lives in `platform-win`.** Other crates use OS features through traits defined in `platform`.
- **The UI thread is never blocked.** File I/O, and searching or counting in large documents, run on background threads.
- **On-screen parts are drawn by the editor itself.** The text, tabs, toolbar, and search panel are turned into a list of drawing commands and passed to the renderer. Menus, dialogs such as the settings, and the outline window use standard Windows controls.

## Crates

| Crate | Role |
|---|---|
| `app` | The executable, `reppuu.exe`. Event loop, window management, and command execution |
| `core` | Text data structure, editing, selection, undo and redo, loading and saving |
| `encoding` | Character encoding detection and conversion |
| `syntax` | File type definitions, syntax highlighting, bracket matching, outline analysis |
| `csv` | CSV and TSV parsing, column width calculation |
| `search` | Search, replace, Grep, and tag file lookup |
| `config` | Reading and writing settings and history files, definitions of setting items |
| `lang` | Table of UI text in Japanese and English |
| `view` | Column calculation, screen layout, and building the list of drawing commands |
| `ui` | Parts for the search panel and toolbar, such as input fields, buttons, and check boxes |
| `platform` | Traits for OS features, and the drawing command types |
| `platform-win` | Windows implementation of the traits in `platform` |

### Dependencies

Arrows point from the crate that uses to the crate that is used. To keep the diagram readable, arrows to `platform`, `encoding`, and `lang` are left out.

```mermaid
flowchart TD
    app --> ui
    app --> search
    app --> view
    app --> csv
    app --> config
    app --> syntax
    app --> core
    app --> platform-win
    ui --> view
    ui --> core
    view --> csv
    view --> config
    view --> core
    search --> config
    search --> core
    csv --> syntax
    csv --> core
    config --> syntax
    syntax --> core
```

The three crates left out are used as follows. They do not depend on any other crate in the workspace.

| Used crate | Used by |
|---|---|
| `platform` | `app`, `ui`, `view`, `search`, `config`, `syntax`, `core`, `platform-win` |
| `encoding` | `ui`, `view`, `search`, `core`, `platform-win` |
| `lang` | `config`, `core`, `platform-win` |

Only `app` uses `platform-win`. It creates the implementations with functions such as `create_renderer` and `create_file_store`, and then handles them as trait objects.

## Processes and windows

### Process

Instances of Reppuu Editor that use the same settings folder normally run as a single process.

When the editor is started a second time, the new process sends the files to open and other options to the first process through a named pipe, then exits without showing a window. The pipe name is different for each settings folder. See `app/src/instance.rs` and `platform-win/src/instance.rs`.

### Windows and the hub

- **`Win`** (`app/src/app.rs`): the state of one window. It holds the document, the scroll position, the renderer, and running background jobs.
- **`Hub`** (`app/src/hub.rs`): owns every `Win` and passes events from winit to the right window.

Each window holds one document. Each tab is also a separate window. Only one window in a group is visible at a time. Switching tabs shows the next window at the same position, then hides the previous one.

Split view happens inside a single window. Each pane shows a different position in the same document.

### Requests from a window to the hub

Some work cannot be done within one window, such as opening a new window or applying settings to the other windows. The window puts a request (`HubRequest`) in a queue, and the hub runs the requests after event handling is finished.

Messages and dialogs are not shown during event handling either. They are queued as a `Notice` and shown afterward. A dialog runs its own event loop, so showing one in the middle of event handling would make event handling reentrant.

## Threads

There is one UI thread. It handles input and drawing for all windows. Work that takes time runs on other threads, as follows.

| Work | Main source files |
|---|---|
| Loading and saving files | `core/src/loader.rs`, `core/src/saver.rs` |
| Search and Replace All | `app/src/bg.rs` |
| Grep | `search/src/grep/run.rs` |
| Recounting display rows when wrapping is on | `app/src/rowcount.rs` |
| Syntax highlighting and CSV states | `app/src/marktable.rs` |
| Outline analysis | `app/src/outline_ui.rs` |
| Table filtering | `app/src/tablefilter.rs` |
| Diff calculation | `app/src/diff_ui.rs` |
| Counting characters in a large selection | `app/src/selcount.rs` |
| Checking for external changes | `app/src/watch.rs` |
| Writing recovery data | `app/src/recovery.rs` |
| Reading the output of external commands | `app/src/hub/exechub.rs` |
| Waiting for a second instance | `platform-win/src/instance.rs` |

Grep uses one thread to walk the folders, several threads to search the files, and one thread to put the results in order.

### Passing text to a thread

Background threads receive a copy of the text. The text is a sequence of chunks of up to 64 KB each, shared with `Arc`. Copying it does not copy the characters, and only the chunks that are edited are created anew. This is why you can keep editing during a save or a search.

### Receiving results

A background thread puts its results in a channel and sends a `UserEvent` to wake the UI thread. A `UserEvent` for a window carries the window's number (`WinKey`), and is dropped if that window is already closed.

- Results that keep arriving, such as those from loading or Grep, are taken in for about 8 milliseconds at a time. The rest waits for the next round, so input and drawing can run in between.
- If the text changes after a job has started, each kind of job has its own rule: it is canceled, its old result is discarded, or only the changed part is calculated again.

## From a key press to the screen

```mermaid
sequenceDiagram
    participant W as winit
    participant H as Hub
    participant N as Win
    participant E as Editor (core)
    participant V as view
    participant R as Renderer (platform-win)

    W->>H: WindowEvent
    H->>N: Pass to the target window
    N->>N: Look up the key binding
    N->>E: Run the command
    E-->>N: What changed (Outcome)
    N->>V: Build commands for the area to redraw
    V-->>N: DrawList
    N->>R: begin_frame / execute / end_frame
```

1. The hub passes the event to the target window.
2. The window decides where the key goes. If something like the search panel is taking input, the key goes there.
3. A key for the text is turned into a command (`AppCommand`) using the key binding table (`app/src/keytable.rs`). A character key with no binding is typed as text.
4. Editing commands are run by `Editor` in `core`. `Editor` records the change in the history and returns what changed.
5. The window works out which area to redraw.
6. `view` builds a list of drawing commands (`DrawList`) for that area.
7. The renderer runs the list and updates the screen.

Redrawing happens while the command is being handled, without waiting for a redraw request from the OS.

After events are handled, the hub calls each window's regular processing (`Win::tick`). This blinks the caret, checks whether it is time to autosave, updates the state of the menus, and so on. The editor then sleeps until the next scheduled time. If nothing is scheduled, it uses no CPU until the next event.

## External libraries

| Library | Used for |
|---|---|
| `winit` | Windows and the event loop |
| `windows` | Calling the Windows API |
| `fancy-regex` | Regular expressions |
| `encoding_rs` | Character encoding conversion |
| `memchr` | Searching bytes |
| `unicode-width`, `unicode-segmentation` | Character widths and grapheme boundaries |

Reading and writing settings files (TOML), CSV parsing, syntax highlighting, and the on-screen parts are implemented in this repository.

## Build settings

- Release builds are optimized for size (`opt-level = "z"`, LTO, and `panic = "abort"`).
- The C runtime is linked statically (`app/.cargo/config.toml`). No separate runtime needs to be installed.
- UI text is written in the table in `lang`, with Japanese and English side by side. If either one is missing, the build fails.
