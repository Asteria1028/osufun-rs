//! ManiaModMirror 与 ManiaModRandom 改变谱面的列号，录像里的实际按键不用翻转。
//! 只在加载时计算一次原列到最终列的对应关系。未记录随机种子时禁用参考布局。
use crate::replay::{MAX_COLUMNS, Replay};

pub(in crate::preview::recording::lanes) fn order(
    count: usize,
    replay: &Replay,
) -> Option<[usize; MAX_COLUMNS]> {
    if !(1..=MAX_COLUMNS).contains(&count) {
        return None;
    }
    let mut columns = std::array::from_fn(|i| i);
    let mut mirrored = false;
    let mut shuffled = false;
    for m in &replay.mods {
        match m["acronym"].as_str()? {
            "MR" if !mirrored => {
                mirrored = true;
                for col in &mut columns[..count] {
                    *col = count - 1 - *col;
                }
            }
            "RD" if !shuffled && replay.is_lazer => {
                let seed = m["settings"]["seed"].as_f64()?;
                if seed.fract() != 0. || seed < i32::MIN as f64 || seed > i32::MAX as f64 {
                    return None;
                }
                shuffled = true;
                let perm = random_order(seed as i32, count);
                for col in &mut columns[..count] {
                    *col = perm[*col].1;
                }
            }
            "MR" | "RD" => return None,
            _ => {}
        }
    }
    Some(columns)
}

/// 对照 .NET 的有种子 System.Random。这里只需最初的 1–20 个值，
/// 每一列取一个排序键，遇到相等的键时保持原序。不是 Fisher–Yates 洗牌。
fn random_order(seed: i32, count: usize) -> [(i32, usize); MAX_COLUMNS] {
    fn sub(a: i32, b: i32) -> i32 {
        let d = a.wrapping_sub(b);
        if d < 0 { d + i32::MAX } else { d }
    }
    let mut table = [0i32; 55];
    let mut current = 161_803_398 - seed.checked_abs().unwrap_or(i32::MAX);
    table[54] = current;
    let mut next = 1;
    for i in 1..55 {
        let index = (i * 21) % 55 - 1;
        table[index] = next;
        (current, next) = (next, sub(current, next));
    }
    for _ in 0..4 {
        for i in 0..55 {
            table[i] = sub(table[i], table[(i + 31) % 55]);
        }
    }
    // 第一个迭代器从第 0 项开始，第二个从第 21 项开始。20 键内均不会回绕。
    let mut keys = std::array::from_fn(|i| {
        let v = sub(table[i], table[i + 21]);
        (v.min(i32::MAX - 1), i)
    });
    keys[..count].sort_unstable();
    keys
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn mirror_and_seeded_random_follow_ruleset_order() {
        let mut r = Replay::test_mania_frames(&[(0., 0.), (2000., 0.)]);
        let mirror = json!({"acronym":"MR"});
        let random = json!({"acronym":"RD","settings":{"seed":42}});
        r.mods = vec![random.clone()];
        // 用本机 osu!lazer 2026.1223.1 的可玩谱面核对过以下列映射。
        assert_eq!(&order(4, &r).unwrap()[..4], &[2, 1, 3, 0]);
        assert_eq!(
            &order(18, &r).unwrap()[..18],
            &[17, 2, 1, 4, 8, 10, 11, 15, 5, 13, 14, 12, 7, 16, 3, 0, 6, 9]
        );
        r.mods.push(mirror.clone());
        assert_eq!(&order(4, &r).unwrap()[..4], &[1, 2, 0, 3]);
        r.mods.reverse();
        assert_eq!(&order(4, &r).unwrap()[..4], &[0, 3, 1, 2]);
        r.mods = vec![mirror.clone(), mirror];
        assert!(order(4, &r).is_none());
        r.mods = vec![random.clone(), random];
        assert!(order(4, &r).is_none());
        for invalid in [json!(null), json!(0.5), json!(2147483648i64)] {
            r.mods = vec![json!({"acronym":"RD","settings":{"seed":invalid}})];
            assert!(order(4, &r).is_none());
        }
        assert!(order(0, &r).is_none());
        assert!(order(MAX_COLUMNS + 1, &r).is_none());
    }

    #[test]
    fn seeded_order_is_a_permutation_for_every_supported_size() {
        for n in 1..=MAX_COLUMNS {
            for seed in [i32::MIN, -103, 0, 1, 42, 2026, i32::MAX] {
                let mut seen = 0;
                for &(_, column) in &random_order(seed, n)[..n] {
                    assert!(column < n);
                    seen |= 1 << column;
                }
                assert_eq!(seen, (1 << n) - 1);
            }
        }
        let check = |seed| random_order(seed, 8).map(|(_, c)| c);
        assert_eq!(&check(-103)[..8], &[1, 6, 7, 0, 3, 5, 4, 2]);
        assert_eq!(&check(0)[..8], &[4, 7, 3, 5, 0, 2, 1, 6]);
        assert_eq!(check(i32::MIN), check(i32::MAX));
    }
}
