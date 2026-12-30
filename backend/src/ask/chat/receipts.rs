//! Whether a reply says that work was sent off, to check it against what this turn really sent.
use std::sync::LazyLock;

pub(super) fn claims_dispatch(text: &str) -> bool {
    static CLAIM: LazyLock<fancy_regex::Regex> = LazyLock::new(|| {
        fancy_regex::Regex::new(r"(?i)已(经|为你|帮你|替你|全部|都|分别|同时)*(派出|派发|派给|派到)(?!的)|子话题.{0,6}已(经|全部|都)*(创建|建好|启动|开始)|\b(have|has|been|just|now|i've)\s+(been\s+)?(dispatched|handed off)\b|^\s*(dispatched|handed off)\b|\b(created|started)\b.{0,30}\bchild (topic|session)").unwrap()
    });
    /// Earlier work, or work that was not sent.
    const OTHER: &[&str] = &["没有", "未", "无法", "没能", "不能", "不要", "之前", "上次", "上一轮", "刚才", "昨天", "此前", "not ", "n't ", "previous", "existing", "earlier", "already"];
    text.replace(['*', '`'], "").split(['。', '！', '？', '\n', ';', '；']).any(|part| {
        let lower = part.to_lowercase();
        !OTHER.iter().any(|x| lower.contains(x)) && CLAIM.is_match(part).unwrap_or(false)
    })
}
