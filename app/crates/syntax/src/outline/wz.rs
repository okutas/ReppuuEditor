//! 行頭の `.` の個数を階層深さとする見出し(`.見出し`、`..見出し` …)

use super::util::{INDENT_CHARS, LevelPath};
use super::{Method, Sink};

#[derive(Default)]
pub(super) struct Wz {
    path: LevelPath,
}

impl Method for Wz {
    fn piece(&mut self, line: usize, head: bool, raw: &str, _masked: &[u8], sink: &mut Sink) {
        if !head {
            return;
        }
        let dots = raw.bytes().take_while(|&b| b == b'.').count();
        if dots == 0 {
            return;
        }
        let rest = raw[dots..].trim_start_matches(INDENT_CHARS);
        if rest.trim().is_empty() {
            return;
        }
        let depth = self.path.place(dots);
        sink.push(line, depth, rest);
    }
}
