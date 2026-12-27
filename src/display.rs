//! 界面和导出图共用的数字与时间格式。这里不读取 GPUI 状态，后台线程也可直接使用。

pub(crate) fn grouped(n: u64) -> String {
    let digits = n.to_string();
    if n < 1000 {
        return digits;
    }
    let mut out = String::with_capacity(digits.len() + (digits.len() - 1) / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub(crate) fn timer(seconds: u32) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// 先对总毫秒数取整，再拆分时间，避免秒和毫秒在进位时错位。
pub(crate) fn timestamp(ms: f32) -> String {
    let ticks = ms.round() as u32;
    format!(
        "{}:{:02}.{:03}",
        ticks / 60_000,
        ticks / 1000 % 60,
        ticks % 1000
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn score_and_time_boundaries() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1000), "1,000");
        assert_eq!(grouped(u64::MAX), "18,446,744,073,709,551,615");
        assert_eq!(timer(3605), "60:05");
        assert_eq!(timestamp(59_999.4), "0:59.999");
        assert_eq!(timestamp(59_999.6), "1:00.000");
        assert_eq!(timestamp(3_605_002.), "60:05.002");
    }
}
