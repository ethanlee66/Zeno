# Zeno Web UI Guidelines (`web/AGENTS.md`)

修改 `web/` 下任意页面、弹窗或组件时必须遵守以下 UI 与工程约定（Zeno 运行态手册位于 `templates/root/`，仓库开发指南见根目录 `CLAUDE.md`）。

## 1. 字号规范（严格 5 档）

全站字号令牌定义见 `web/src/index.css`，禁止新增 `text-[...px]` / `text-[...rem]`，所有文本落在以下 5 档（由 `check:ui` 强制校验）：

| Token | 大小 | 适用位置 |
|---|---|---|
| `text-xl` | 20px | 整页阅读主标题（简报 `h1`、详情页主标题、问 Zeno 欢迎标题） |
| `text-base` | 16px | 弹窗标题（`DialogTitle` / `ConfirmDialog`）、顶栏/品牌标题、简报「今日定调」 |
| `text-sm` | 14px | **所有表单输入框与文本域**、列表行标题、消息正文、详情正文、卡片/小节/设置项标题、主导航项 |
| `text-xs` | 12px | 按钮、Tab、下拉选择器、表单字段标签、分组小标题、时间戳、元信息、**辅助说明与校验报错**、Tooltip |
| `text-2xs` | 12px (行高 16px) | 紧凑行内徽标（`<Badge>`、域标签、P0/P1、状态胶囊）、`<Kbd>` 快捷键、数量角标与微头像字母 |

- 唯一例外：菜单栏面板（`src/tray`）顶部的待处理数量为 32px（`tray.css` 的 `.tray-count`）。
- 表单 `<Input>` / `<Textarea>` 保持 `text-sm`（极小 Popover 如 `ColorPicker` HEX 框除外）；可读提示与字段报错统一 `text-xs`。

## 2. 色彩、圆角与视觉克制

- **暖灰中性色体系**：统一使用 `stone-*` 与 `web/src/theme.css` 语义令牌（卡片默认 `rounded-xl border border-stone-200/90 bg-white`），不再引入 `slate-*` 或净增 `rounded-2xl`。
- **域色表达**：所有域色必须通过 `web/src/domains.tsx` 的 `domStyle(color)` + `DOM_CLS` 动态驱动，禁止硬编码域 ID 或域颜色；避免在大圆角卡片外侧直接加粗 `border-l-[3px]`，优先柔色色标点或轻量徽标。
- **信息去冗余**：不堆砌后端实现细节；同一弹窗/卡片不重复展示已呈现的标签与摘要；无未保存改动且无报错时不常驻禁用保存底栏。

## 3. 组件规范（禁止浏览器默认控件）

所有交互控件与弹窗必须复用 `web/src/components/ui/`（Radix UI + Tailwind），严禁回退到浏览器原生表单/弹窗（由 `check:ui` 强制校验）：

| 禁止使用（浏览器默认） | 必须替换为 |
|---|---|
| `<select>` | `Select`（选项 ≤ 3 且适合平铺时用 `SegmentedControl`） |
| `<input type="checkbox">` | `Checkbox`（开/关型布尔设置优先 `Switch`） |
| `<input type="radio">` | `SegmentedControl`、卡片式单选组或显式动作 `Button` |
| `<input type="date" \| "time" \| "datetime-local">` | `Calendar` / `TimePicker`（`ui/DateTimePicker.tsx`） |
| `<input type="color">` | `ColorPicker` |
| `<input type="range">` | 自定义滑块组件（参考 `ask/EffortSlider.tsx`）或 `SegmentedControl` |
| 独立原生 `<input>` / `<textarea>` | `Input` / `Textarea`（复合框内无边框行内输入例外） |
| `window.confirm()` / `alert()` / `prompt()` | `useConfirm()` / `ConfirmDialog`（破坏性操作加 `tone: "danger"`）、`sonner`（`onToast`） |
| 原生 `<dialog>` | `Dialog` / `DialogContent`（侧边抽屉用 `SheetContent`） |
| 按钮/图标上的原生 `title` 提示 | `Tooltip`（原生 `title` 仅用于被 `truncate` / `line-clamp` 截断的纯文本完整回显） |

- 按钮统一用 `Button`（内置 `loading` 态）；加载占位用 `Skeleton`，不散写纯文字「加载中…」。
- 缺少通用原语时先基于 Radix UI 封装进 `web/src/components/ui/` 并从 `ui/index.ts` 导出。

## 4. 浮层与弹窗层级（z-index）

1. `z-40`：侧边抽屉（`SheetContent`）
2. `z-50`：一级弹窗（默认 `DialogContent`）
3. `z-[60]`：叠加在一级弹窗之上的二级编辑弹窗（`overlayClassName="z-[60]"` 与 `className="z-[60] ..."`，不使用 `forceMount`，由 Radix `DismissableLayer` 保证 `Esc` 仅关最顶层）
4. `z-[65]`：`PopoverContent`（含 `ColorPicker`、下拉菜单）
5. `z-[80]`：`ConfirmDialog`（`AlertDialog` 二次确认框）
6. `z-[90]`：`Tooltip`

二级弹窗内跳转到外层其它 Tab 前务必先关闭二级弹窗。

## 5. Tailwind CSS v4 注意事项

- **禁止使用 `ring-inset`**（由 `check:ui` 强制校验）：Tailwind v4 中 `.ring-inset` 会覆盖 `--tw-ring-color` 为未定义的 `var(--inset)`，导致描边回退成 100% 不透明 `currentColor`。内描边请改用 `shadow-[inset_0_0_0_1px_...]` 或常规 `border`。
- 横向滚动容器同时使用 `overflow-x-auto` 与 `snap-x` 时，加 `scroll-px-*` 并将左右 padding 放在内部 `min-w-full w-max` 容器上；不要劫持纵向滚轮事件锁死 macOS 触控板滚动。

## 6. 规则 ↔ 自动门禁映射与验证

| 规则类别 | 约束方式 | 自动门禁 / 核验手段 |
|---|---|---|
| 任意像素/rem 字号（`text-[...px/rem]`） | 严格为 0 | `pnpm --dir web check:ui`（`arbitrary-font-size`） |
| 浏览器原生表单与弹窗控件 | 严格为 0 | `pnpm --dir web check:ui`（`native-controls`） |
| Tailwind v4 `ring-inset` 坑点 | 严格为 0 | `pnpm --dir web check:ui`（`ring-inset`） |
| 旧 `slate-*` 中性色 / `rounded-2xl` 扩散 | 棘轮基线（只降不升） | `pnpm --dir web check:ui`（`slate-palette` / `rounded-2xl`） |
| `useEffect(` 与裸计时器（`setTimeout`/`rAF`/`setInterval`）膨胀 | 棘轮基线（只降不升） | `pnpm --dir web check:ui`（`use-effect` / `raw-timers`） |
| `web/src/i18n` 外硬编码中文 | 严格为 0 | `pnpm --dir web check:i18n -- --max 0` |
| TypeScript 类型与生产构建产物 | 必须通过 | `pnpm --dir web build` |
| 字号语义分档、z-index 层级、信息去冗余、无障碍与暗色模式 | 人工核验 | Code Review / 真浏览器验收 |

`zeno-server` 直接托管 `web/dist`，每次改动前端后必须运行（CI 的 `web` job 同步执行这三项）：

```bash
pnpm --dir web check:ui
pnpm --dir web check:i18n -- --max 0
pnpm --dir web build
```

清理旧反例后若棘轮计数低于上限，请在同一 PR 中同步下调 `web/scripts/check-ui.mjs` 对应规则的 `max`。
