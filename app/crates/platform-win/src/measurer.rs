//! `TextMeasurer` の実装: フォントのメトリクス、文字列の幅、あいまい幅の判定

use std::cell::RefCell;

use reppuu_platform::{FontMetrics, FontSpec, PlatformError, Result, TextMeasurer};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_METRICS, IDWriteFactory, IDWriteTextFormat,
};

use crate::font::{FontSource, win_err};
use crate::line::LAYOUT_MAX_SIZE;

/// あいまい幅の判定に使うフォントの大きさ(px)。表示スケールに関係なく固定にして、
/// DPI の違う画面へ移しても桁数が変わらないようにする
const PROBE_SIZE: f32 = 100.0;
/// 半角1桁の幅の何倍以上なら 2桁にするか
const WIDE_RATIO: f32 = 1.5;

/// あいまい幅の判定用に作ったフォント(フォントを決めたときに一度だけ作る)
struct Probe {
    spec: FontSpec,
    format: IDWriteTextFormat,
    /// PROBE_SIZE での半角1桁の幅
    cell_width: f32,
}

pub struct DwriteMeasurer {
    factory: IDWriteFactory,
    probe: RefCell<Option<Probe>>,
}

impl DwriteMeasurer {
    pub fn new() -> Result<Self> {
        Ok(Self {
            factory: crate::create_factory().map_err(PlatformError)?,
            probe: RefCell::new(None),
        })
    }

    /// 文字列を format で1行にレイアウトしたときの幅(フォールバックのフォントを含む)
    fn layout_width(
        &self,
        format: &IDWriteTextFormat,
        text: &str,
    ) -> std::result::Result<f32, String> {
        let utf16: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: utf16 は呼び出しの間だけ有効な文字列。factory と format は有効
        let layout = unsafe {
            self.factory
                .CreateTextLayout(&utf16, format, LAYOUT_MAX_SIZE, LAYOUT_MAX_SIZE)
        }
        .map_err(win_err("CreateTextLayout"))?;
        let mut m = DWRITE_TEXT_METRICS::default();
        // SAFETY: layout は作成したばかりの有効なレイアウト。m は呼び出しの間だけ有効な書き込み先
        unsafe { layout.GetMetrics(&raw mut m) }.map_err(win_err("GetMetrics"))?;
        Ok(m.width)
    }

    fn ensure_probe(&self, font: &FontSpec) -> std::result::Result<(), String> {
        let mut probe = self.probe.borrow_mut();
        if probe.as_ref().is_some_and(|p| &p.spec == font) {
            return Ok(());
        }
        let source = FontSource::find(&self.factory, &font.families)?;
        let (format, cell_width) = source.build_exact(PROBE_SIZE)?;
        *probe = Some(Probe {
            spec: font.clone(),
            format,
            cell_width,
        });
        Ok(())
    }
}

impl TextMeasurer for DwriteMeasurer {
    fn metrics(&self, font: &FontSpec, scale: f64) -> Result<FontMetrics> {
        let source = FontSource::find(&self.factory, &font.families).map_err(PlatformError)?;
        let set = source.build(font.size_pt, scale).map_err(PlatformError)?;
        Ok(set.metrics)
    }

    fn measure(&self, font: &FontSpec, scale: f64, text: &str) -> Result<f32> {
        let source = FontSource::find(&self.factory, &font.families).map_err(PlatformError)?;
        let set = source.build(font.size_pt, scale).map_err(PlatformError)?;
        self.layout_width(&set.format, text).map_err(PlatformError)
    }

    fn is_ambiguous_wide(&self, font: &FontSpec, c: char) -> bool {
        if self.ensure_probe(font).is_err() {
            return false;
        }
        let probe = self.probe.borrow();
        let Some(probe) = probe.as_ref() else {
            return false;
        };
        let mut buf = [0u8; 4];
        match self.layout_width(&probe.format, c.encode_utf8(&mut buf)) {
            Ok(width) => width >= probe.cell_width * WIDE_RATIO,
            Err(_) => false,
        }
    }
}

#[cfg(test)]
#[path = "../../../test/platform-win/unit/measurer/tests.rs"]
mod tests;
