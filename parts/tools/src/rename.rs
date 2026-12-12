use std::collections::HashSet;
use std::path::Path;

pub struct Plan {
    pub new_name: String,
    pub problem: Option<String>,
}

/// One file or folder to rename, as the pane lists it.
pub struct Item {
    pub name: String,
    pub is_dir: bool,
}

// Case-insensitive replace of every `find` in `s`, char by char so no byte offsets are shared between cases.
fn replace_ci(s: &str, find: &str, with: &str) -> String {
    let eq = |a: char, b: char| a == b || a.to_lowercase().eq(b.to_lowercase());
    let f: Vec<char> = find.chars().collect();
    let c: Vec<(usize, char)> = s.char_indices().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < c.len() {
        if !f.is_empty() && i + f.len() <= c.len() && f.iter().enumerate().all(|(k, &x)| eq(c[i + k].1, x)) {
            out.push_str(with);
            i += f.len();
        } else {
            out.push(c[i].1);
            i += 1;
        }
    }
    out
}

/// New names for `items` (all in `dir`), same order. Pattern fields as the dialog's: name `[N] [C]`, extension `[E]`;
/// then find -> replace (case-insensitive) on the whole name. `digits` 0 = just enough for the last number.
#[allow(clippy::too_many_arguments)]
pub fn plan(dir: &Path, items: &[Item], pattern: &str, ext_pattern: &str, find: &str, replace: &str,
            counter_start: u32, counter_step: u32, counter_digits: u32) -> Vec<Plan> {
    let last = counter_start as u64 + (items.len().max(1) as u64 - 1) * counter_step as u64;
    let digits = if counter_digits == 0 { last.to_string().len() } else { counter_digits as usize };
    let key = |n: &str| n.to_lowercase();
    let ours: HashSet<String> = items.iter().map(|i| key(&i.name)).collect();
    let mut taken = HashSet::new();
    let mut counter = counter_start as u64;
    items.iter().map(|it| {
        let (n, x) = if it.is_dir { (it.name.as_str(), "") } else {
            match it.name.rfind('.') { Some(i) => (&it.name[..i], &it.name[i + 1..]), _ => (it.name.as_str(), "") }
        };
        let c = format!("{counter:0digits$}");
        counter += counter_step as u64;
        let fill = |p: &str| replace_ci(&replace_ci(&replace_ci(p, "[N]", n), "[E]", x), "[C]", &c);
        let ext = fill(ext_pattern).trim().to_string();
        let mut name = fill(pattern);
        if !ext.is_empty() { name = format!("{name}.{ext}"); }
        if !find.is_empty() { name = replace_ci(&name, find, replace); }
        let name = name.trim().to_string();

        let problem = if name.is_empty() { Some("a name would be empty".to_string()) }
            else if crate::names::invalid_char(&name).is_some() { Some(format!("\u{201c}{name}\u{201d} has characters Windows doesn't allow")) }
            else if !taken.insert(key(&name)) { Some(format!("two files would be named \u{201c}{name}\u{201d}")) }
            // taken by something that is not part of this rename (those move out of the way first)
            else if !ours.contains(&key(&name)) && dir.join(&name).symlink_metadata().is_ok() { Some(format!("\u{201c}{name}\u{201d} already exists")) }
            else { None };
        Plan { new_name: name, problem }
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;

    fn items(v: &[(&str, bool)]) -> Vec<Item> { v.iter().map(|&(n, d)| Item { name: n.into(), is_dir: d }).collect() }

    #[test]
    fn patterns_and_problems() {
        let d = TestDir::new("rename");
        std::fs::write(d.path().join("taken.txt"), "").unwrap();
        let it = items(&[("a.JPG", false), ("b.jpg", false), ("dir.x", true)]);
        let p = plan(d.path(), &it, "Trip [C]", "[E]", "", "", 8, 1, 0);
        assert_eq!(p[0].new_name, "Trip 08.JPG");
        assert_eq!(p[1].new_name, "Trip 09.jpg");
        assert_eq!(p[2].new_name, "Trip 10"); // a folder has no extension
        assert!(p.iter().all(|x| x.problem.is_none()));
        // find and replace, case-insensitive, step 5, fixed digits
        let p = plan(d.path(), &it, "[N]_X", "[E]", "x", "y", 1, 5, 0);
        assert_eq!(p[0].new_name, "a_y.JPG");
        let p = plan(d.path(), &it, "[C]", "jpg", "", "", 1, 5, 3);
        assert_eq!(p[1].new_name, "006.jpg");
        // collisions
        let p = plan(d.path(), &it, "same", "txt", "", "", 1, 1, 0);
        assert!(p[0].problem.is_none() && p[1].problem.as_deref().unwrap().contains("two files"));
        let p = plan(d.path(), &items(&[("q.txt", false)]), "taken", "txt", "", "", 1, 1, 0);
        assert!(p[0].problem.as_deref().unwrap().contains("already exists"));
        // swapping names inside the selection is fine; invalid and empty are not
        let sw = items(&[("a.txt", false), ("b.txt", false)]);
        assert!(plan(d.path(), &sw, "[N]", "[E]", "a", "x", 1, 1, 0).iter().all(|x| x.problem.is_none()));
        assert!(plan(d.path(), &sw, "a?", "", "", "", 1, 1, 0)[0].problem.as_deref().unwrap().contains("characters"));
        assert!(plan(d.path(), &sw, "", "", "", "", 1, 1, 0)[0].problem.as_deref().unwrap().contains("empty"));
    }
}
