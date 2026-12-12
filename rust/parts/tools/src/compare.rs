use std::collections::HashMap;
use std::time::SystemTime;

pub struct Side {
    pub name: String,
    pub size: u64,
    pub modified: SystemTime,
    pub is_dir: bool,
}

// Seconds a - b, signed.
fn secs(a: SystemTime, b: SystemTime) -> f64 {
    match a.duration_since(b) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    }
}

fn index(v: &[Side]) -> HashMap<String, &Side> {
    v.iter().map(|s| (s.name.to_lowercase(), s)).collect()
}

fn differs(a: &Side, other: &HashMap<String, &Side>) -> bool {
    let Some(b) = other.get(&a.name.to_lowercase()) else { return true };
    if a.is_dir != b.is_dir { return true; }
    if a.is_dir { return false; } // folders by name only
    let s = secs(a.modified, b.modified);
    s > 2.0 || (s.abs() <= 2.0 && a.size != b.size) // 2 s: FAT and some shares round times
}

/// Indexes to select on each side: missing on the other side, newer, or same date but another size.
pub fn compare(left: &[Side], right: &[Side]) -> (Vec<usize>, Vec<usize>) {
    let (l, r) = (index(left), index(right));
    let pick = |v: &[Side], other: &HashMap<String, &Side>| (0..v.len()).filter(|&i| differs(&v[i], other)).collect();
    (pick(left, &r), pick(right, &l))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn side(name: &str, size: u64, t: u64, is_dir: bool) -> Side {
        Side { name: name.into(), size, modified: SystemTime::UNIX_EPOCH + Duration::from_secs(t), is_dir }
    }

    #[test]
    fn differences() {
        let left = vec![side("a", 1, 1000, false), side("B", 1, 1000, false), side("c", 5, 1000, false), side("d", 1, 1000, true), side("e", 1, 1000, false)];
        let right = vec![side("a", 1, 1000, false), side("b", 1, 900, false), side("c", 6, 1001, false), side("d", 9, 5, true), side("f", 1, 1, false)];
        let (l, r) = compare(&left, &right);
        // left: B newer, c same date other size, e missing; right: c, f missing
        assert_eq!(l, vec![1, 2, 4]);
        assert_eq!(r, vec![2, 4]);
    }
}
