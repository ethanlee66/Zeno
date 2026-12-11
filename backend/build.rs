//! Embeds the LLM prompt files under `scripts/prompts/<locale>/*.md` (see `src/prompts.rs`). Every zh-CN file is
//! a prompt; an en file with the same name is its translation (a missing one falls back to zh-CN at runtime).
use std::{env, fs, path::{Path, PathBuf}};

fn md_names(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = fs::read_dir(dir).into_iter().flatten().flatten()
        .filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".md")).map(str::to_string))
        .collect();
    out.sort();
    out
}

fn main() {
    let base = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("../scripts/prompts");
    let (zh_dir, en_dir) = (base.join("zh-CN"), base.join("en"));
    println!("cargo:rerun-if-changed={}", zh_dir.display());
    println!("cargo:rerun-if-changed={}", en_dir.display());
    let (zh, en) = (md_names(&zh_dir), md_names(&en_dir));
    let embed = |dir: &Path, name: &str| format!("include_str!({:?})", dir.join(format!("{name}.md")).display().to_string());
    let mut code = String::from("/// (name, zh-CN, en) for every `scripts/prompts/zh-CN/*.md`.\npub(crate) const FILES: &[(&str, &str, Option<&str>)] = &[\n");
    for name in &zh {
        println!("cargo:rerun-if-changed={}", zh_dir.join(format!("{name}.md")).display());
        let en_part = if en.contains(name) {
            println!("cargo:rerun-if-changed={}", en_dir.join(format!("{name}.md")).display());
            format!("Some({})", embed(&en_dir, name))
        } else { "None".into() };
        code.push_str(&format!("    ({name:?}, {}, {en_part}),\n", embed(&zh_dir, name)));
    }
    code.push_str("];\n/// en files without a zh-CN original (never served; reported by tests).\n#[cfg(test)]\npub(crate) const EN_ONLY: &[&str] = &[");
    for name in en.iter().filter(|n| !zh.contains(n)) { code.push_str(&format!("{name:?}, ")); }
    code.push_str("];\n");
    fs::write(PathBuf::from(env::var("OUT_DIR").unwrap()).join("prompt_files.rs"), code).unwrap();
}
