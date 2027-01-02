# 烈風エディタ (Reppuu Editor)

軽くて速い、Windows 用のテキストエディタです。Rust で書いています。

[English](#reppuu-editor)

## 主な機能

- 大きなファイルでも、画面を止めずに開いて編集
- CSV・TSV を表の形で表示し、編集・並べ替え・絞り込み
- 正規表現に対応した検索と置換、フォルダーの中をまとめて調べる Grep と Grep 置換
- 矩形選択、複数カーソル、キーマクロ、入力補完
- UTF-8・Shift_JIS・EUC-JP・JIS・UTF-16 などの文字コードの自動判別と変換、改行コードの変換
- タブ、画面の分割、ミニマップ、アウトライン、ブックマーク
- 2 つのファイルの比較と差分表示
- C/C++・HTML・SQL・COBOL・Java・Perl などの色分けと、ファイルの種類ごとの設定
- 急に終わったときの書きかけの内容の復元、自動保存、バックアップ
- キー割り当て、メニュー、ツールバー、色のカスタマイズ
- ライトとダークのテーマ、日本語と英語の画面とヘルプ

## 動く環境

Windows 11 (x64)

## ビルド方法

次のものを入れておきます。

- [Rust](https://www.rust-lang.org/ja/tools/install)(`x86_64-pc-windows-msvc`。1.98 でビルドしています)
- Visual Studio Build Tools の「C++ によるデスクトップ開発」

PowerShell で、このリポジトリのフォルダーから次を実行します。`.cargo\config.toml` の設定が効くように、必ず `app` フォルダーに移ってから `cargo` を実行してください。

```powershell
cd app
cargo build --release -p reppuu
Copy-Item -Recurse help target\release\help
```

できあがるのは `app\target\release\reppuu.exe` です。ヘルプは、EXE と同じフォルダーの `help` から開きます。別の場所に置くときは、`reppuu.exe` と `help` フォルダーを一緒に移してください。ランタイムのインストールは要りません。

設定は `%APPDATA%\Reppuu` に残ります。EXE と同じフォルダーに空の `settings.toml` を置くと、設定もそのフォルダーに残ります。

## 開発について

烈風エディタは、Anthropic の Claude Code による支援を受けて開発しています。

ソースの構成と仕組みは、[全体の構成](docs/architecture.md)から読めます。

## プライバシー

烈風エディタは、開いた文書や入力した内容を外部に送りません。くわしくは[プライバシーポリシー](PRIVACY.md)をご覧ください。

## ライセンス

Copyright (C) 2026-2027 Okutas

烈風エディタは、名前とアイコンを除いて、[GNU General Public License バージョン 3](LICENSE)(GPL-3.0-only)で公開しています。使うことも、直すことも、配ることもできます。ただし、烈風エディタや、それを直したもの・組み込んだものを配るときは、GPL-3.0 に従い、ソースコードも同じライセンスで受け取れるようにしなければなりません。

烈風エディタは無保証です。くわしくは [LICENSE](LICENSE) をご覧ください。

組み込んでいるほかの作者の部品には、それぞれのライセンスが適用されます。一覧は `app/help/licenses.html` にあります。

### 名前とアイコン

**「烈風エディタ」「Reppuu Editor」の名前と、烈風エディタのアイコンを、無断で使うことを禁止します。**

プログラムは GPL-3.0 で公開していますが、名前とアイコンは GPL-3.0 の対象外です。アイコンの著作権は Okutas にあります。

- 手を加えたものを配るときは、この名前とアイコンを使わないでください。別の名前とアイコンに替えてください
- 手を加えていない烈風エディタを、ビルドして使うことと、そのまま配ることだけは、名前とアイコンが付いたままでも認めます

---

# Reppuu Editor

A small, fast text editor for Windows, written in Rust. Its Japanese name is 烈風エディタ.

## Features

- Open and edit large files without freezing the window
- View, edit, sort, and filter CSV and TSV files as tables
- Find and replace with regular expressions, plus Grep and Grep replace for whole folders
- Box selection, multiple cursors, key macros, and completion
- Automatic detection and conversion of encodings such as UTF-8, UTF-16, Shift_JIS, EUC-JP, and JIS, and conversion of line endings
- Tabs, split view, minimap, outline, and bookmarks
- Compare two files and show the differences
- Syntax coloring for C/C++, HTML, SQL, COBOL, Java, Perl, and more, with separate settings for each file type
- Recovery of unsaved text after an unexpected exit, autosave, and backups
- Customizable key bindings, menus, toolbar, and colors
- Light and dark themes; interface and help in English and Japanese

## Requirements

Windows 11 (x64)

## Building

Install the following first:

- [Rust](https://www.rust-lang.org/tools/install) (`x86_64-pc-windows-msvc`; built with 1.98)
- "Desktop development with C++" in Visual Studio Build Tools

In PowerShell, run the following from the folder of this repository. Run `cargo` inside the `app` folder, so that the settings in `.cargo\config.toml` take effect.

```powershell
cd app
cargo build --release -p reppuu
Copy-Item -Recurse help target\release\help
```

This makes `app\target\release\reppuu.exe`. The help is opened from the `help` folder next to the EXE, so move `reppuu.exe` and the `help` folder together. No runtime needs to be installed.

Settings are kept in `%APPDATA%\Reppuu`. If you put an empty file named `settings.toml` in the same folder as the EXE, the settings are kept in that folder instead.

## Development

Reppuu Editor is developed with the assistance of Claude Code by Anthropic.

To learn how the source code is organized and how it works, start with [Architecture](docs/architecture.en.md).

## Privacy

Reppuu Editor does not send the documents you open or the text you type anywhere. See the [privacy policy](PRIVACY.md).

## License

Copyright (C) 2026-2027 Okutas

Except for its name and icon, Reppuu Editor is released under the [GNU General Public License, version 3](LICENSE) (GPL-3.0-only). You may use, modify, and distribute it. If you distribute Reppuu Editor, a modified version of it, or a work that includes it, you must follow GPL-3.0 and make the source code available under the same license.

Reppuu Editor comes with no warranty. See [LICENSE](LICENSE) for details.

Components by other authors are covered by their own licenses, which are listed in `app/help/licenses.html`.

### Name and icon

**You may not use the names "Reppuu Editor" and "烈風エディタ" or the Reppuu Editor icon without permission.**

The program is released under GPL-3.0, but its name and icon are not covered by GPL-3.0. The copyright in the icon belongs to Okutas.

- If you distribute a modified version, do not use this name or icon. Replace them with your own
- The only exception is an unmodified copy of Reppuu Editor: you may build and use it, or distribute it as is, with the name and icon in place
