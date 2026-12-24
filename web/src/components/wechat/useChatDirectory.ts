import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { apiErrorText, fetchWechatChats, triggerSync } from "../../api";
import { tr } from "../../i18n";
import type { WechatChat, WechatChatsResponse, WechatPluginSync } from "../../types";
import { errMsg } from "../../utils/common";

interface DirectoryState {
  state: "idle" | "loading" | "ok" | "error"; chats: WechatChat[]; source: WechatChatsResponse["source"]; plugin?: WechatPluginSync;
  /** With `ok`: the list was read, but the sync asked for before it did not run. */
  error?: string;
  /** `loading` includes a WeChat sync. */
  collecting?: boolean;
}
export interface ChatDirectory extends DirectoryState { load: () => void; collect: () => void; }

/** The WeChat chat list the pickers choose from. The previous list stays while a new one loads. `eager`: load it now,
 *  not only when a picker opens. */
export function useChatDirectory(eager: boolean): ChatDirectory {
  const [dir, setDir] = useState<DirectoryState>({ state: "idle", chats: [], source: null });
  const busy = useRef(false);

  const run = useCallback(async (collect: boolean) => {
    if (busy.current) return; // a picker opened during a sync gets the list that sync ends with
    busy.current = true;
    setDir((d) => ({ ...d, state: "loading", collecting: collect, error: undefined }));
    try {
      const res = collect ? await triggerSync("wechat") : null;
      const failed = res && !res.ok ? apiErrorText(res, res.stderr || tr().wechat.picker.loadFailed) : undefined;
      const list = await fetchWechatChats();
      setDir({ state: "ok", chats: list.chats ?? [], source: list.source ?? null, plugin: list.plugin, error: failed });
    } catch (err) {
      setDir((d) => ({ ...d, state: "error", collecting: false, error: errMsg(err, tr().wechat.picker.loadFailed) }));
    } finally { busy.current = false; }
  }, []);

  useEffect(() => { if (eager) void run(false); }, [eager, run]);

  return useMemo(() => ({ ...dir, load: () => void run(false), collect: () => void run(true) }), [dir, run]);
}
