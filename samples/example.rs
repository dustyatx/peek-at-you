//! Example Rust source for the code preview.
use std::collections::HashMap;

/// A parsed record.
#[derive(Debug, Clone, PartialEq)]
pub struct Record<'a> {
    pub name: &'a str,
    pub score: f64,
}

pub fn top_scores<'a>(records: &[Record<'a>], n: usize) -> Vec<(&'a str, f64)> {
    let mut best: HashMap<&str, f64> = HashMap::new();
    for r in records {
        let e = best.entry(r.name).or_insert(f64::MIN);
        if r.score > *e {
            *e = r.score; // keep the maximum
        }
    }
    let mut v: Vec<_> = best.into_iter().collect();
    v.sort_by(|a, b| b.1.total_cmp(&a.1));
    v.truncate(n);
    v
}

fn main() {
    let data = [Record { name: "ada", score: 9.5 }, Record { name: "bob", score: 7.25 }];
    println!("{:?}", top_scores(&data, 3));
}
