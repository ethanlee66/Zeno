//! One chat run of a local CLI with its events passed on live: agy through the ACP runner when that is available, every
//! other engine through [`providers::execute_chat`](crate::engines::brain::providers::execute_chat).
use crate::{
    base::{runtime, util::Result},
    data::chat_runs::ClaudeSteerPipe,
    engines::brain::{BrainConfig, providers::{ChatChannels, ChatImages, ChatStreamEvent, CliRunResult, StreamLineDecoder, execute_chat}},
};
use serde_json::Value;
use std::path::Path;

/// `steer` (claude only): keeps stdin open for owner messages injected while the run is going; without it stdin
/// closes after the prompt as before.
#[allow(clippy::too_many_arguments)]
pub fn execute_chat_streaming(
    root: &Path, cfg: &BrainConfig, prompt: &str, images: &ChatImages, session_id: &str,
    channels: &ChatChannels, cancel: Option<&(dyn Fn() -> bool + Sync)>, steer: Option<std::sync::Arc<ClaudeSteerPipe>>,
    on_event: &mut dyn FnMut(ChatStreamEvent),
) -> Result<CliRunResult> {
    if cfg.provider == "agy"
        && let Some(res) = crate::engines::runners::agy_acp::try_execute_chat_acp(
            root, cfg, prompt, images, session_id, channels, cancel, on_event,
        )
    {
        return res;
    }
    if cfg.provider == "claude"
        && let Some(res) = crate::engines::runners::claude_chat::try_execute_chat_claude(
            root, cfg, prompt, images, session_id, channels, cancel, steer.clone(), on_event,
        )
    {
        return res;
    }
    use std::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}};
    let (tx, rx) = std::sync::mpsc::channel::<ChatStreamEvent>();
    let provider = cfg.provider.clone();
    let steer = steer.filter(|_| provider == "claude");
    let (saw_stream, saw_result) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
    let (sf, rf, decoder) = (saw_stream.clone(), saw_result.clone(), Mutex::new(StreamLineDecoder::default()));
    let (line_pipe, tick_pipe) = (steer.clone(), steer.clone());
    let tick = move || if let Some(p) = &tick_pipe { p.tick(); };
    let ctl = runtime::RunControl {
        cancel,
        live_stdin: steer.as_ref().map(|p| p.stdin.clone()),
        tick: steer.is_some().then_some(&tick as &(dyn Fn() + Sync)),
        on_stdout_line: Some(Arc::new(move |line: &str| {
            // Ack / close bookkeeping runs before the line's events are forwarded, so `SteerAck` never outruns it.
            if let Some(p) = &line_pipe { p.observe(line); }
            let (events, keep) = decoder.lock().unwrap_or_else(|e| e.into_inner()).decode(&provider, line);
            if provider == "claude" {
                let trimmed = line.trim();
                if !keep { sf.store(true, Ordering::Relaxed); }
                else if trimmed.starts_with('{') && serde_json::from_str::<Value>(trimmed).is_ok_and(|d| d["type"] == "result") {
                    rf.store(true, Ordering::Relaxed);
                }
            }
            for ev in events { let _ = tx.send(ev); }
            keep
        })),
    };
    let res = std::thread::scope(|scope| {
        let run = scope.spawn(move || { let ctl = ctl; execute_chat(root, cfg, prompt, images, session_id, channels, &ctl) });
        for ev in rx { on_event(ev); }
        run.join().unwrap_or_else(|_| Err("chat CLI runner panicked".into()))
    });
    res.map(|mut res| {
        if res.exit_code == 0 && !res.cancelled && saw_stream.load(Ordering::Relaxed) && !saw_result.load(Ordering::Relaxed) {
            res.ok = false;
            res.summary.clear();
            res.full_text.clear();
            res.error = Some(format!("claude 未返回最终结果（exit code {}）", res.exit_code));
        }
        res
    })
}

#[cfg(test)]
mod tests;
