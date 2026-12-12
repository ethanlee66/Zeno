import type { Messages } from "../zh-CN";

const misc = {
  ariaSep: ", ",
  toolChips: {
    showEarlier: (n: number) => `Show ${n} earlier ${n === 1 ? "step" : "steps"}`,
    showRecent: (n: number) => `Show only the last ${n}`,
  },
  richText: {
    revealMac: "Reveal in Finder",
    revealOther: "Show in folder",
    openFailed: "Failed to open file",
    clickToOpen: (path: string) => `Click to open\n${path}`,
    openFile: (name: string) => `Open file ${name}`,
    viewContext: (id: string) => `View message context · ${id}`,
    viewOriginal: (id: string) => `View original ${id}`,
    original: "Source",
  },
  modelPicker: {
    emptyTab: "No models listed for this provider",
    favoritesCount: (n: number) => `Favorites (${n})`,
    favorites: "Favorites",
    favoriteModels: "Favorite models",
    clearSearch: "Clear search",
    noMatch: "No matching models",
    noFavorites: "No favorite models yet",
    favoritesHint: "Hover a model and click ☆ on the right to favorite it",
    default: "Default",
    unfavorite: "Remove from favorites",
    favorite: "Add to favorites",
  },
} satisfies Messages["misc"];

export default misc;
