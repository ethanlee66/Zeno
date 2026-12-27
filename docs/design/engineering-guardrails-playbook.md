# Engineering Guardrails Playbook（单仓移植清单）

> **English summary:** A concise 4-step rollout checklist distilled from Zeno for equipping any code repository with deterministic static gates, a user-centric feature map, an isolated runtime verification script, and three lean repo-local engineering skills (`verify-*`, `correct`, `no-prose`).

> 状态：**已落地样板（Zeno 参考实现）**。
> 本文件不含任何凭据、私有路径或个人数据，可直接复制到其他代码仓库按步执行。

---

## 核心理念

给 AI Coding Agent 与人类协作者建立可靠护栏的顺序，不是先写几百行文字规范，而是按 **「静态硬门禁 → 功能地图 → 隔离运行时闭环 → 精简工程 Skill」** 四步推进：能用架构、类型、Lint、CI 和自动化测试拦截的，绝不留给文档口头约定。

---

## 跨仓 4 步移植清单

按以下顺序在目标仓库逐项落地，每完成一步即在本地跑通验证。

### 第 1 步：补齐静态门禁与 CI 阻断

**目标**：把高频机械错误（类型、Lint、i18n 硬编码、UI 禁用控件/字号、敏感信息泄漏）变成确定性脚本并接入 CI。

**执行动作**：
1. 盘点当前仓库已有构建/测试命令与重复踩坑项（如 `clippy -D warnings`、`tsc -b`、ESLint/Stylelint、i18n 扫描、隐私/导出扫描）。
2. 将「文字规则中可正则或 AST 检测的条目」抽成零依赖或轻量检查脚本（参考 Zeno：`web/scripts/check-i18n.mjs`、`scripts/check-guardrails.mjs`）。
3. 将检查命令接入 CI 工作流（如 `.github/workflows/ci.yml`），确保 PR 合并前自动拦截。
4. 删除规则文档中已被静态检查覆盖的重复段落，只保留命令入口。

**完成标准**：
- [ ] 单条命令可在本地复现全部静态检查并在违规时返回非零退出码。
- [ ] CI 已运行对应检查，且当前主干 100% 通过。

---

### 第 2 步：从真实用户视角编写功能地图（`docs/feature-map.md`）

**目标**：给 Agent 和评审者提供一份与源码对齐的「核心用户路径清单」，避免改动时只看局部代码、漏测关联路径。

**执行动作**：
1. 列出产品 5–8 条核心端到端用户路径（如首次引导、核心工作台、对话/检索、关键设置、审批/执行流、运行状态与告警），按真实用户操作而不是内部目录结构组织。
2. 每条路径统一写清三项：
   - **入口**：URL、导航位置、快捷键或触发条件；
   - **预期行为**：用户可见结果与关键安全/隔离不变量；
   - **验证锚点**：核心源码文件、只读或交互 API 端点、关键 DOM/状态断言。
3. 将其作为活文档维护：新增路径、改入口或改契约时同步更新。

**完成标准**：
- [ ] `docs/feature-map.md` 覆盖全部核心用户路径，每条路径均有明确入口、预期行为与验证锚点。
- [ ] 文中所有文件路径与 API 路由均经真实代码核对，无过时占位。

---

### 第 3 步：落地隔离运行时验证脚本（`scripts/verify-runtime.mjs`）

**目标**：一条命令自动拉起隔离的本地运行实例并完成端到端探活，杜绝「编译通过就声称可用」以及「测试误碰真实用户数据」。

**执行动作**：
1. **二进制/构建产物复用**：优先复用已有构建产物（如 `target/release` 或 `target/debug`），找不到时输出明确构建命令并快速失败。
2. **强制环境隔离**：
   - 使用随机空闲 `127.0.0.1` 端口，避免与本机常驻服务冲突；
   - 使用 `mkdtemp` 临时目录隔离全部数据目录与 `TMPDIR`，配合 `--demo` / 合成测试夹具启动，**严禁读写任何真实用户数据目录**；
   - 若服务端暴露运行信息接口，主动断言其实际 `data_root` 落在本次临时目录内。
3. **核心探活断言**：
   - 校验首页 HTML 与关键静态资源返回 `200` 且结构完整；
   - 校验核心只读 API（健康检查、配置、域/工作区、主列表、状态/调度等）返回 `200` 且关键字段结构正确。
4. **可选无头浏览器巡检**：通过参数（如 `--browser` / `--browser=auto`）在具备 Playwright 时拉起无头浏览器，断言零 `console.error`、零 `pageerror`、零同源 `5xx`，并将截图输出到临时目录（可选 `--keep-screenshots` 供人工查看）。
5. **可靠回收**：无论正常结束、断言失败还是收到 `SIGINT`/`SIGTERM`，都必须终止子进程并删除临时目录。

**完成标准**：
- [ ] 实跑 `node scripts/verify-runtime.mjs` 全部检查通过，退出后无残留子进程与临时目录。
- [ ] 在缺少构建产物时报错信息清晰且直接给出修复命令。

---

### 第 4 步：沉淀 3 个精简仓库级工程 Skill（`.claude/skills/`）

**目标**：把验证闭环与持续治理固化为可按需加载的轻量 Skill，不污染常驻系统提示词。

**执行动作**：在目标仓库 `.claude/skills/` 下创建 3 个精简 `SKILL.md`（参考 Zeno 样板，按目标仓命令与路径替换）：
1. **`.claude/skills/verify-<project>/SKILL.md`**：指导 Agent 改动前后先查 `docs/feature-map.md`，按改动层跑静态/单元测试，再执行 `node scripts/verify-runtime.mjs`（前端改动加 `--browser=auto`），最后按「已验证 / 未验证 / 残余风险」交付真实证据。
2. **`.claude/skills/correct/SKILL.md`**：每次出现用户纠偏、线上 Bug 或 Review 返工后，严格按 **`架构 > 类型/Lint/CI > 测试 > 文档`** 优先级把教训下沉到最高杠杆的确定性防线。
3. **`.claude/skills/no-prose/SKILL.md`**：定期盘点 `CLAUDE.md`、`AGENTS.md` 与 Skill 文档中的口头规则，将可机检规则下沉为脚本/类型/测试，删掉过时与重复描述。

**完成标准**：
- [ ] 三个 Skill 均具备规范 YAML frontmatter（`name`、`description`），篇幅精炼（单文件约 40–70 行）、命令与路径均指向目标仓真实文件。
- [ ] 新增文档与脚本通过目标仓隐私/开源扫描，不含任何本机绝对路径、个人数据或私有敏感词。

---

## 移植速查表

| 步骤 | Zeno 参考产物 | 移植到新仓时需替换的内容 | 验收动作 |
|---|---|---|---|
| 1. 静态门禁 | `web/scripts/check-i18n.mjs`、`scripts/check-guardrails.mjs`、`.github/workflows/ci.yml` | 替换为新仓语言对应的 lint/typecheck/定制扫描脚本 | 本地跑通静态检查并接入 CI |
| 2. 功能地图 | `docs/feature-map.md` | 替换为新仓真实用户路径、组件入口与核心 API | 逐条对照源码核验路径与锚点 |
| 3. 运行时闭环 | `scripts/verify-runtime.mjs` | 替换启动命令、隔离环境变量、核心只读 API 与页面断言 | 实跑脚本并通过隔离与清理检查 |
| 4. 工程 Skill | `.claude/skills/{verify-zeno,correct,no-prose}/SKILL.md` | 重命名 `verify-<project>` 并更新对应检查命令与文档路径 | 触发演练并检查无隐私/过期引用 |

---

## 常见反模式（移植时避免）

- **在真实用户数据目录跑验证**：任何验证脚本必须强制使用临时目录 + 合成/演示数据，并断言未触碰真实配置目录。
- **把本可机检的规范写进大段文档**：每增一条口头规则前先问能否放进类型、Lint、静态脚本或单测。
- **验证脚本不清理子进程与临时目录**：必须监听 `SIGINT`/`SIGTERM` 并在 `finally` 中兜底回收，避免僵尸端口与磁盘泄漏。
- **功能地图脱离代码长期不更新**：把更新 `docs/feature-map.md` 作为新增核心路径 PR 的收尾检查项。
