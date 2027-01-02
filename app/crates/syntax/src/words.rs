//! キーワードのセット。組み込みの語は、各言語の仕様の予約語から書いた

use crate::WORD_LEN_MAX;

/// キーワードのセット 1 つ
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeywordSet {
    pub name: String,
    /// 半角英字の大小を区別しない(語は小文字にして持つ)
    pub ignore_case: bool,
    pub words: Vec<String>,
}

impl KeywordSet {
    /// 空白区切りの単語から生成する。重複は除き、上限超えの単語は捨てる。大小区別なしなら小文字化する
    pub fn from_text(name: &str, ignore_case: bool, text: &str) -> KeywordSet {
        let mut words: Vec<String> = text
            .split_whitespace()
            .filter(|w| w.chars().count() <= WORD_LEN_MAX)
            .map(|w| {
                if ignore_case {
                    w.to_ascii_lowercase()
                } else {
                    w.to_string()
                }
            })
            .collect();
        words.sort();
        words.dedup();
        KeywordSet {
            name: name.to_string(),
            ignore_case,
            words,
        }
    }
}

pub(crate) const C_CPP: &str = "alignas alignof and and_eq asm auto bitand bitor bool break case catch char char8_t char16_t \
char32_t class compl concept const consteval constexpr constinit const_cast continue co_await co_return \
co_yield decltype default delete do double dynamic_cast else enum explicit export extern false final float \
for friend goto if import inline int long module mutable namespace new noexcept not not_eq nullptr operator \
or or_eq override private protected public register reinterpret_cast requires restrict return short signed \
sizeof static static_assert static_cast struct switch template this thread_local throw true try typedef \
typeid typename typeof union unsigned using virtual void volatile wchar_t while xor xor_eq \
_Alignas _Alignof _Atomic _Bool _Complex _Generic _Imaginary _Noreturn _Static_assert _Thread_local \
#define #elif #elifdef #else #elifndef #embed #endif #error #if #ifdef #ifndef #include #line #pragma #undef #warning";

pub(crate) const HTML: &str = "abbr address area article aside audio base bdi bdo blockquote body br button canvas caption \
cite code col colgroup data datalist dd del details dfn dialog div dl dt em embed fieldset figcaption figure \
footer form h1 h2 h3 h4 h5 h6 head header hgroup hr html iframe img input ins kbd label legend li link main \
map mark menu meta meter nav noscript object ol optgroup option output param picture pre progress rp rt ruby \
samp script search section select slot small source span strong style sub summary sup table tbody td template \
textarea tfoot th thead time title tr track ul var video wbr \
acronym applet basefont big center dir font frame frameset noframes strike tt marquee nobr \
accept action align alt async autocomplete autofocus background bgcolor border charset checked class color \
cols colspan content contenteditable controls coords datetime default defer disabled download draggable \
enctype headers height hidden href hreflang integrity lang list loop max maxlength media method min multiple \
muted name novalidate onchange onclick onload onsubmit open pattern placeholder poster preload readonly rel \
required rows rowspan sandbox scope selected shape size sizes span spellcheck src srcset start step \
tabindex target translate type usemap value width wrap";

pub(crate) const PLSQL: &str = "abort accept all alter and any array arraylen as asc assert assign at authorization begin \
between binary_integer body boolean bulk by case char char_base check close cluster clusters colauth collect \
columns commit compress connect constant crash create current cursor database data_base date debugoff \
debugon decimal declare default definition delay delete delta desc digits dispose distinct do drop else elsif \
end entry exception exclusive exists exit extend false fetch float for form from function generic goto grant \
group having identified if in index indexes insert integer intersect interface into is level like limited \
lock loop minus mode natural new nocompress not nowait null number number_base of on open option or order \
others out overlaps package partition pls_integer positive pragma prior private procedure public raise range \
real record release remr rename resource return reverse revoke rollback rowid rownum rowtype run savepoint \
schema select separate set share size smallint space sql sqlcode sqlerrm start statement stddev subtype sum \
tabauth table task terminate then to trigger true type union unique update use values varchar varchar2 \
variance varray view views when where while with work xor";

/// ハイフンを含む語(`END-IF` など)を含むセットを使うタイプでは、`-` が単語構成文字になる(`MAIN-SECTION` は 1 語)。
/// 規格の予約語のほか、広く使われる `COMP-3` などの記憶域指定も収録している
pub(crate) const COBOL: &str = "accept access add address advancing after all alphabet alphabetic alphanumeric also alter \
alternate and any are area areas ascending assign at author before binary blank block bottom by call cancel \
cd cf ch character characters class close cobol code collating column comma common communication comp \
computational compute configuration contains content continue control converting copy corr corresponding \
count currency data date day debugging declaratives delete delimited delimiter depending descending \
destination detail disable display divide division down duplicates dynamic egi else emi enable end enter \
environment eop equal error esi evaluate every exception exit extend external false fd file filler final \
first footing for from function generate giving global go goback greater group heading initial \
identification if in index indexed indicate initialize initiate input inspect installation into invalid is \
just justified key label last leading left length less limit limits linage line lines linkage lock memory \
merge message mode modules move multiple multiply native negative next no not number numeric occurs of off \
omitted on open optional or order organization other output overflow padding page perform pf ph pic picture \
plus pointer position positive printing procedure procedures proceed program purge queue quote quotes \
random rd read receive record records redefines reel reference references relative release remainder \
removal renames replace replacing report reporting reports rerun reserve reset return returning reversed \
rewind rewrite rf rh right rounded run same sd search section security segment select send sentence \
separate sequence sequential set sign size sort source space spaces standard start status stop string \
subtract sum suppress symbolic sync synchronized table tallying tape terminal terminate test text than then \
through thru time times to top trailing true type unit unstring until up upon usage use using value values \
varying when with words write zero zeroes zeros \
argument-number argument-value background-color binary-char binary-double binary-long binary-short \
class-id code-set comp-1 comp-2 comp-3 comp-4 comp-5 comp-x computational-1 computational-2 \
computational-3 computational-4 computational-5 date-compiled date-written day-of-week debug-contents \
debug-item debug-line debug-name debug-sub-1 debug-sub-2 debug-sub-3 decimal-point end-accept end-add \
end-call end-compute end-delete end-display end-divide end-evaluate end-if end-multiply end-of-page \
end-perform end-read end-receive end-return end-rewrite end-search end-start end-string end-subtract \
end-unstring end-write environment-name environment-value file-control file-id file-limit file-limits \
float-extended float-long float-short foreground-color function-id function-pointer high-value \
high-values i-o i-o-control input-output linage-counter line-counter local-storage low-value \
low-values method-id object-computer packed-decimal page-counter procedure-pointer program-id \
program-pointer return-code sort-merge sort-return source-computer special-names working-storage";

pub(crate) const JAVA: &str = "abstract assert boolean break byte case catch char class const continue default do double else \
enum extends final finally float for goto if implements import instanceof int interface long native new null \
package permits private protected public record return sealed short static strictfp super switch \
synchronized this throw throws transient true false try var void volatile while yield \
@Override @Deprecated @SuppressWarnings @FunctionalInterface @SafeVarargs @Retention @Target @Documented \
@Inherited @Repeatable";

pub(crate) const AWK: &str = "BEGIN END BEGINFILE ENDFILE function func if else while for do break continue next nextfile exit \
return delete in getline print printf system close fflush length substr index split sub gsub match sprintf \
sin cos atan2 exp log sqrt int rand srand tolower toupper gensub strftime systime mktime and or xor compl \
lshift rshift strtonum asort asorti patsplit typeof isarray switch case default NF NR FNR FS OFS ORS RS \
FILENAME SUBSEP RSTART RLENGTH CONVFMT OFMT ENVIRON ARGC ARGV RT IGNORECASE ERRNO FPAT FIELDWIDTHS BINMODE \
LINT PROCINFO TEXTDOMAIN PREC ROUNDMODE";

pub(crate) const BATCH: &str = "aux assoc attrib break call cd chcp chdir choice cls color con copy date defined del dir do \
echo else endlocal equ erase errorlevel exist exit find findstr for ftype geq goto gtr if in leq lss md \
mkdir mklink more move neq not nul off on path pause popd prn prompt pushd rd rem ren rename rmdir robocopy \
set setlocal shift sort start taskkill tasklist time timeout title type ver verify vol where xcopy";

pub(crate) const PASCAL: &str = "abstract and array as asm begin case cdecl class const constructor destructor div do downto \
else end except exports external false file finalization finally for forward function goto if implementation \
in inherited initialization inline interface is label library message mod nil not object of on or out \
overload override packed private procedure program property protected public published raise read \
record register reintroduce repeat resourcestring safecall set shl shr stdcall stored string then \
threadvar to true try type unit until uses var virtual while with write xor \
boolean byte cardinal char double extended integer longint pchar real single word";

pub(crate) const PERL: &str = "__DATA__ __END__ __FILE__ __LINE__ __PACKAGE__ BEGIN END abs accept alarm and atan2 bind \
binmode bless caller chdir chmod chomp chop chown chr chroot close closedir cmp connect continue cos \
crypt defined delete die do dump each else elsif eof eq eval exec exists exit exp fcntl fileno flock \
for foreach fork format ge getc glob gmtime goto grep gt hex if index int ioctl join keys kill last lc \
lcfirst le length link listen local localtime log lstat lt map mkdir my ne next no not oct open opendir \
or ord our pack package pipe pop pos print printf push quotemeta rand read readdir readline readlink \
redo ref rename require reset return reverse rewinddir rindex rmdir say scalar seek select shift sin \
sleep sort splice split sprintf sqrt srand stat state study sub substr symlink syscall sysopen sysread \
system syswrite tell telldir tie time times tr truncate uc ucfirst umask undef unless unlink unpack \
unshift untie until use utime values vec wait waitpid wantarray warn while write xor";

pub(crate) const VISUAL_BASIC: &str = "addhandler addressof alias and andalso as async await boolean byref byte byval call case catch \
cbool cbyte cchar cdate cdbl cdec char cint class clng cobj const continue csbyte cshort csng cstr ctype \
cuint culng cushort date decimal declare default delegate dim directcast do double each else elseif end \
endif enum erase error event exit false finally for friend function get gettype getxmlnamespace global \
gosub goto handles if implements imports in inherits input integer interface is isnot iterator let lib \
like long loop me mod module mustinherit mustoverride mybase myclass namespace narrowing new next not \
nothing notinheritable notoverridable object of on operator option optional or orelse out overloads \
overridable overrides paramarray partial preserve private property protected public raiseevent readonly \
redim rem removehandler resume return sbyte select set shadows shared short single static step stop \
string structure sub synclock then throw to true try trycast typeof uinteger ulong until ushort using \
variant wend when while widening with withevents writeonly xor yield";
