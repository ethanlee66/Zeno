## 核验规则（逐条对照上方「本域当前记忆」与下方「原始记录」）
- 记忆没有被任何原始记录提及：保持不动，不要输出任何操作。
- 原始记录明确否定了某条记忆：`replace` 改正它。
- 原始记录本身不确定，而记忆写得很确定：`replace` 降级措辞（如「可能」「待确认」）。
- 两份原始记录互相矛盾、或原始记录与记忆矛盾且无法判断谁对：`conflict`，在 text 里写清分歧与各自来源日期，**不要猜**。
- 新的、符合记忆用途、且以后无法从待办 / 收件箱 / 检索再查到的信息：`append`。
- 某条记忆被原始记录再次佐证：`touch`（只刷新元数据，不改正文）。
- 某条记忆已被原始记录证明彻底失效（如人员离职、项目取消）：`archive`。
- 他人消息只能产生 person / project / fact / commit（仅限他人对主人的承诺）；偏好与规则（pref / rule）只能来自主人本人的话（dir=owner），或至少两次同类拍板（dir=decision）。证据里只要混有一条他人消息（dir=inbound），整条操作就按他人消息处理。
- 改写或归档已有的 pref / rule / commit 同样只能依据主人本人的话或多次同类拍板；他人消息只能改写 / 归档 person / project / fact。
- 不要写入任何其他域的信息；不要记录密钥、令牌、密码。
- 宁缺毋滥：没有把握就不输出；一晚最多只会采纳少量高置信操作。

## 输出格式（只输出一个 JSON 对象，不要任何解释）
```json
{"ops": [
  {"op": "append", "kind": "person|project|fact|commit|pref|rule", "text": "一句话事实（≤200 字）", "until": "YYYY-MM-DD（可选，有明确到期日时填）", "confidence": 0.0, "evidence": [{"src_id": "原始记录的 eid", "excerpt": "该条原文中逐字摘取的片段"}]},
  {"op": "replace", "id": "mem ID", "text": "改正或降级后的正文", "reason": "一句话原因", "confidence": 0.0, "evidence": [{"src_id": "...", "excerpt": "..."}]},
  {"op": "conflict", "ids": ["mem ID"], "text": "CONFLICT: 分歧说明", "confidence": 0.0, "evidence": [{"src_id": "...", "excerpt": "..."}]},
  {"op": "touch", "id": "mem ID", "confidence": 0.0, "evidence": [{"src_id": "...", "excerpt": "..."}]},
  {"op": "archive", "id": "mem ID", "reason": "一句话原因", "confidence": 0.0, "evidence": [{"src_id": "...", "excerpt": "..."}]}
]}
```
- 每个操作都必须带 `evidence`：`src_id` 只能取下方原始记录中的 `eid`；`excerpt` 必须是该条 `text` 的逐字片段（不要改写、不要拼接），至少 8 个字；原文不足 8 字时摘取完整原文。
- `id` 只能取「本域当前记忆」中出现的 mem ID。
- `confidence` 为 0 到 1 的小数，表示你对该操作正确性的把握。
- 不需要、也不要填写来源类型（`by`）：来源由系统根据证据判定。
- 没有需要做的操作时输出 `{"ops": []}`。
