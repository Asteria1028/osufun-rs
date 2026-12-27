//! mania 的事件引用原谱物件序号、实际列和长按部位。
use super::{BODY, Builder, Change, MISS, Timeline};
use crate::preview::recording::lanes::scoring::official::{self, Step};
use std::{io::Write, path::Path, sync::atomic::AtomicBool};

impl Step for Change {
    fn write(&self, out: &mut impl Write) -> std::io::Result<()> {
        out.write_all(&self.object.to_le_bytes())?;
        out.write_all(&[self.column, self.part, self.grade])
    }
    fn at(&self) -> f32 {
        self.at
    }
    fn next_combo(&self, combo: u32) -> u32 {
        if self.part == BODY || self.grade == MISS {
            0
        } else {
            combo + 1
        }
    }
}

pub(super) fn calculate(
    builder: &Builder<'_>,
    raw: &[u8],
    exe: &Path,
    cancel: &AtomicBool,
) -> anyhow::Result<(Timeline, String)> {
    official::run(
        builder.replay,
        builder.objects,
        &builder.changes,
        raw,
        exe,
        cancel,
    )
}
