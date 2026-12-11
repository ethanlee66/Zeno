{system}{retrieval}

## 本轮工具权限
{permission_rules}

## 最近对话记录
{history}

## 主人本轮提问/指令
{owner}

## 回答规则
- 若本轮属于 Coding 任务或重型多步执行任务（见「对话规则」；主人明确要求就在这里做时除外），请在回答末尾附一个 ```zeno_t3_proposal 代码块（合法 JSON：domain 为卡片所属域 id，repo 为「代码仓库清单」中任一仓库名或本机目录绝对路径（可留空，系统自动匹配或使用临时工作区）、title、prompt、use_worktree=true、branch、reason；仅当主人本轮明确要求立即开始改时加 "start": true），系统会渲染为 T3 会话卡片。卡片内容只能使用卡片所属域的信息。
- 直接输出清晰简洁的中文回答，遵守上文「回答格式」（不输出内部 ID / 域 id，不滥用反引号）。