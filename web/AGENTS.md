# Zeno Web UI Guidelines (`web/AGENTS.md`)

修改 `web/` 下任意页面、弹窗或组件时必须遵守以下 UI 与工程约定（Zeno 巡检/分拣运行态手册位于 `templates/root/`，由 Zeno 写入数据目录；根目录 `CLAUDE.md` 是贡献者开发指南；前端开发规范统一维护在本文件）。

## 1. 字号规范（严格 5 档，禁止任意像素值）

全站字号定义见 `web/src/index.css`，**禁止新增任何 `text-[...px]` / `text-[...rem]` 任意字号写法**，所有文本必须落在以下 5 个 Token：

| Token | 大小 | 适用位置 |
|---|---|---|
| `text-xl` | 20px | 整页阅读主标题（简报 `h1`、详情页主标题、问 Zeno 欢迎标题） |
| `text-base` | 16px | 弹窗标题（`DialogTitle` / `ConfirmDialog`）、顶栏/品牌标题、简报「今日定调」 |
| `text-sm` | 14px | **所有表单输入框与文本域**、列表行标题、消息正文、详情正文、卡片/小节/设置项标题、主导航项 |
| `text-xs` | 12px | 按钮、Tab、下拉选择器、表单字段标签、分组小标题、时间戳、元信息、**辅助说明与校验报错**、Tooltip |
| `text-2xs` | 11px | **仅用于**紧凑行内徽标（`<Badge>`、域标签、P0/P1、状态胶囊）、`<Kbd>` 快捷键、数量角标与微头像字母 |

关键约束：
- **表单输入与文本域统一 `text-sm`（14px）**：不要把表单 `<Input>` / `<Textarea>` 覆写降级为 `text-xs`（极小 Popover 如 `ColorPicker` 的 HEX 框除外）。
- **可读的提示、说明、报错统一 `text-xs`（12px）**：不要把整句帮助文案或字段报错写成 `text-2xs`。

## 2. 色彩、圆角与视觉克制

- **暖灰中性色体系**：统一使用 `stone-*`（如页面底色 `#fafaf8` / `#f6f6f4`、卡片 `rounded-xl border border-stone-200/90 bg-white`、表头 `bg-stone-50/70`），新增或改造组件时不要继续引入旧的 `slate-*` 或 `rounded-2xl` 卡片壳。
- **域色表达**：所有域色必须通过 `web/src/domains.tsx` 的 `domStyle(color)` + `DOM_CLS` 动态驱动，禁止硬编码域 ID 或域颜色；避免在大圆角卡片外侧直接加粗 `border-l-[3px]`（会在圆角处弯曲变形），优先使用柔色色标点或轻量徽标。
- **信息去冗余**：
  - 不在页面上堆砌后端实现细节（如配置文件路径、乐观锁版本号机制、重复的草稿说明）。
  - 同一弹窗/卡片内不重复展示已在正文或 Tab 中清晰呈现的标签和摘要；绝大多数场景一致的派生字段默认跟随主字段，仅在确有差异或按需时展示。
  - 无未保存改动且无报错时，不要常驻灰置的禁用保存底栏。

## 3. 组件规范（禁止浏览器默认控件）

所有交互控件与弹窗必须复用 `web/src/components/ui/` 中的组件（基于 Radix UI + Tailwind 封装），**严禁使用浏览器原生表单控件、原生弹窗和未封装的临时样式**（目前全站已清零原生控件，新增代码不得回退）：

| 禁止使用（浏览器默认） | 必须替换为 |
|---|---|
| `<select>` | `Select`（选项 ≤ 3 且适合平铺切换时用 `SegmentedControl`） |
| `<input type="checkbox">` | `Checkbox`（开/关型布尔设置优先用 `Switch`） |
| `<input type="radio">` | `SegmentedControl`、卡片式单选组或显式动作 `Button` |
| `<input type="date" \| "time" \| "datetime-local">` | `Calendar` / `TimePicker`（`ui/DateTimePicker.tsx`） |
| `<input type="color">` | `ColorPicker` |
| `<input type="range">` | 自定义滑块组件（参考 `ask/EffortSlider.tsx`）或 `SegmentedControl` |
| 独立原生 `<input>` / `<textarea>` | `Input` / `Textarea`（仅复合框内无边框行内输入如标签添加器、对话 Composer 例外） |
| `window.confirm()` / `alert()` / `prompt()` | `useConfirm()` / `ConfirmDialog`（破坏性操作加 `tone: "danger"`）、`sonner` 提示（`onToast`） |
| 原生 `<dialog>` | `Dialog` / `DialogContent`（侧边抽屉用 `SheetContent`） |
| 按钮/图标上的原生 `title` 提示 | `Tooltip`（原生 `title` 仅用于被 `truncate` / `line-clamp` 截断的纯文本完整回显） |

补充约定：
- **按钮与状态**：统一使用 `Button`（`primary` / `secondary` / `ghost` / `soft` / `danger` / `danger-ghost`）及内置 `loading` 态；页面与列表加载占位用 `Skeleton`，不要散写纯文字「加载中…」。
- **新增通用原语**：如果现有 `web/src/components/ui/` 缺少某类控件，先基于 Radix UI 在 `ui/` 下封装统一原语并从 `ui/index.ts` 导出，不要在业务组件里退回原生 HTML 控件。

## 4. 浮层与弹窗层级（z-index）

修改或新增弹窗/抽屉/气泡时，严格遵守以下叠放顺序，避免遮挡或 `Esc` 误关外层：

1. `z-40`：侧边抽屉（`SheetContent`）
2. `z-50`：一级弹窗（`SettingsModal`、`QuickAddDialog` 等默认 `DialogContent`）
3. `z-[60]`：叠加在一级弹窗之上的二级编辑弹窗（通过 `DialogContent` 的 `overlayClassName="z-[60]"` 与 `className="z-[60] ..."` 设置，不使用 `forceMount`，由 Radix `DismissableLayer` 保证 `Esc` 仅关闭最顶层弹窗）
4. `z-[65]`：`PopoverContent`（含 `ColorPicker`、下拉菜单）
5. `z-[80]`：`ConfirmDialog`（`AlertDialog` 二次确认框）
6. `z-[90]`：`Tooltip`

若二级弹窗内提供跳转到外层其它 Tab 的入口（如跳转到「采集规则」），跳转前务必先关闭二级弹窗。

## 5. Tailwind CSS v4 注意事项

- **不要混用 `ring-inset` 与 `ring-<color>`**：当前 Tailwind v4 编译产物中 `.ring-inset` 会覆盖 `--tw-ring-color` 为未定义的 `var(--inset)`，导致描边回退成 100% 不透明的 `currentColor`（产生刺眼黑框或高饱和硬框）。需要内描边时请改用 `shadow-[inset_0_0_0_1px_...]` 或常规 `border`。
- 横向滚动容器（如时间轴）若同时使用 `overflow-x-auto` 与 `snap-x`，请加 `scroll-px-*`，并把左右内边距放在内部 `min-w-full w-max` 容器上，避免右端 padding 在滚动到底时被浏览器折叠；不要劫持纵向滚轮事件导致 macOS 触控板页面滚动被锁死。

## 6. 验证与构建

`zeno-server` 直接托管 `web/dist`，**每次改动前端后必须构建并确认通过**：

```bash
# 检查是否误引入任意像素字号（除 index.css 注释外应无输出）
rg -n "text-\[[0-9.]+px\]" web/src/

# 检查是否误引入浏览器原生控件或系统弹窗（应无输出）
rg -n '<select\b|<dialog\b|type="(checkbox|radio|date|time|datetime-local|color|range)"|window\.(confirm|alert|prompt)' web/src/

# TypeScript 类型检查 + Vite 生产构建
npm --prefix web run build
```
