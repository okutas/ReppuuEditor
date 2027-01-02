//! 組み込みのタイプとキーワードのセット

use crate::typedef::{
    BlockComment, ColorSwitches, Field, LineComment, Setting, StringEscape, TypeDef,
};
use crate::words::{self, KeywordSet};
use crate::{CSV_ID, DEFAULT_ID, GREP_ID};

/// 組み込みキーワードセット(タイプ定義から名前で参照される)
pub(crate) fn builtin_sets() -> Vec<KeywordSet> {
    let set = KeywordSet::from_text;
    vec![
        set("C/C++", false, words::C_CPP),
        set("HTML", true, words::HTML),
        set("PL/SQL", true, words::PLSQL),
        set("COBOL", true, words::COBOL),
        set("Java", false, words::JAVA),
        set("AWK", false, words::AWK),
        set("Batch", true, words::BATCH),
        set("Pascal", true, words::PASCAL),
        set("Perl", false, words::PERL),
        set("Visual Basic", true, words::VISUAL_BASIC),
    ]
}

fn line(start: &str, column: u32) -> LineComment {
    LineComment {
        start: start.to_string(),
        column,
    }
}

fn block(start: &str, end: &str) -> BlockComment {
    BlockComment {
        start: start.to_string(),
        end: end.to_string(),
    }
}

fn base(id: &str, name: &str, name_en: Option<&str>, ext: &str) -> TypeDef {
    let mut t = TypeDef::blank(id, name);
    t.name_en = name_en.map(str::to_string);
    t.extensions = ext.to_string();
    t.builtin = true;
    t
}

/// 文字列と数値の色分けを無効化し、文章向け(URL のみ)にする
fn prose(mut t: TypeDef) -> TypeDef {
    t.colors.single_quote = false;
    t.colors.double_quote = false;
    t.colors.number = false;
    t
}

/// 組み込みタイプ(先頭は「基本」、以降は判定順)
pub(crate) fn builtin_types() -> Vec<TypeDef> {
    let kw = |t: &mut TypeDef, name: &str| t.keywords = vec![name.to_string()];

    let default = prose(base(DEFAULT_ID, "基本", Some("Default"), ""));
    let text = prose(base("text", "テキスト", Some("Text"), "txt,log,1st,err,ps"));

    let mut cpp = base(
        "cpp",
        "C/C++",
        None,
        "c,cpp,cxx,cc,cp,c++,h,hpp,hxx,hh,hp,h++,rc,hm",
    );
    cpp.line_comments[0] = line("//", 0);
    cpp.block_comments[0] = Some(block("/*", "*/"));
    kw(&mut cpp, "C/C++");
    cpp.outline = "cpp".into();

    let mut html = base("html", "HTML", None, "html,htm,shtml,plg");
    html.block_comments[0] = Some(block("<!--", "-->"));
    html.string_escape = StringEscape::Html;
    html.string_single_line = false;
    kw(&mut html, "HTML");
    html.outline = "html".into();

    let mut plsql = base("plsql", "PL/SQL", None, "sql,plsql");
    plsql.line_comments[0] = line("--", 0);
    plsql.block_comments[0] = Some(block("/*", "*/"));
    plsql.string_escape = StringEscape::Plsql;
    kw(&mut plsql, "PL/SQL");
    plsql.outline = "plsql".into();

    let mut cobol = base("cobol", "COBOL", None, "cbl,cpy,pco,cob");
    cobol.line_comments[0] = line("*", 7);
    cobol.line_comments[1] = line("*>", 0);
    cobol.string_escape = StringEscape::Plsql;
    kw(&mut cobol, "COBOL");
    cobol.outline = "cobol".into();

    let mut java = base("java", "Java", None, "java,jav");
    java.line_comments[0] = line("//", 0);
    java.block_comments[0] = Some(block("/*", "*/"));
    kw(&mut java, "Java");
    java.outline = "java".into();

    let mut asm = base("asm", "アセンブラ", Some("Assembler"), "asm");
    asm.line_comments[0] = line(";", 0);
    asm.outline = "asm".into();

    let mut awk = base("awk", "AWK", None, "awk");
    awk.line_comments[0] = line("#", 0);
    kw(&mut awk, "AWK");

    let mut batch = base(
        "batch",
        "MS-DOSバッチファイル",
        Some("MS-DOS Batch File"),
        "bat,cmd",
    );
    batch.line_comments[0] = line("REM ", 0);
    batch.line_comments[1] = line("::", 0);
    batch.colors.single_quote = false;
    batch.colors.double_quote = false;
    kw(&mut batch, "Batch");

    let mut pascal = base("pascal", "Pascal", None, "dpr,pas");
    pascal.line_comments[0] = line("//", 0);
    pascal.block_comments[0] = Some(block("{", "}"));
    pascal.block_comments[1] = Some(block("(*", "*)"));
    pascal.string_escape = StringEscape::Plsql;
    kw(&mut pascal, "Pascal");

    let mut tex = base(
        "tex",
        "TeX",
        None,
        "tex,ltx,sty,bib,log,blg,aux,bbl,toc,lof,lot,idx,ind,glo",
    );
    tex.line_comments[0] = line("%", 0);
    tex.colors.single_quote = false;
    tex.colors.double_quote = false;
    tex.outline = "tex".into();

    let mut perl = base("perl", "Perl", None, "cgi,pl,pm");
    perl.line_comments[0] = line("#", 0);
    kw(&mut perl, "Perl");
    perl.outline = "perl".into();
    // ヒアドキュメントの書式は `<<` 形式(色分けの有効・無効は既定のオフのまま)
    perl.set_field(
        Field::Heredoc,
        Some(Setting::Text(crate::typedef::HEREDOC_SHELL.to_string())),
    );

    let mut vb = base("vb", "Visual Basic", None, "bas,frm,cls,ctl,pag,dob,dsr,vb");
    vb.line_comments[0] = line("'", 0);
    vb.line_comments[1] = line("REM ", 0);
    vb.string_escape = StringEscape::Plsql;
    vb.colors.single_quote = false;
    kw(&mut vb, "Visual Basic");
    vb.outline = "vb".into();

    let rtf = prose(base("rtf", "リッチテキスト", Some("Rich Text"), "rtf"));

    let mut ini = base(
        "ini",
        "設定ファイル",
        Some("Ini File"),
        "ini,inf,cnf,kwd,col",
    );
    ini.line_comments[0] = line(";", 0);
    ini.colors.single_quote = false;
    ini.colors.double_quote = false;

    // 列ごとの色分けのみを使用し、コメント・文字列・数値・URL・キーワードの色分けは無効にする
    let mut csv = base(CSV_ID, "CSV/TSV", Some("CSV/TSV"), "csv,tsv,tab");
    csv.colors = ColorSwitches {
        comment: false,
        single_quote: false,
        double_quote: false,
        number: false,
        url: false,
        keywords: false,
        regex: false,
        if0: false,
        heredoc: false,
    };
    csv.set_field(Field::CsvColumnColors, Some(Setting::Bool(true)));

    let mut grep = prose(base(GREP_ID, "Grep", None, crate::OUTPUT_TOKEN));
    grep.regex_keywords = vec![
        // 「パス(行,桁)」・ファイル単位表示の「・(行,桁)」・直後に「:」が続く「パス(行)」。見出しの「□」行は除く
        r"regex1 /^(?:(?:[^■◎・□\s][^\r\n]*?|・)\(\d+,\d+\)|[^■◎・□\s][^\r\n]*?\(\d+\)(?=\s*:))/k"
            .to_string(),
        // 文字コードの名前(「[UTF-8 BOM付]」のような、空白や日本語を含む名前も)
        r"regex2 /(?<=  )\[[^\[\]\r\n]+\](?=:|\s*$)/k".to_string(),
        r"regex3 /^[■◎][^\r\n]*/k".to_string(),
    ];

    vec![
        default, text, cpp, html, plsql, cobol, java, asm, awk, batch, pascal, tex, perl, vb, rtf,
        ini, csv, grep,
    ]
}
