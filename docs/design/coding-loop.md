# Zeno 验证优先编码闭环设计（Coding Loop v1）

> **English summary:** Design of the verification-first coding loop (implemented, off by default): after an approved task session finishes, Zeno snapshots the real worktree, assigns a risk tier, runs deterministic gates, shows the session's own summary (the zero-context read-only review was removed on 2026-12-15, see §9), optionally sends bounded rework back to the session (only for `verify.mode: active` repos), and assembles an evidence-based delivery pack — never pushing or sending anything itself. English overview: [../coding-loop.md](../coding-loop.md). The document below is in Chinese.

> **2026-12-29：严格隔离已移除，工作区只表示归属。** 下文关于严格隔离工作区、域守卫（`domain_guard`）和话题绑定工作区的内容是历史记录。

> **部分内容已被 [zeno-dispatcher.md](zeno-dispatcher.md) 取代（2026-12-26）**：任务卡片、卡片上的操作与全自动已删除；先出方案的审批改在子话题和来源话题里进行，批准必须带 `expected_hash`。当前的检查方式见 [../coding-loop.md](../coding-loop.md)。
>
> 状态：已落地（2026-12-10）—— 2026-12-09 拍板（方案 C，默认配置见 §8），M1–M4 均已实现并合入主干；默认关闭（`events.json` 的 `coding_loop.enabled=false`），自动返工仅对 `verify.mode: active` 的仓库生效。
> **2026-12-15 修订（主人决定）：移除零上下文 AI 独立验收（§3.4），代码与非代码卡片都不再由 Zeno 判断验收项。** 现行流程见 §9；下文 §1–§8 中关于独立验收、Verdict、T3 双步证伪、`max_llm_calls` 的内容保留为历史设计。
> 参考与依据：本仓既有架构（`proposals.rs`、`runners/`、`merge_watch.rs`、`draft_compose.rs`、`events/mod.rs`、`docs/design/memory-system.md`），以及 2026 年底一线工程实践（前置设计/分诊、确定性工程门禁优先、零上下文独立实测验收、权责分离的 PR Steward 限次返工与声明式风险分级）。
> 本文件不含任何凭据或个人数据；示例中的仓库名、分支名、ID 均为占位。

---

## 0. 目标、问题定义与核心原则

### 0.1 为什么不能只做「完工打包」

Zeno 当前已打通了「消息分拣 → 起草 任务会话卡片 → 主人批准启动 worktree 会话 → 收割结束摘要（`harvest_finished_sessions`）→ 跟踪远端合并（`merge_watch`）」。但收割之后存在明显断层：

1. **只信执行者自述，缺少硬验证**：`harvest_finished_sessions` 目前只抓取会话最后一条回复文本作为 `result_summary`，并未验证测试是否真跑过、构建是否通过、工作区是否留有未提交脏文件。
2. **缺少独立质检视角**：如果直接拿执行者的自述去起草 PR 说明和对外回复，本质上是「包装汇报」而非「质量把关」，反而会制造虚假安全感。
3. **失败无返工闭环**：发现编译失败、单测挂掉或遗漏边界条件时，仍需主人手工复制日志再回原会话追问。
4. **一刀切成本与噪音风险**：不加区分地对所有改动跑重型静态 AI 逐行挑刺，既烧 Token 又产生大量风格噪音，最终会被忽略。

**核心目标**：在 任务会话完工与主人最终拍板之间，补齐一条**验证优先、风险分级、权责分离、返工有界**的自治质检闭环——让主人只需基于**一手实测证据**做高杠杆拍板，而不是替 Agent 翻代码找低级错误。

### 0.2 核心原则

| # | 原则 | 工程落地 |
|---|---|---|
| P1 | **确定性工程优先，不信自述** | 改动先跑真实构建/类型检查/单元测试命令，拿退出码与真实日志作为一等证据；门禁不过直接拦截交付包 |
| P2 | **零上下文实测验收 > 静态 Diff 挑刺** | 独立验收不继承实现会话历史，不陷入自我合理化；以「需求核对 + 运行实测证据」为主，仅对高危改动追加双步对抗式代码审计 |
| P3 | **权责分离（实现 ≠ 质检 ≠ 拍板）** | 实现与返工在原 任务会话执行；质检由 Zeno 独立编排且只读；push / 创建 PR / 合并 / 对外发消息的拍板权永远留在主人手里（`CLAUDE.md` 铁律 2） |
| P4 | **风险分级，按需加码** | 按改动规模与路径敏感度分为 `T0`–`T3` 四级，纯排查不误跑门禁，小改动快进，高危改动强审计 |
| P5 | **返工有硬上限，严防死循环** | 通过 `runner.send_followup` 自动回灌阻塞项，严格限制最大轮次、同错熔断、范围扩散熔断与总时间/成本墙 |
| P6 | **前置分诊防返工** | 高优或模糊需求在派给任务会话 之前可做轻量只读定位，信息不足时先澄清，不在错误假设上写代码（只读定位已于 2026-12-15 移除，见 §4；仍保留高危先审设计） |
| P7 | **严格域隔离与投毒防护** | 单域仓库白名单、`domain_guard` 出入双检、原始消息/日志/代码注释均视为不可信数据；不自动执行本次 diff 新改动的未知脚本 |
| P8 | **非阻塞、极简编排** | 不引入复杂多 Agent 编排网；验证器独立成 `verify/` 模块异步执行，绝不阻塞 `events` 2 分钟心跳 |

---

## 1. 端到端闭环架构与状态机

### 1.1 完整流水线

```
[消息 / 待办 / 对话]
        │
        ▼  主人批准 任务会话卡片（现有 approve_session；
        │  高危任务可开 require_design_first，先出设计再编码，见 §4）
        ▼
┌──────────────────────────────────────────────────────────┐
│ 阶段 1：任务会话隔离实现（执行器会话 + git worktree）        │
│  · 仅可改本地 worktree 分支；禁 push / merge / 发消息     │
└──────────────────────────┬───────────────────────────────┘
                           ▼  现有 harvest_finished_sessions 检测到会话结束
┌──────────────────────────────────────────────────────────┐
│ 阶段 2：真实快照 & 风险定级（verify::git_snap + policy）  │
│  · 解析真实 worktree_path，核验 base_sha..head_sha 与脏区 │
│  · 0 diff → T0（纯排查通道）；有改动 → 分级 T1 / T2 / T3 │
└──────────────────────────┬───────────────────────────────┘
                           ▼
┌──────────────────────────────────────────────────────────┐
│ 阶段 3：确定性工程门禁（verify::gates）                   │
│  · 在真实 worktree 跑白名单/已登记检查命令（洗 env + 超时）│
│  · 失败 → 进入阶段 5（返工/升级）；通过 → 进入阶段 4       │
└──────────────────────────┬───────────────────────────────┘
                           ▼
┌──────────────────────────────────────────────────────────┐
│ 阶段 4：零上下文独立验收（verify::reviewer，严格只读）    │
│  · T1：轻量一致性核对                                     │
│  · T2：零上下文需求核对 + 实测证据核验                    │
│  · T3：T2 + 双步对抗式审计（初审找问题 → 二步证伪去噪）   │
│  · 输出结构化 Verdict：pass / pass_with_notes / block     │
└───────────┬──────────────────────────────┬───────────────┘
            │ block                        │ pass / pass_with_notes
            ▼                              ▼
┌──────────────────────────────┐  ┌────────────────────────────────┐
│ 阶段 5：限次返工（steward）   │  │ 阶段 6：证据化交付包（delivery）│
│  · advisory：只出报告+按钮    │  │  · 一页验收报告（实测 vs 未测） │
│  · active：runner.send_followup    │  │  · PR / MR 标题与正文草稿      │
│    发回原会话（≤ max_rounds） │  │  · 分阶段对外回复草稿（隔离态） │
│  · 触发熔断/超限 → escalated │  │  · 推送控制台 & 飞书结构化卡片  │
└──────────────┬───────────────┘  └────────────────┬───────────────┘
               │ 返工后等待原任务会话再次结束            ▼ 主人拍板推送/合并/回复
               └──────────► 回到阶段 2     ┌────────────────────────┐
                                          │ 阶段 7：merge_watch    │
                                          │  · 追踪合入默认分支     │
                                          │  · 提醒闭环待办         │
                                          └────────────────────────┘
```

### 1.2 权责与权限矩阵

| 角色 | 运行载体 | 文件写权限 | 命令执行 | 外部写操作（push/PR/消息） |
|---|---|---|---|---|
| **实现 / 返工者（Builder / Steward）** | 原 任务会话（worktree） | 仅本仓库 worktree | 开发/测试命令 | **禁止** |
| **门禁执行器（Deterministic Gates）** | Zeno Rust 进程 | 无（仅工作区构建缓存） | 仅登记/白名单检查命令 | **禁止** |
| **独立验收者（Verifier / Auditor）** | 零历史只读会话（`agy` 或独立只读验证会话） | **只读（严禁改代码）** | 只读/验证命令（无写权限） | **禁止** |
| **交付包生成器（Delivery）** | Zeno Rust + 隔离单发 `agy` | 仅 `state/verifications`、`artifacts`、`outbox` | 无 | **禁止（仅存草稿）** |
| **最终拍板者（主人）** | 控制台 / 飞书 / 本地终端 | 完全 | 完全 | **唯一授权方** |

### 1.3 验证状态机

为保持 `ActionProposal.status`（`pending_approval` / `executing` / `executed` / `failed` / `rejected` / `expired`）向后兼容，验证生命周期独立存储在 `VerificationRecord.state`：

```
queued ──► collecting_diff ──► running_gates ──► running_review
                 │                  │                   │
                 │ (0 diff / T0)    │ (fail)            │ (block)
                 ▼                  ▼                   ▼
              skipped*          needs_fix ◄─────────────┘
                                    │
                   ┌────────────────┼────────────────┐
                   │ advisory 模式  │ active 模式     │ 触发熔断/超限
                   ▼                ▼                ▼
                blocked      dispatching_fix     escalated
                                    │
                                    ▼ (runner.send_followup 成功)
                               waiting_session
                                    │ (下一轮 harvest 检测到结束)
                                    └──► collecting_diff (round + 1)

running_review (pass) ────────────► passed ──► building_delivery ──► ready
running_review (pass_with_notes) ─► passed_with_notes ──► building_delivery ──► ready
任意阶段系统异常（如 CLI 不可用） ──► error（保留已得证据，允许主人一键重试）
```

> `*` 注：T0（纯排查无代码改动）状态记为 `skipped_no_diff`，直接进入 `building_delivery` 生成「排查结论包」，不视为失败。

---

## 2. 模块分层与代码落点

### 2.1 与现有模块的衔接

现有 `backend/src/work/proposals.rs` 已有约 1,380 行，不宜继续膨胀。新能力全部收敛到独立模块 `backend/src/engines/verify/`，仅在现有模块增加极小接口：

| 现有文件 | 最小改动 |
|---|---|
| `backend/src/engines/runners/mod.rs` | 新增 `send_message(root, thread_id, message)`（封装 `runner.send_followup(session_id, message)`，复用现有 env strip 与超时管理）；可选封装 `--output-schema` 校验辅助 |
| `backend/src/work/proposals.rs` | ① `SessionExecutionReceipt` 增补可选字段 `worktree_path` 与轻摘要字段 `verification_state` / `verification_verdict` / `risk_tier`；② `persist_harvest` 在落盘后不再直接草率发最终通知，而是调用 `verify::enqueue_after_harvest`（当 `coding_loop.enabled == true` 时；关闭时 100% 保持原行为）；③ 支持「返工轮次再次收割」：`harvest_finished_sessions` 也检查 `verification_state == "waiting_session"` 的提案 |
| `backend/src/base/events/mod.rs` | 在 `reminders` 周期中调用非阻塞的 `verify::tick(root, dry)`（仅捞取到期任务派给后台 worker 或检查进行中状态，绝不长时间占用 `reminders` 进程） |
| `backend/src/data/projects.rs` | `ProjectRepo` 可选读取 `config/projects.yaml` 中的仓库级 `verify` 策略配置 |
| `backend/src/server/api.rs` | 挂载 `/api/proposals/:domain/:id/verification` 及相关操作路由 |

### 2.2 新增 `backend/src/engines/verify/` 目录结构与依赖方向

```
L4 编排入口   events/mod.rs · api.rs · proposals.rs（仅触发入队/读摘要）
                 │
                 ▼
L3 验证编排   verify/mod.rs        状态机推进、单提案文件锁、后台受控并发（cap=1..2）、预算墙
              verify/delivery.rs   证据报告 + PR 草稿 + 调 draft_compose 生成隔离回复草稿 + 通知
              verify/steward.rs    阻塞归因、失败指纹去重、熔断判定、经 runners::send_followup 回灌返工
                 │
                 ▼
L2 质检能力   verify/policy.rs     风险分级（T0–T3）、敏感路径匹配、仓库验证配置解析与投毒校验
              verify/git_snap.rs   真实 worktree_path 解析、diff 统计、脏区检查、变更路径列表
              verify/gates.rs      确定性命令沙箱执行、超时、脱敏与尾部日志提取
              verify/reviewer.rs   零上下文独立验收、JSON Schema 校验、T3 双步证伪去噪
                 │
                 ▼
L1 基础复用   runners · projects · merge_watch(git plumbing) · domain_guard · draft_compose
              · artifacts · brain::oneshot · runtime · util
```

**无环保证**：`verify/*` 只依赖 `L1` 与 `proposals` 的只读数据结构；`proposals` 仅在收割入口通知 `verify::enqueue`（或由 `events/mod.rs` 统一驱动 `proposals::harvest_finished_sessions` → `verify::tick`，彻底消除 `proposals ↔ verify` 双向依赖，**推荐采用 `events` 驱动的单向依赖**）。

---

## 3. 五大核心机制详设

### 3.1 真实 worktree 路径解析与脏工作区守卫（`verify/git_snap.rs`）

**现有代码缺口**：目前 `SessionExecutionReceipt.worktree` 存储的是基线引用（如 `origin/main`），而不是 git worktree 的本地目录路径。验证器若直接在主仓库路径 `repo_path` 跑命令，会测错分支甚至污染主目录。

**解决方案**：
1. 在 `git_snap::resolve_worktree_path(root, repo_path, branch)` 中运行：
   `git -C <repo_path> worktree list --porcelain`（复用 `merge_watch` 的非交互安全 env：`GIT_TERMINAL_PROMPT=0`、`GIT_NO_LAZY_FETCH=1`）。
2. 按 `branch refs/heads/<branch>` 精确匹配对应 `worktree <abs_path>`，校验其真实目录存在且包含 `.git` 文件/目录，写入 `receipt.worktree_path`。
3. 若会话未开 worktree（`use_worktree == false`），仅允许在当前 HEAD 与 `receipt.branch` 匹配时继续，否则拒绝执行并报错（防止验证期间主仓库被主人切去其他分支）。
4. **快照采集内容**：
   - `base_sha` / `head_sha`（继承并兜底补全 `proposals::pin_session_shas`）；
   - `committed_files`: `git diff --numstat <base_sha>..<head_sha>`；
   - `dirty_files`: `git status --porcelain`（区分未提交改动与未追踪文件）；
   - `total_files`、`insertions`、`deletions`、`diff_hash`（用于识别返工前后是否真有代码变化）。
5. **三类边界分支处理**：
   - **0 committed 且 0 dirty**：判定为 `T0`（纯排查/调研会话），跳过门禁与代码审计，直接输出排查报告包；
   - **有 dirty 文件（未提交改动）**：
     - 如果只有未提交改动但无 commit：在门禁前先记录警告；若开启返工，可要求原任务会话整理提交，或仅在门禁阶段于当前 worktree 实测并在报告中显著标红「存在未提交改动」；
   - **分支已删除 / worktree 已被清理**：直接记 `error`（原因：工作树已不存在），不做猜测性验证。

### 3.2 风险分级与策略声明（`verify/policy.rs`）

#### 四级风险定级规则

| 级别 | 触发条件 | 确定性门禁 | 独立验收 | 对抗式代码审计 | 交付包要求 |
|---|---|---|---|---|---|
| **T0** | 无代码改动（纯排查/方案调研） | 跳过 | 跳过（可选校验是否漏答原问题） | 跳过 | 排查结论 + 证据引用 |
| **T1** | ≤ 3 文件、≤ 120 变更行、仅命中文档/测试/纯样式或常规小修、且**不命中任何敏感路径** | 必跑 | 轻量核对（Spec 一致性） | 跳过 | 精简验收卡 + PR/回复草稿 |
| **T2** | 常规业务代码改动（不满足 T1 且未触及 T3） | 必跑 | 完整零上下文实测验收 | 跳过 | 完整证据卡 + PR/回复草稿 |
| **T3** | 满足任一：① 触及敏感路径；② > 15 文件或 > 600 变更行；③ 修改了仓库自身构建/测试脚本或 CI 配置；④ 仓库策略强制 `min_tier: T3` | 必跑（脚本被改动时先暂停等主人确认） | 完整零上下文实测验收 | **必跑双步对抗审计（找问题 + 证伪去噪）** | 强制标红高危变更点、回滚方案与未测盲区 |

#### 默认敏感路径模式（可按仓库覆盖扩展）

- 鉴权与权限：`**/auth/**`, `**/*permission*`, `**/*policy*`, `**/*guard*`, `**/domain_guard*`
- 资金与计费：`**/billing/**`, `**/payment/**`, `**/*pricing*`, `**/*quota*`
- 数据结构与迁移：`**/migrations/**`, `**/schema*`, `**/*.sql`
- 跨服务契约：`**/contracts/**`, `**/proto/**`, `**/openapi*`
- 部署、安全与门禁脚本：`.github/**`, `.gitlab-ci*`, `**/deploy/**`, `**/k8s/**`, `Dockerfile*`, `scripts/check*`, `package.json`, `Cargo.toml`

#### 仓库级配置与防投毒规则

门禁命令与策略按以下优先级解析，**宿主侧配置永远高于仓库内文件**：

1. **宿主配置 `config/projects.yaml`**（最高信任，由主人维护）：
   ```yaml
   domains:
     work:
       active_projects:
         - name: "service-a"
           path: "~/code/service-a"
           keywords: ["service-a", "auth"]
           verify:
             min_tier: "T2"
             require_design_first: false
             sensitive_paths: ["src/auth/**", "db/migrations/**"]
             gates:
               - name: "check"
                 cmd: ["./scripts/check.sh"]
                 timeout_secs: 240
             e2e_hint: "如需界面验证，可在本地起 dev 服务并附截图"
   ```
2. **自动探测（仅当 `allow_auto_detect: true` 且未显式配置 `gates` 时）**：
   - 只允许匹配内置只读安全预设，绝不执行仓库内任意自定义 shell：
     - 含 `Cargo.toml`：`cargo test --no-fail-fast`（带超时）
     - 含 `package.json`：仅在 `scripts` 存在 `typecheck` / `test` / `lint` 时映射为对应 `pnpm/npm run`（且检查 `package.json` 未被本次 diff 修改）
     - 含 `scripts/check.sh`：仅当该脚本未被本次 diff 修改时执行
3. **脚本变更熔断（防门禁投毒）**：
   - 如果本次 diff 修改了即将执行的门禁脚本（如 `scripts/check.sh`、`package.json`、`Makefile`、`Cargo.toml` 中的 build script），**暂停自动执行该命令**，直接升级为 `T3` 并提示主人核对脚本 diff 后手动点击「信任并运行门禁」。

### 3.3 确定性工程门禁（`verify/gates.rs`）

- **执行环境**：
  - `cwd` = 校验后的 `worktree_path`；
  - 清除敏感环境变量（复用 `runners::strip_runner_env` + 常见凭据变量前缀 `*TOKEN*`, `*SECRET*`, `*API_KEY*`, `*COOKIE*`, `AWS_*`, `LARK_*`, `WX_*`）；
  - 禁用交互式提示（`CI=true`, `GIT_TERMINAL_PROMPT=0`）；
  - 通过 argv 数组直调（`Command::new(&cmd[0]).args(&cmd[1..])`），**禁止拼接 `sh -c`** 以杜绝命令注入。
- **超时与日志治理**：
  - 单条门禁默认超时 `180s`，总门禁预算 `420s`；
  - 输出统一经 `providers::redact_secrets` 脱敏；
  - 保留「首 20 行 + 末 80 行」（总计 ≤ 6KB）写入结果，完整原始日志落临时/状态目录供按需展开。
- **结构化产物**：
  ```json
  {
    "name": "cargo-test",
    "cmd": ["cargo", "test"],
    "exit_code": 0,
    "duration_ms": 14230,
    "passed": true,
    "timed_out": false,
    "summary": "42 passed; 0 failed",
    "tail_log": "..."
  }
  ```

### 3.4 零上下文独立验收与双步对抗审计（`verify/reviewer.rs`）

> **已于 2026-12-15 移除（主人决定）**：`verify/reviewer.rs`、`review_agent` / `review_refute` / `review_general` 提示词、`coding_loop.reviewer` 与 `max_llm_calls` 一并删除；改为会话自检 + 确定性门禁 + 会话总结，见 §9。本节保留为历史设计。

#### 为什么必须「零上下文」且「证据驱动」

原 任务会话里沉淀了实现过程中的所有假设与妥协，同一上下文复审极易出现「自己说服自己」。独立验收采用**全新只读会话**，不传实现聊天记录，只喂四类一手信息：

1. **任务规格**：待办标题、细节、经过不可信边界包裹（`<<<UNTRUSTED_INPUT_BEGIN>>>` … `<<<UNTRUSTED_INPUT_END>>>`）的原始问题摘要；
2. **仓库规范**：仅摘录目标仓库根目录下 `AGENTS.md` / `CLAUDE.md` 的硬性规则（按字节预算截断）；
3. **变更与门禁实据**：`base_sha..head_sha` 的改动文件清单、可控体积的统一 Diff（超大文件/锁文件自动跳过并注明）、阶段 3 门禁的真实退出码与摘要；
4. **实测指令**：要求验收者在只读前提下，明确逐项对照原始需求、检查边界条件与异常路径，并显式区分「已通过实测确认」与「仅通过代码阅读推断 / 尚未在运行环境验证」。

#### 运行载体（两种模式可选，见 §8 决策 1）

- **模式 R1（默认轻量）：独立 `agy` 只读会话**
  - 复用 Zeno 大脑（`agy`），但与 `oneshot::run_sandboxed` 不同：允许只读读取当前 `worktree_path` 内的文件（通过 `scope_paths` 严格锁死在单一 `worktree_path` 内），`deny` 所有 `write_file(*)`、`mcp(*)`、网络与破坏性 shell 命令；
  - 零额外多 provider 配置成本，适合 M2 首发。
- **模式 R2（进阶跨模型）：独立只读 任务会话或指定跨模型 `agy`**
  - 若实现模型是模型 A（如 Codex / Claude），验收可配置为模型 B（如另一厂商模型），减少同源盲区；
  - 利用 `runner.start_session(...)` 直接获取强约束结构化输出。

#### 结构化输出 Schema（Verdict）

```json
{
  "verdict": "pass | pass_with_notes | block",
  "confidence": 0.0,
  "spec_checks": [
    { "requirement": "需求要点", "status": "met | partial | missing", "evidence": "文件:行号 或 门禁/测试名" }
  ],
  "verified_claims": ["已通过门禁或实跑确认的结论"],
  "unverified_gaps": ["未能在本地实测的盲区，如线上鉴权、真实前端视觉效果"],
  "blocking_issues": [
    {
      "id": "B1",
      "category": "bug | security | spec_gap | regression | policy",
      "severity": "critical | high",
      "file": "src/foo.rs",
      "line": 142,
      "title": "简明问题标题",
      "evidence": "具体触发路径或错误行为",
      "fix_hint": "最小修复方向"
    }
  ],
  "advisory_notes": ["最多 3 条非阻塞提醒，禁止纯代码风格挑刺"]
}
```

#### T3 高危级专属：双步证伪去噪（Anti-Noise）

仅在风险等级为 `T3` 且初审产出 `blocking_issues` 非空时执行第二步（一次廉价的独立单发校验）：
- 将初审提出的每条 `blocking_issue` + 对应文件上下文喂给证伪提示词；
- 要求回答三个硬问题：**① 该执行路径是否真实可达？② 上游调用方或类型系统是否已经挡住了该情况？③ 能否给出一个具体的失败输入或攻击场景？**
- 无法证实的条目自动降级到 `advisory_notes` 或丢弃；**如果全部阻塞项被证伪，总结论自动翻转为 `pass_with_notes`**。
- 目的：宁可少报 3 条无关紧要的建议，也不让 1 条误报消耗主人的注意力与信任。

### 3.5 限次自动返工与熔断护栏（`verify/steward.rs`）

当阶段 3 门禁失败或阶段 4 给出 `block` 时：

1. **两种运行模式**：
   - **`advisory`（默认灰度模式）**：不自动发回会话，而是把失败门禁日志与经证伪后的阻塞清单整理好，直接呈现在控制台和飞书卡片，提供「一键发回会话返工」按钮；
   - **`active`（自动返工模式）**：按策略自动把结构化返工单通过 `runner.send_followup(session_id, message)` 发回**原 任务会话**（复用原上下文和同一个 worktree）。
2. **结构化返工单模板**（精简、无情绪、带硬红线）：
   - 轮次编号（如 `返工第 1/2 轮`）；
   - 失败门禁列表（命令、退出码、脱敏尾部错误）；
   - 经证伪的阻塞项（`file:line` + 触发路径 + 最小修复方向）；
   - 硬约束：只修复上述阻塞项；不得顺手重构无关代码；修完后自行复跑失败命令并提交到当前 worktree 分支；严禁 `git push` / 合并 / 部署 / 发外部消息。
3. **四道硬熔断护栏（任一命中立即停手并升级给主人 `escalated`）**：
   - **轮次上限**：`round >= max_fix_rounds`（默认 2，硬顶 3）；
   - **同错熔断**：计算失败指纹 `sha256(failed_gate_names + normalized_error_signature + blocking_file_keys)`，连续两轮指纹相同说明原会话已卡死，立即停止；
   - **扩散熔断**：单次返工导致变更文件数净增 > 10 个，或新触及此前未触及的敏感路径（导致风险等级跃升至 T3），暂停自动返工交主人确认；
   - **时间与预算墙**：单提案验证 + 返工累计耗时 > 25 分钟，或验证模型调用次数 > 6 次，立即收口并输出当前最新证据。

### 3.6 交付包组装与分阶段对外动作（`verify/delivery.rs`）

验证终态进入 `ready`（含 `passed`、`passed_with_notes`、`skipped_no_diff`）或 `blocked`/`escalated` 时，统一生成交付包：

1. **一页验收报告**（同步追加到 `state/artifacts/<domain>/<todo_id>.json`，`kind: "verification_report"`）：
   - 结论行：`[通过 / 有提醒可放行 / 阻塞需拍板] · 风险 T2 · 返工 1/2 轮 · 耗时 3m12s`
   - 确定性门禁表（每条命令退出码与耗时）
   - 需求核对与实测证据（**强制分列「已验证」与「未验证盲区」**）
   - 若有 `advisory_notes` 或阻塞项，附精确 `file:line`
2. **PR / MR 草稿**（仅在有代码改动且验收通过时生成，存于交付包内，**不自动推送、不自动创建**）：
   - 标题、分支、目标基线、改动摘要、关联 Todo/Issue、门禁实测证据、风险与回滚说明。
3. **分阶段对外回复草稿**（仅当关联了原待办与来源消息、且验收通过时生成）：
   - 严格调用现有 `draft_compose::compose_isolated`，只传入当前目标域信息，经 `domain_guard` 双检；
   - **口径硬约束**：尚未合并/发布前，草稿只能写「已定位并完成修复代码与本地验证，待合并发布后同步」；绝不允许替尚未发生的部署宣称「已上线」；
   - 等主人合并后，由现有 `merge_watch.rs` 检测到合入默认分支，再提醒主人闭环待办并可一键生成二段「已合并/上线」同步草稿。

---

## 4. 前置分诊调研与高危先审设计（M4 可选增强）

为从源头减少「需求模糊导致写错重来」，在派发给任务会话 之前增加两项轻量前置开关（不强行拦截所有任务）：

1. ~~**轻量只读分诊（Pre-Dispatch Triage）**~~：**已于 2026-12-15 移除**（主人决定）。任务会话自己会定位代码，预定位按钮、后台 worker、`POST …/predispatch[/clarify]` 接口、`predispatch_timeout_secs` 与卡片 `payload.context_files` 一并删除；旧卡片照常加载，残留的 `predispatch` 结果不再显示，下次保存卡片时丢弃。
2. **高危先审设计（`require_design_first`）**：
   - 对仓库配置开启该项、或主人在起草卡片时勾选的任务，会话首轮 prompt 明确要求「只输出 1 页设计方案与改动清单，先不要改代码，等待下一步确认」；
   - 首轮结束后走 `T0` 渠道把设计方案呈给主人，主人点击「批准方案并开始实现」后，Zeno 通过 `runner.send_followup` 下发「方案已批准，请按方案实现并跑测试」。

---

## 5. 数据模型、配置与接口设计

### 5.1 持久化结构：`state/verifications/<domain>/<proposal_id>.json`

每提案独立文件 + 独立文件锁 `verify-<domain>-<proposal_id>.lock`，最多保留每域最近 80 条（随提案清理策略同步回收）：

```json
{
  "proposal_id": "p_...",
  "domain": "work",
  "todo_id": "t_...",
  "repo_name": "service-a",
  "repo_path": "/abs/path/to/service-a",
  "worktree_path": "/abs/path/to/worktree",
  "branch": "zeno/fix-auth-timeout",
  "thread_id": "thr_...",
  "mode": "advisory",
  "state": "ready",
  "risk_tier": "T2",
  "risk_reasons": ["modified 4 files (+85/-22)"],
  "current_round": 1,
  "max_fix_rounds": 2,
  "budget_started_at": "2026-12-09T20:30:00+09:00",
  "llm_calls": 1,
  "rounds": [
    {
      "round": 1,
      "started_at": "...",
      "finished_at": "...",
      "base_sha": "abc1234...",
      "head_sha": "def5678...",
      "diff_hash": "...",
      "dirty_files": [],
      "gates": [],
      "review": { "verdict": "pass_with_notes", "...": "..." },
      "failure_fingerprint": null,
      "fix_dispatched_at": null
    }
  ],
  "delivery": {
    "summary_markdown": "...",
    "pr_draft": { "title": "...", "base": "origin/main", "head": "zeno/fix-auth-timeout", "body": "..." },
    "reply_draft_id": "od_..."
  },
  "updated_at": "2026-12-09T20:33:12+09:00"
}
```

### 5.2 全局配置：`config/events.json` 新增 `coding_loop`

```json
{
  "coding_loop": {
    "enabled": false,
    "mode": "advisory",
    "domains": ["*"],
    "exclude_domains": [],
    "max_concurrent": 1,
    "max_fix_rounds": 2,
    "budget_minutes": 25,
    "max_llm_calls": 6,
    "gate_timeout_secs": 180,
    "total_gate_timeout_secs": 420,
    "allow_auto_detect_gates": true,
    "reviewer": {
      "engine": "readonly",
      "model": "",
      "effort": "medium",
      "cross_model_for_t3": true
    },
    "notify_on_harvest": false,
    "auto_draft_reply": true,
    "repos": ["/abs/path/to/pilot-repo"]
  }
}
```

> 默认 `enabled: false`、`mode: "advisory"`，确保合入代码后零副作用，待试点仓库验证稳定后按域逐步开启。

**试点仓库 `repos`（2026-12-11 新增）**：键**缺省 ⇒ 全部仓库**；给出数组 ⇒ 只有列出的仓库参与自动工作；**空数组 ⇒ 一个都不跑**。路径存为规范化绝对路径（展开 `~`、解析软链），比较时两侧都规范化。判定入口 `verify::config::repo_allowed` / `auto_enabled_for_repo`，在以下各处生效：收割后自动入队（`enqueue_after_harvest`、`tick` 兜底入队、`verify_deferred` 与静默收割判断）、worker 出队执行时复核（`trigger=auto` 的首轮若已出范围则删除记录、清空回执摘要并补发原「任务会话已完成」通知）、每次自动返工前复核（`settle_blocked`）。控制台「运行验收」等主人手动触发不受限制。

**控制台编辑**：设置 →「编码闭环」面板通过 `GET/POST /api/coding-loop/config` 读写 `coding_loop`，只暴露 `enabled`、`domains`、`exclude_domains`、`repos`、`max_fix_rounds`、`budget_minutes`、`max_llm_calls`、`reviewer.effort`、`notify_on_harvest`、`auto_draft_reply`；全局 `mode` 实际不生效（自动返工按仓库 `verify.mode`），不暴露。写入规则：
- 乐观锁：`version` 为 `coding_loop` 子树（键排序后）的哈希，不一致返回 409；
- 校验不夹取：越界、类型错误、未知域、未知字段、非法 effort 一律 400 并给出可读错误；
- 只合并已知键：保留 `_comment`、未暴露键与 `reviewer` 其余字段；`repos: null` 删除该键（回到全部仓库）；
- `events-config.lock` + `state/backups/events-*.json` 备份后重读再写；文件存在但不是合法 JSON 对象时拒绝写入（422），绝不覆盖。`POST /api/schedules` 同样遵守这一条。

### 5.3 HTTP API 与控制台交互

| 方法与路径 | 用途 |
|---|---|
| `GET /api/proposals/:domain/:id/verification` | 查询完整验证记录、各轮门禁日志、验收结论与交付包 |
| `POST /api/proposals/:domain/:id/verify` | 手动触发或重跑验收（支持传入 `trust_modified_scripts: true` 用于主人确认脚本变更后放行门禁） |
| `POST /api/proposals/:domain/:id/fix` | 将当前阻塞清单发回原 任务会话返工（`advisory` 模式一键返工，或 `escalated` 后主人追加指令继续） |
| `POST /api/proposals/:domain/:id/verification/dismiss` | 主人显式忽略非阻断告警/人工接管，直接生成交付包 |
| `GET /api/coding-loop/config?domain=` | 读取可编辑的 `coding_loop` 字段、`version`、取值范围与仓库列表（含所属域、是否开启自动返工；`domain` 为空或 `all` 时列出全部域） |
| `POST /api/coding-loop/config` | `{patch, version}` 合并保存，规则见 §5.2 |

**控制台与飞书卡片升级**：
- 在 任务会话卡片下方新增「质检与交付」折叠区：顶部状态胶囊（`门禁 2/2 通过 · 验收通过 · 风险 T2`）+ 分栏查看「实测证据 / 阻塞与提醒 / PR 草稿 / 回复草稿」+ 一键动作按钮；
- 飞书推送卡片保持精炼（先结论、风险等级、门禁结果、未测盲区），避免刷屏。

---

## 6. 安全边界、域隔离与红线核对

| 风险面 | 防护措施 |
|---|---|
| **严格域串域** | 验证器只绑定单一 `domain`；仓库路径必须通过 `projects::resolve_allowed_repo(root, domain, ...)`；回复草稿强制经 `draft_compose::compose_isolated` 与 `domain_guard::enforce` 出入双检 |
| **门禁脚本投毒** | 宿主 `config/projects.yaml` 优先级最高；仓库内脚本若在本次 diff 中被修改，自动升级 `T3` 并暂停自动执行，需主人显式确认后才可运行 |
| **Prompt 注入（消息/代码/日志）** | 原始消息、门禁 stderr/stdout、diff 中的注释全部置于不可信数据边界内；独立验收会话强制只读且无网络/发消息/git push 工具权限 |
| **凭据泄露** | 门禁执行器剥离 Token/Secret 环境变量；门禁日志、验收结论、交付包全部经过 `providers::redact_secrets` 才落盘或推送 |
| **越权外部写操作** | 架构上不提供自动 `git push`、自动建 PR/MR、自动合并、自动发微信/飞书的代码路径；所有对外动作止步于草稿或本地分支 |
| **资源耗尽与死循环** | 后台并发默认 `1`（最大 `2`）；独立单提案锁；四道熔断（轮次、同错指纹、改动扩散、25 分钟总预算墙） |
| **心跳阻塞** | `reminders` 每 2 分钟仅做轻量入队与状态回收，实际门禁/验收在独立受控后台线程执行，绝不阻塞提醒与同步 |

---

## 7. 分期落地路线（M1 → M4）

| 里程碑 | 核心交付 | 验收标准 | 预计工作量 |
|---|---|---|---|
| **M1：确定性门禁与真实快照** | `worktree_path` 解析、`verify/{mod,git_snap,policy,gates}.rs`、非阻塞异步执行、`GET/POST verification` API、控制台与飞书门禁结果卡片（`mode: advisory`） | 在 2 个试点仓库实跑 1 周：能准确识别 0 diff / dirty tree / 门禁失败，不阻塞 `reminders`，误报率为 0 | 小～中 |
| **M2：零上下文独立验收与交付包** | `verify/{reviewer,delivery}.rs`、`runners::send_followup`、结构化 Verdict 校验、T3 双步证伪、PR 草稿 + 隔离回复草稿、控制台「一键发回会话返工」按钮 | 连续 10 个真实任务实跑，记录独立验收抓出的真实缺陷数与误报率，调优提示词与敏感路径规则 | 中 |
| **M3：限次自动返工与可观测体检** | `verify/steward.rs`（`mode: active` + 四道熔断）、验证指标写入状态（首轮通过率、返工收敛率、误报率、均耗）并接入周报体检 | 故意构造 3 类失败样例（编译错、单测错、死循环错）验证：前两类 1–2 轮收敛，第三类触发同错熔断并准确升级 | 中 |
| **M4：前置分诊与高危先审设计** | ~~`auto_triage` / 详情页轻量只读定位（`ready` vs `needs_clarification`）~~（2026-12-15 移除，见 §4）、`require_design_first` 两段式执行 | 对模糊需求能先产出反问草稿而非盲开代码；高危改造可先审设计再放行编码 | 小～中 |

---

## 8. 拍板决策记录（2026-12-09 已确认）

主人已确认采用 **M1 + M2 合并首期落地**，并沿用以下 5 项默认策略：

| # | 决策项 | 已确认策略 | 备选项（留待 M3/后续调整） |
|---|---|---|---|
| 1 | **独立验收引擎（M2）** | 默认 `agy` 只读会话（零额外配置，复用现大脑）；`T3` 高危支持配置跨模型覆盖 | 统一用 独立只读验证会话并强制跨模型 |
| 2 | **自动返工上线节奏** | 首期（M1+M2）以 `advisory` 模式运行（出报告 + 控制台一键发回会话返工按钮）观察 1–2 周；M3 再按仓开启 `active` 自动返工 | 门禁失败直接自动返工 1 轮 |
| 3 | **仓库门禁命令来源** | 优先读取 `config/projects.yaml` 显式登记 + 未登记仓库允许安全白名单探测（`Cargo.toml` / 未改动的 `scripts/check.sh` / 未改动的 `package.json`） | 仅执行 `config/projects.yaml` 显式登记命令 |
| 4 | **通知节奏** | 开启闭环后，任务会话完工先静默进入验收，验收出结论后再发一条完整结构化卡片（减少打扰）；关闭闭环时完全保持原有通知行为 | 完工先推一条轻通知，验收完再补推结论卡 |
| 5 | **首期启用策略** | 代码合入默认 `coding_loop.enabled: false`，支持随时在控制台手动点击「运行验收」按需体验，待试点 1–2 个仓库稳定后再开启自动触发 | 全量域默认自动开启 |

---

## 9. 2026-12-15 修订：移除 AI 独立验收（主人决定）

**动机**：零上下文审查员没有实现上下文，噪声大（误报、空泛的「未验证盲区」），每张卡多一次模型调用，主人仍要自己读结论；任务会话本身更清楚做了什么。主人决定：代码与非代码卡片都不再做 AI 独立验收，Zeno 不再判断验收项；页面展示**会话自己的总结**；减少噪声。

1. **会话自检（派发提示词）**：`task_session::closing_sections` 在硬性规则之后追加「收尾自检」：停止前逐条对照验收清单；代码卡有改动时运行仓库检查命令（批准时由 `verify::policy::check_commands` 算出：`projects.yaml` 的 `verify.gates`，否则在允许自动探测时用安全预设；已知时逐条列出），失败就修复重跑；最终回复以逐项 ✅ / ❌ / ⚠️ + 一句说明的清单结尾。非代码卡把同样的清单写进 `DELIVERY.md` 末尾「逐项自检」一节。
2. **确定性结论**（`delivery::conclusion`）：`pass`（至少一条门禁运行且全部通过、无暂停、无门禁说明）/ `pass_with_notes`（有未得出结论或经信任后运行的门禁等）/ `unverified`（新增：门禁被暂停、缺失或都没得出结论；标签「未核实：门禁未运行」）/ `no_diff` / `unverifiable` / `blocked` / `escalated` / `dismissed` / `error`。门禁通过后直接进 `building_delivery` → `ready`；不再写 `running_review` / `passed` / `passed_with_notes`（旧记录若停在前者，按中断恢复为 `error`）。「验收期间工作树变化」保护保留：门禁后取基线，组装交付包前复核。
3. **暂停的门禁是提醒、不是阻塞**：脚本被本次改动修改的门禁暂停后，若其余门禁没有失败，结论 `ready` + `unverified`；「信任并运行」照旧重跑。全自动卡片 `ready` 仍等待主人确认，`unverified` 的通知带「未核实」，不会被当成已核实。
4. **会话总结**：收割与返工收割把会话最后一条消息（完整、脱敏、上限 8000 字，超出加「…」）写到 `state/proposals/<域>/<id>.summary.md`（`receipt.result_summary` 仍是 360 字短摘要）。超长时保留开头约 1500 字 + `\n…\n` + 结尾约 6400 字（自检清单在结尾；`util::clip_middle`，PR 草稿 3000 字同理）。验收记录新增 `session_summary {source: session | delivery_md, text}`，每轮刷新；非代码卡优先用 `DELIVERY.md`。报告与 PR 草稿中的「独立验收」段落换成「会话总结（会话自述，未经 Zeno 核实）」段落，正文逐行以 `> ` 引用，会话文本里的标题、表格、「结论」行无法冒充报告内容。新一轮验收入队（重跑、信任并运行、返工）或 `error` 时清空上一轮交付包，回执的 `verification_verdict` 不会残留旧结论。问 Zeno 聚焦待办时带入的最新产出物（可能是验收报告 / 会话结果）用 UNTRUSTED 标记隔离。
5. **返工单**：只列失败门禁（日志按不可信数据隔离）+ 主人说明 + 硬性规则，抬头改为「上一轮门禁检查未通过」（无失败门禁时为「主人发回返工」）。失败指纹只取门禁（非代码卡另加硬失败代码）。非代码卡：缺少 `DELIVERY.md`、声称已执行对外动作两项确定性硬失败 ⇒ `blocked`，其余 ⇒ `ready`；返工单列出这些硬失败。
6. **预算只剩时间**：`budget_minutes` 是唯一预算墙；`max_llm_calls` 与 `reviewer` 从配置与设置接口移除（旧控制台仍可提交，接受后丢弃）。记录里的 `llm_calls` 保留，只统计回复草稿的模型调用。指标去掉误报代理（证伪驳回占比）及周报对应一行；`unverified` 计入首轮总数但不算通过。
7. **失败会话不自动质检**：回执 `session_status` 为 `failed` / `cancelled` 时，收割不再排队验收（`verify_deferred=false`，照常发普通完工通知），自动入队、兜底与任务组等待均跳过，非手动触发的运行以 `error` 结束；主人可能已在执行器里续跑，手动 `POST …/verify` 照常执行。返工轮的会话失败（派单后快照为 failed / cancelled）直接以 `error` 结束并写明原因，不再等 12 小时超时。
8. **diff 基线 = 会话分支的真实起点**：不论执行器从哪个检出建的工作树，基线取 `refs/heads/<分支>` 最早一条 reflog（工作树共享主仓库 `logs/refs`；须仍是分支顶端的祖先），否则 `merge-base(base_ref, 分支)`，再否则沿用旧值（`merge_watch::branch_fork_point`）。第一轮验收记录基线后固定，返工轮沿用；批准时钉住的错误 `base_sha` 仅在第一轮之前纠正（同时改写回执）。实际起点与批准时 `rev_parse(base_ref)` 不一致时，在 `risk_reasons` 加一条「会话实际起点 <短哈希> 与要求的 <base_ref> 不一致（执行器可能从当前检出分支建的工作树），改动按实际起点统计」（记录字段 `base_note`）。收割时若尚未钉住基线，也用同一规则。

