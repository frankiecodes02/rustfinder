//! Ranking. Every word of the query must appear in the file name or in one of
//! its folders, and at least one word must be in the file name. A query that
//! starts with a slash finds folders in the same way.

use std::{cmp::Reverse, collections::BinaryHeap, ops::Range};

use memchr::memmem::Finder;
use rayon::prelude::*;

use crate::index::{Index, NO_PARENT};

const CHUNK: usize = 1 << 15;

/// The best few programs are moved up by this much, which puts them above most
/// other files. Only a few, so that other files stay on the first screen.
const PROMOTED: usize = 5;
const PROMOTION: i32 = 215;

#[derive(Debug, Clone)]
pub struct Hit {
    pub name: String,
    pub dir: String,
}

impl Hit {
    pub fn path(&self) -> std::path::PathBuf {
        std::path::Path::new(&self.dir).join(&self.name)
    }
}

/// What to look for, if the query asks for folders.
pub fn folder_query(query: &str) -> Option<&str> {
    query.trim_start().strip_prefix('/').map(str::trim)
}

/// The parts of `name` that a search for `query` finds, from left to right.
pub fn matched(query: &str, name: &str) -> Vec<Range<usize>> {
    let query = folder_query(query).unwrap_or(query).to_lowercase();
    // Lower case can take more bytes. Remember where each one came from.
    let mut lower = String::with_capacity(name.len());
    let mut origin = Vec::with_capacity(name.len());
    for (at, c) in name.char_indices() {
        lower.extend(c.to_lowercase());
        origin.resize(lower.len(), at..at + c.len_utf8());
    }
    let mut marked = vec![false; name.len()];
    for word in words(&query) {
        for (at, _) in lower.match_indices(word) {
            for from in &origin[at..at + word.len()] {
                marked[from.clone()].fill(true);
            }
        }
    }
    let mut parts: Vec<Range<usize>> = Vec::new();
    for at in (0..name.len()).filter(|&at| marked[at]) {
        match parts.last_mut() {
            Some(part) if part.end == at => part.end += 1,
            _ => parts.push(at..at + 1),
        }
    }
    parts
}

fn words(query: &str) -> impl Iterator<Item = &str> {
    query.split(|c: char| c.is_whitespace() || c == '/' || c == '\\').filter(|word| !word.is_empty())
}

/// The best `limit` hits, best first, and how many files (or folders) matched
/// in all.
pub fn search(index: &Index, query: &str, limit: usize) -> (Vec<Hit>, usize) {
    let folders = folder_query(query);
    let query = folders.unwrap_or(query).trim().to_lowercase();
    let terms: Vec<Finder> = words(&query).map(|word| Finder::new(word.as_bytes())).collect();
    if terms.is_empty() {
        return (Vec::new(), 0);
    }
    // With one word the folders cannot matter, so skip looking at them.
    let in_dirs: Vec<Vec<bool>> = if terms.len() > 1 {
        terms.par_iter().map(|t| dirs_containing(index, t)).collect()
    } else {
        Vec::new()
    };

    if folders.is_some() {
        return search_folders(index, &query, &terms, &in_dirs, limit);
    }

    let best = (0..index.len().div_ceil(CHUNK))
        .into_par_iter()
        .map(|chunk| {
            let from = chunk * CHUNK;
            let to = (from + CHUNK).min(index.len());
            search_range(index, &query, &terms, &in_dirs, from..to, limit)
        })
        .reduce(Best::default, |mut a, b| {
            for item in b.files {
                push_bounded(&mut a.files, item, limit);
            }
            for item in b.programs {
                push_bounded(&mut a.programs, item, PROMOTED);
            }
            a.total += b.total;
            a
        });
    let total = best.total;
    let hits = best
        .ranked(limit)
        .into_iter()
        .map(|Reverse((_, Reverse(i)))| Hit {
            name: index.files.get(i).to_owned(),
            dir: index.dir_path(index.file_dir[i]),
        })
        .collect();
    (hits, total)
}

/// The best files so far. A program can be in both lists.
#[derive(Default)]
struct Best {
    files: BinaryHeap<Ranked>,
    programs: BinaryHeap<Ranked>,
    total: usize,
}

impl Best {
    /// Best first, with the programs moved up.
    fn ranked(self, limit: usize) -> Vec<Ranked> {
        let mut all = self.files.into_vec();
        all.retain(|Reverse((_, file))| !self.programs.iter().any(|Reverse((_, p))| p == file));
        all.extend(self.programs.into_iter().map(|Reverse((score, file))| Reverse((score + PROMOTION, file))));
        all.sort_unstable();
        all.truncate(limit);
        all
    }
}

fn search_folders(
    index: &Index,
    query: &str,
    terms: &[Finder],
    in_dirs: &[Vec<bool>],
    limit: usize,
) -> (Vec<Hit>, usize) {
    let mut best = BinaryHeap::with_capacity(limit);
    let mut total = 0;
    for (i, &parent) in index.dir_parent.iter().enumerate() {
        let name = index.dirs_lower.get(i).as_bytes();
        if terms.iter().any(|term| term.find(name).is_some())
            && let Some(score) = score(index, query, terms, in_dirs, parent, name)
        {
            total += 1;
            push_bounded(&mut best, Reverse((score, Reverse(i))), limit);
        }
    }
    let hits = best
        .into_sorted_vec()
        .into_iter()
        .map(|Reverse((_, Reverse(i)))| Hit {
            name: index.dirs.get(i).to_owned(),
            dir: index.dir_path(index.dir_parent[i]),
        })
        .collect();
    (hits, total)
}

/// Score, then file number: on a tie the file found first (the shallower) wins.
type Ranked = Reverse<(i32, Reverse<usize>)>;

fn push_bounded(heap: &mut BinaryHeap<Ranked>, item: Ranked, limit: usize) {
    if heap.len() < limit {
        heap.push(item);
    } else if let Some(mut worst) = heap.peek_mut()
        && item < *worst
    {
        *worst = item;
    }
}

fn dirs_containing(index: &Index, term: &Finder) -> Vec<bool> {
    let mut found: Vec<bool> = Vec::with_capacity(index.dir_parent.len());
    for (i, &parent) in index.dir_parent.iter().enumerate() {
        let inherited = parent != NO_PARENT && found[parent as usize];
        found.push(inherited || term.find(index.dirs_lower.get(i).as_bytes()).is_some());
    }
    found
}

fn search_range(
    index: &Index,
    query: &str,
    terms: &[Finder],
    in_dirs: &[Vec<bool>],
    range: Range<usize>,
    limit: usize,
) -> Best {
    let names = &index.files_lower;
    let text = &names.bytes()[..names.start(range.end)];
    let mut best = Best::default();
    for (t, term) in terms.iter().enumerate() {
        let mut file = range.start;
        let mut at = names.start(file);
        while let Some(offset) = term.find(&text[at..]) {
            while names.start(file + 1) <= at + offset {
                file += 1;
            }
            let name = names.get(file).as_bytes();
            // A file whose name holds an earlier word was already handled.
            if terms[..t].iter().all(|earlier| earlier.find(name).is_none())
                && let Some(score) = score(index, query, terms, in_dirs, index.file_dir[file], name)
            {
                let item = Reverse((score, Reverse(file)));
                best.total += 1;
                push_bounded(&mut best.files, item, limit);
                if name.ends_with(b".exe") {
                    push_bounded(&mut best.programs, item, PROMOTED);
                }
            }
            file += 1;
            if file == range.end {
                break;
            }
            at = names.start(file);
        }
    }
    best
}

/// `dir` is the folder that holds the item called `name`.
fn score(
    index: &Index,
    query: &str,
    terms: &[Finder],
    in_dirs: &[Vec<bool>],
    dir: u32,
    name: &[u8],
) -> Option<i32> {
    let dir = dir as usize;
    // A drive is in no folder.
    let mut score = -index.dir_penalty.get(dir).copied().unwrap_or(0) - (name.len() as i32 / 4).min(30);
    for (t, term) in terms.iter().enumerate() {
        score += match term.find(name) {
            Some(0) => 60,
            Some(i) if name[i - 1].is_ascii() && !name[i - 1].is_ascii_alphanumeric() => 40,
            Some(_) => 10,
            None if in_dirs.get(t).is_some_and(|d| d.get(dir) == Some(&true)) => 5,
            None => return None,
        };
    }
    let (stem, ext) = match name.iter().rposition(|&b| b == b'.') {
        Some(dot) if dot > 0 => (&name[..dot], &name[dot + 1..]),
        _ => (name, &[][..]),
    };
    if name == query.as_bytes() {
        // Whoever types the extension too wants this very file, not a program.
        score += if ext.is_empty() { 200 } else { 400 };
    } else if stem == query.as_bytes() {
        score += 150;
    }
    // Things you launch. Not shortcuts: they would hide the programs themselves.
    if matches!(ext, b"exe" | b"desktop") {
        score += 15;
    }
    Some(score)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::tests::Tree;

    fn names(index: &Index, query: &str) -> Vec<String> {
        search(index, query, 50).0.into_iter().map(|h| h.name).collect()
    }

    #[test]
    fn ranks_exact_then_prefix_then_word_then_inside() {
        let tree =
            Tree::new("rank", &["unreported.txt", "my-report.txt", "reports.txt", "report.txt"]);
        assert_eq!(
            names(&tree.index(), "Report"),
            ["report.txt", "reports.txt", "my-report.txt", "unreported.txt"]
        );
    }

    #[test]
    fn words_may_match_folders_in_any_order() {
        let tree = Tree::new("words", &["alpha/src/main.rs", "beta/src/main.rs", "alpha/x"]);
        let index = tree.index();
        for query in ["alpha main", "main alpha", "alpha/src/main.rs", "alpha\\main"] {
            let (hits, total) = search(&index, query, 50);
            assert_eq!((hits.len(), total), (1, 1), "{query}");
            assert!(hits[0].path().ends_with("alpha/src/main.rs"));
        }
    }

    #[test]
    fn counts_each_file_once_and_honours_the_limit() {
        let tree = Tree::new("count", &["ab ab", "ab", "b a", "c"]);
        let index = tree.index();
        assert_eq!(search(&index, "a b", 50).1, 3);
        let (hits, total) = search(&index, "a b", 1);
        assert_eq!((hits.len(), total), (1, 3));
    }

    #[test]
    fn ignores_case_outside_ascii() {
        let tree = Tree::new("case", &["RÄKSMÖRGÅS.txt"]);
        assert_eq!(names(&tree.index(), "räksmörgås"), ["RÄKSMÖRGÅS.txt"]);
    }

    #[test]
    fn generated_folders_rank_last() {
        let tree = Tree::new("noise", &["node_modules/config.js", "a/b/c/config.js"]);
        let index = tree.index();
        assert!(search(&index, "config", 50).0[0].dir.contains('c'));
        assert!(!search(&index, "config", 50).0[0].dir.contains("node_modules"));
    }

    #[test]
    fn programs_come_before_shortcuts_and_other_files() {
        let tree = Tree::new(
            "programs",
            &["tool.lnk", "tool.txt", "a/b/c/d/tool.exe", "a/b/c/d/MyTool.exe", "a/b/c/d/mytool.txt"],
        );
        let index = tree.index();
        let found = names(&index, "tool");
        assert_eq!(found[..2], ["tool.exe", "MyTool.exe"]);
        assert_eq!(found.len(), 5);
        // Whoever types the whole name of another file wants that file.
        assert_eq!(names(&index, "tool.lnk"), ["tool.lnk"]);
        let tree = Tree::new("double", &["tool.txt.exe", "tool.txt"]);
        assert_eq!(names(&tree.index(), "tool.txt"), ["tool.txt", "tool.txt.exe"]);
    }

    #[test]
    fn marks_what_was_searched_for() {
        let marked = |query, name: &str| -> Vec<String> {
            matched(query, name).into_iter().map(|part| name[part].to_owned()).collect()
        };
        assert_eq!(marked("steam", "SteamService Steam.exe"), ["Steam", "Steam"]);
        assert_eq!(marked("/steam apps", "SteamApps"), ["SteamApps"]);
        assert_eq!(marked("riot nowhere", "a riot.txt"), ["riot"]);
        assert_eq!(marked("smörgås", "RÄKSMÖRGÅS.txt"), ["SMÖRGÅS"]);
        // The first letter takes more bytes in lower case.
        assert_eq!(marked("st", "İstanbul"), ["st"]);
        assert_eq!(marked("i", "İx"), ["İ"]);
        assert!(marked("", "a").is_empty() && marked("b", "a").is_empty());
    }

    #[test]
    fn many_programs_leave_room_for_other_files() {
        let programs: Vec<String> = (10..70).map(|i| format!("app-{i}.exe")).collect();
        let mut files: Vec<&str> = programs.iter().map(String::as_str).collect();
        files.push("app.txt");
        let tree = Tree::new("room", &files);
        let (hits, total) = search(&tree.index(), "app", 50);
        assert_eq!((hits.len(), total), (50, 61));
        assert_eq!(hits.iter().position(|hit| hit.name == "app.txt"), Some(PROMOTED));
    }

    #[test]
    fn a_slash_finds_folders_by_their_own_name() {
        let tree = Tree::new(
            "folders",
            &["x/y/Steam Apps/common/a", "my steam apps/b", "x/steam apps.txt", "other/common/c"],
        );
        let index = tree.index();
        assert_eq!(names(&index, "/steam apps"), ["Steam Apps", "my steam apps"]);
        // Folders inside a match are not matches themselves.
        assert_eq!(names(&index, "/STEAM"), ["Steam Apps", "my steam apps"]);
        assert_eq!(names(&index, "/steam/common"), ["common"]);
        let (hits, total) = search(&index, " / steam apps common", 50);
        assert_eq!((hits.len(), total), (1, 1));
        assert!(hits[0].path().is_dir() && hits[0].path().ends_with("Steam Apps/common"));
        assert_eq!(search(&index, "/common", 1).1, 2);
        assert_eq!(search(&index, "/", 50).1, 0);
        // Without the slash, only files.
        assert_eq!(names(&index, "steam apps.txt"), ["steam apps.txt"]);
    }

    #[test]
    fn finds_the_root_itself() {
        let tree = Tree::new("root", &["a"]);
        let hits = search(&tree.index(), "/rustfinder-root", 50).0;
        assert_eq!(hits[0].path(), tree.0);
    }

    #[test]
    fn blank_and_unmatched_queries_find_nothing() {
        let tree = Tree::new("blank", &["a"]);
        let index = tree.index();
        assert_eq!(search(&index, "  ", 50).1, 0);
        assert_eq!(search(&index, "zzz", 50).1, 0);
        assert_eq!(search(&Index::default(), "a", 50).1, 0);
    }

    /// `cargo test --release -- --ignored --nocapture` times the real disk.
    #[test]
    #[ignore = "walks the whole disk"]
    fn timings() {
        let clock = std::time::Instant::now();
        let (roots, skip) = crate::index::roots();
        let index = Index::build(&roots, &skip).unwrap();
        println!("walk {:?}, {} files, {} unreadable", clock.elapsed(), index.len(), index.unreadable);
        let file = std::env::temp_dir().join(format!("rustfinder-timing-{}", std::process::id()));
        index.save(&file).unwrap();
        let clock = std::time::Instant::now();
        let loaded = Index::load(&file);
        println!("load {:?}", clock.elapsed());
        std::fs::remove_file(&file).unwrap();
        assert_eq!(loaded.unwrap().len(), index.len());
        for query in ["e", "main", "report.pdf", "src main rs", "no such file zzz"] {
            let clock = std::time::Instant::now();
            let total = search(&index, query, 50).1;
            println!("{query:?} {:?}, {total} matches", clock.elapsed());
        }
    }
}
