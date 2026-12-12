// Shared widgets outside a feature area: rich text chips, model picker popover, beautiful-ui separators.
const misc = {
  /** Separator for spoken a11y labels joining several parts. */
  ariaSep: "，",
  toolChips: {
    showEarlier: (n: number) => `显示前面 ${n} 步`,
    showRecent: (n: number) => `只看最近 ${n} 步`,
  },
  richText: {
    revealMac: "在访达中定位",
    revealOther: "在文件夹中显示",
    openFailed: "打开文件失败",
    clickToOpen: (path: string) => `点击打开\n${path}`,
    openFile: (name: string) => `打开文件 ${name}`,
    viewContext: (id: string) => `查看消息上下文 · ${id}`,
    viewOriginal: (id: string) => `查看原文 ${id}`,
    original: "原文",
  },
  modelPicker: {
    emptyTab: "当前 Provider 暂无模型列表",
    favoritesCount: (n: number) => `收藏夹（${n}）`,
    favorites: "收藏夹",
    favoriteModels: "收藏模型",
    clearSearch: "清除搜索",
    noMatch: "没有匹配的模型",
    noFavorites: "还没有收藏的模型",
    favoritesHint: "悬停任意模型点击右侧 ☆ 即可快速收藏",
    default: "默认",
    unfavorite: "取消收藏",
    favorite: "收藏模型",
  },
};

export default misc;
