//! アイコンリソース(`res/reppuu.res`)を exe に埋め込む。.res は tools/icon/make-ico.ps1 で生成済みであり、
//! ビルドごとには再生成しない。link.exe は .res をそのまま受け取れる。
//! エクスプローラーで exe に表示されるのは RT_GROUP_ICON の番号 1。ウィンドウアイコンも同じ番号 1 を読み込む(src/icon.rs)。

use std::path::Path;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=res/reppuu.res");
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if os == "windows" && env == "msvc" {
        let dir = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
        let res = Path::new(&dir).join("res").join("reppuu.res");
        println!("cargo:rustc-link-arg-bins={}", res.display());
        // Common Controls 6.0 への依存をマニフェストで宣言する。未指定だとダイアログのコントロール(一覧、チェック等)が旧来の外観になる。
        // マニフェストはリンカーに生成させて EXE に埋め込む。dpiAware は含めない(DPI は winit が実行時に設定する)
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bins=/MANIFESTDEPENDENCY:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'"
        );
    }
}
