//! 烈風エディタ(reppuu.exe)。ファイルを開いて、閲覧・編集する。

// コンソールを出さない
#![windows_subsystem = "windows"]

mod alignstate;
mod app;
mod args;
mod assist_ui;
mod assoc;
mod autosave;
mod bg;
mod bgimage_ui;
mod big;
mod bookmark_ui;
mod bracket;
mod cmdnames;
mod colors;
mod complete_ui;
mod config;
mod csvstate;
mod ctrlcode;
mod custommenu;
mod deferred;
mod dialogs;
mod diff_ui;
mod dnd;
mod dock_ui;
mod edit;
mod editops;
mod exec;
mod exec_ui;
mod exthelp;
mod extlib;
mod fileops;
mod fileprops;
mod filetree;
mod filetree_ui;
mod filetype;
#[cfg(test)]
#[path = "../../../test/app/unit/filetype_tests.rs"]
mod filetype_tests;
mod find;
mod fkey_ui;
mod grep_panel;
mod grep_ui;
mod grepargs;
mod groups;
mod groupwin;
mod headersrc;
mod highlight;
mod history_ui;
mod hlstate;
mod htmlcopy;
mod hub;
mod icon;
mod iconfiles;
mod icons;
mod importexport;
mod indentdetect;
mod instance;
mod isearch;
mod isearch_ui;
mod jump_history_ui;
mod jump_ui;
mod keyhelp;
mod keyhelp_ui;
mod keymacro;
mod keymap;
mod keyname;
mod keypage;
mod keytable;
mod keywords;
mod launch;
mod layout;
mod listedit;
mod lock;
mod macrorec;
mod macrorun;
mod mainmenu;
mod mainmenupage;
mod manual;
mod marktable;
mod menu;
mod menupage;
mod minimap_ui;
mod multicmd;
mod nextmatch;
mod openfile;
mod outline_scan;
mod outline_ui;
mod outline_window_ui;
mod profile;
mod profile_ui;
mod recent;
mod reconvert_ui;
mod recovery;
mod replace_ui;
mod response;
mod rowcount;
mod save;
mod search_box;
mod search_ui;
mod selcount;
mod settings_ui;
mod shared;
mod split;
mod sqlplus;
mod startup;
mod tabbar_ui;
mod tableedit;
mod tablefilter;
mod tablejob;
mod tablemarks;
mod tableops;
mod tablerows;
mod tablestate;
mod tableui;
mod tabs;
mod tagfile;
mod tagfile_ui;
mod tagjump_ui;
mod titles;
mod toolbar_ui;
mod toolbarpage;
mod toolbarset;
mod tray;
mod typeexchange;
mod typefile_ui;
mod typelist;
mod watch;
mod wheelkeys;
mod winlist;
mod winmanager;
mod winmemory;
mod winsize;
mod word_history;

use winit::event_loop::EventLoop;

use crate::app::UserEvent;
use crate::args::Args;
use crate::hub::Hub;
use crate::instance::Role;

fn main() {
    // 起動引数と設定のコードページが OS で利用可能か判定するため、読み込み前に API を登録する
    reppuu_platform_win::register_code_page_api();
    // 起動のときのダイアログの F1 も効くように、ダイアログを出すより先に登録する
    manual::register_dialog_help();
    // `-@=<ファイル>` は、引数を読む前に、ファイルの中の引数に置き換える
    let mut args = Args::parse(response::expand_response_files(
        std::env::args_os().skip(1),
        response::read_response_file,
    ));
    // 設定の置き場所とプロファイルを、ここで 1 回だけ決める(要れば、プロファイルマネージャを出す)。
    // 「閉じる」が選ばれたら、ウィンドウを出さずに終わる
    let Some(place) = profile::resolve_placement(&args) else {
        return;
    };
    // 既存の烈風エディタが動作中なら起動引数を転送し、ウィンドウを作らずに終了する(イベントループ作成前に行う)。
    // なければ自身が最初のプロセスとなり、後続からの要求を待ち受ける。IPC の名前は設定ディレクトリで分離する
    let role = instance::enter(&args, place.location.as_ref());
    if matches!(role, Role::Delivered | Role::AlreadyRunning) {
        return;
    }
    // タスクトレイを利用できるのは待ち受け側になれた起動のみ(IPC が届かないプロセスを見えないまま常駐させないため)。
    // `-NOWIN` はトレイ利用可能時のみ有効とし、利用不可時は無視して通常ウィンドウを表示する
    // (待ち受け開始に失敗した場合も利用不可にする)
    let mut tray_usable = matches!(role, Role::First(_));
    // ウィンドウ作成前に UI スレッドを OLE(STA) 初期化する(D&D ターゲットとファイルダイアログに必要)
    reppuu_platform_win::init_ole();
    let mut builder = EventLoop::<UserEvent>::with_user_event();
    {
        // アウトラインウィンドウ宛てのキーを OS ダイアログ処理(Tab・Enter・Esc・アクセスキー)へ渡す
        use winit::platform::windows::EventLoopBuilderExtWindows;
        builder.with_msg_hook(reppuu_platform_win::outline_message_hook);
    }
    let event_loop = match builder.build() {
        Ok(el) => el,
        Err(e) => {
            eprintln!("イベントループを作れない: {e}");
            std::process::exit(1);
        }
    };
    // IPC の待ち受けは専用スレッドで行い、ユーザーイベントでメインスレッドへ通知する
    if let Role::First(listener) = role {
        let proxy = event_loop.create_proxy();
        let on_message = Box::new(move |bytes: Vec<u8>| {
            let _ = proxy.send_event(UserEvent::External(
                instance::decode_message(&bytes).map(Box::new),
            ));
        });
        if let Err(e) = listener.listen(on_message) {
            eprintln!("二重起動の受け渡しの待ち受けを始められない: {e}");
            // IPC が届かないプロセスは常駐させない(タスクトレイも `-NOWIN` も無効化)
            tray_usable = false;
        }
    }
    // `-NOWIN` は、タスクトレイを使える起動でだけ働く。使えない起動では無視して、ふつうにウィンドウを出す
    if args.no_window && tray_usable {
        // ウィンドウを出さないので、最初のウィンドウに渡す指定(ファイル・Grep・位置と大きさ・スクロールの位置・タイプ)は使わない
        args.drop_window_options();
    }
    let mut hub = Hub::new(event_loop.create_proxy(), args, place, tray_usable);
    if let Err(e) = event_loop.run_app(&mut hub) {
        eprintln!("イベントループが異常終了した: {e}");
        // 通知領域のアイコンを消してから終わる
        drop(hub);
        std::process::exit(1);
    }
    if hub.failed() {
        drop(hub);
        std::process::exit(1);
    }
}
