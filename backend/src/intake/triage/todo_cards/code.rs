//! The files an action of a card is about. The model names a repository of the workspace and words to look for; git
//! finds the files that hold them, and the model may only pick among those. Only names leave the repository.
use crate::data::git_tools::git_out;
use std::{collections::HashMap, path::Path};

const GIT_SECS: f64 = 10.0;
const MAX_TERMS: usize = 5;
const MAX_CANDIDATES: usize = 30;
pub(super) const MAX_FILES: usize = 4;

/// A file with the words that led to it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Found { pub path: String, pub terms: Vec<String> }

fn git(root: &Path, repo: &Path, args: &[&str]) -> Vec<String> {
    let full: Vec<&str> = ["-c", "core.fsmonitor=false", "-c", "core.quotePath=false", "--literal-pathspecs"].iter().chain(args).copied().collect();
    let out = git_out(root, repo, &full, GIT_SECS);
    if out.code == 0 { out.stdout.lines().map(str::to_string).collect() } else { vec![] }
}

fn is_noise(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    [".lock", ".min.js", ".min.css", ".map", ".svg", ".snap"].iter().any(|e| name.ends_with(e))
        || matches!(name, "package-lock.json" | "pnpm-lock.yaml" | "go.sum")
        || path.split('/').any(|d| matches!(d, "node_modules" | "vendor" | "dist" | "build"))
}

pub(super) fn clean_terms(raw: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for t in raw {
        let t = t.trim().to_string();
        if (2..=40).contains(&t.chars().count()) && !t.contains('\n') && !out.iter().any(|o| o.eq_ignore_ascii_case(&t)) { out.push(t); }
    }
    out.truncate(MAX_TERMS);
    out
}

/// The files to start from when a few hold every word, so the model need not be asked again.
pub(super) fn clear_match(found: &[Found], terms: &[String]) -> Option<Vec<String>> {
    let all: Vec<String> = found.iter().filter(|f| f.terms.len() == terms.len()).map(|f| f.path.clone()).collect();
    (terms.len() > 1 && (1..=MAX_FILES).contains(&all.len())).then_some(all)
}

/// Tracked files that hold or are named after `terms`, the ones with the most of them first.
pub(super) fn find(root: &Path, repo: &Path, terms: &[String]) -> Vec<Found> {
    if terms.is_empty() { return vec![]; }
    let names = git(root, repo, &["ls-files"]);
    // (score, words): a name says more than a mention.
    let mut hits: HashMap<String, (usize, Vec<String>)> = HashMap::new();
    for term in terms {
        let low = term.to_lowercase();
        let named = names.iter().filter(|p| p.to_lowercase().contains(&low)).map(|p| (p.clone(), 2));
        let held = git(root, repo, &["grep", "-l", "-I", "-i", "-F", "-e", term]).into_iter().map(|p| (p, 1));
        for (path, weight) in named.chain(held).filter(|(p, _)| !is_noise(p)) {
            let (score, words) = hits.entry(path).or_default();
            *score += weight;
            if !words.contains(term) { words.push(term.clone()); }
        }
    }
    let mut all: Vec<_> = hits.into_iter().collect();
    all.sort_by(|(a, (sa, wa)), (b, (sb, wb))| (wb.len(), sb).cmp(&(wa.len(), sa)).then_with(|| (a.len(), a).cmp(&(b.len(), b))));
    all.into_iter().take(MAX_CANDIDATES).map(|(path, (_, terms))| Found { path, terms }).collect()
}
