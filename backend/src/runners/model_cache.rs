//! The model lists of the built-in CLI runners: the defaults that stay listed and the warm-up at server start.
use crate::{
    brain::providers::{agy, claude, codex, model_list::ModelList},
    records::coding_loop::{self, TypeModel}, util::Result,
    };
use std::path::{Path, PathBuf};

/// Models saved as defaults of a built-in runner. They were listed when saved, so while the CLI's own list is unknown
/// they stay listed: the built-in list cannot prove them retired.
pub(super) fn saved_default_models(root: &Path, runner_id: &str) -> Vec<String> {
    let m = coding_loop::models_for(&coding_loop::load(root), runner_id);
    let typed = [m.code, m.general].into_iter().filter_map(|t| if let TypeModel::Model(sel) = t { Some(sel) } else { None });
    m.default.into_iter().chain(typed).filter(|sel| sel.provider == runner_id).map(|sel| sel.model).collect()
}

/// Starts filling the model caches at server start.
pub fn warm(root: &Path) {
    let lists: [(Result<PathBuf>, &'static ModelList); 3] = [
        (agy::find_binary(root), &agy::MODELS),
        (codex::find_binary(root), &super::codex::MODELS),
        (claude::find_binary(root), &super::claude::MODELS),
    ];
    for (bin, list) in lists { if let Ok(bin) = bin { list.discover(root, &bin); } }
}
