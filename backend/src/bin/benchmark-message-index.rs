use chrono::{Duration, Local};
use clap::Parser;
use serde_json::json;
use std::{path::{Path, PathBuf}, time::Instant};
use zeno::base::{context::Context, store::{Operation, Request, Store}, util::{self, Result, s}};

#[derive(Parser)]
#[command(about = "Read-only context benchmark; synthetic temporary data by default")]
struct Args {
    #[arg(long)] root: Option<PathBuf>,
    #[arg(long, default_value_t = 10000)] messages: usize,
    #[arg(long, default_value_t = 50)] iterations: usize,
}
fn generate(root: &Path, count: usize) -> Result<()> {
    util::write_json(&root.join("config/domains.json"), &json!({"domains": [{"id": "work", "is_default": true}, {"id": "home"}]}))?;
    let buckets: serde_json::Map<_, _> = (0..100).map(|i| {
        (format!("bucket{i}"), json!({"domain": if i % 2 == 1 { "work" } else { "home" }, "chat_keywords": [format!("Chat-{i:03}-")]}))
    }).collect();
    util::write_json(&root.join("inbox/wechat/buckets.json"), &json!({"buckets": buckets}))?;
    let now = Local::now();
    let rows: Vec<_> = (0..count).map(|i| json!({
        "id": format!("bench:{i}"), "domain": "work", "chat_name": format!("Chat-{:03}-group", i % 100),
        "timestamp": (now - Duration::seconds((count - i) as i64)).to_rfc3339(), "content": "Synthetic benchmark message"
    })).collect();
    util::append_jsonl(&root.join(format!("inbox/wechat/processed-{}.jsonl", now.format("%Y-%m-%d"))), &rows)
}
fn run(a: Args) -> Result<serde_json::Value> {
    if a.messages == 0 || a.iterations == 0 { return Err("messages and iterations must be positive".into()); }
    let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let root = match a.root {
        Some(root) => zeno::base::util::canonicalize(root).map_err(|e| e.to_string())?,
        None => { generate(temp.path(), a.messages)?; temp.path().into() }
    };
    let day = Local::now().format("%Y-%m-%d").to_string();
    let doc = Store::new(&root).handle(Request { day: day.clone(), days: 7, operation: Operation::All });
    if doc["status"] != "ok" { return Err(format!("message read: {}", s(&doc["status"]))); }
    let rows = doc["rows"].as_array().ok_or("missing rows")?;
    let target = rows.iter().max_by_key(|r| s(&r["_dt"])).ok_or("No messages in retained window")?;
    let (domain, id) = (s(&target["_resolved_domain"]), s(&target["id"]));
    let mut context = Context::new(&root);
    let start = Instant::now();
    let reference = context.query(day.clone(), &domain, &id).map_err(|e| e.code())?;
    let cold = start.elapsed().as_secs_f64() * 1000.0;
    if reference.0 != 200 { return Err("context query failed".into()); }
    let mut warm = Vec::with_capacity(a.iterations);
    for _ in 0..a.iterations {
        let t = Instant::now();
        let res = context.query(day.clone(), &domain, &id).map_err(|e| e.code())?;
        warm.push(t.elapsed().as_secs_f64() * 1000.0);
        if res != reference { return Err("Context changed during benchmark; retry on a stable dataset".into()); }
    }
    warm.sort_by(f64::total_cmp);
    let round = |n: f64| (n * 1000.0).round() / 1000.0;
    let median = if warm.len() % 2 == 0 { (warm[warm.len() / 2 - 1] + warm[warm.len() / 2]) / 2.0 } else { warm[warm.len() / 2] };
    Ok(json!({
        "messages": rows.len(), "iterations": a.iterations,
        "scope": "native message_context function; excludes HTTP, rendering, external collection and AI",
        "cold_ms": round(cold), "warm_median_ms": round(median),
        "warm_p95_ms": round(warm[(warm.len() as f64 * 0.95).ceil() as usize - 1])
    }))
}
fn main() {
    match run(Args::parse()) {
        Ok(doc) => println!("{}", serde_json::to_string_pretty(&doc).unwrap()),
        Err(e) => { eprintln!("benchmark-message-index: {e}"); std::process::exit(1); }
    }
}
