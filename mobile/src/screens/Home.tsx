import type { ReactNode } from "react";
import { StyleSheet, View } from "react-native";
import type { LinkState } from "../../modules/zeno-link/src/ZenoLink";
import { useNow } from "../hooks";
import { waitingItems } from "../logic/model.ts";
import { Resting } from "../motion";
import type { Desk, Route } from "../nav";
import { styles } from "../ui";
import { Tabs, type HomeTab } from "./home/bars";
import { WaitingTab } from "./home/WaitingTab";
import { TodoTab } from "./todos/TodoTab";

export { WorkspaceTag } from "./home/WorkspaceTag";
export type { HomeTab };

/** Both lists stay in place, so each keeps where it was scrolled to. */
export function Home({
  desk,
  link,
  tab,
  onTab,
  covered,
  selected,
  onOpen,
}: {
  desk: Desk;
  link: LinkState;
  tab: HomeTab;
  onTab: (tab: HomeTab) => void;
  covered: boolean;
  selected: string | null;
  onOpen: (r: Route) => void;
}): ReactNode {
  const { data } = desk.inbox;
  const now = useNow(30_000);
  const waiting = data ? waitingItems(data, now).length : 0;
  const tabs = <Tabs tab={tab} waiting={waiting} onTab={onTab} />;
  const common = { link, tabs, selected, onOpen };
  const waitingCovered = covered || tab !== "waiting";
  return (
    <View style={styles.fill}>
      <View style={[styles.fill, tab !== "waiting" && local.hidden]}>
        <Resting value={waitingCovered}>
          <WaitingTab {...common} inbox={desk.inbox} covered={waitingCovered} />
        </Resting>
      </View>
      <View style={[styles.fill, tab !== "todos" && local.hidden]}>
        <Resting value={covered || tab !== "todos"}>
          <TodoTab {...common} desk={desk} shown={tab === "todos"} />
        </Resting>
      </View>
    </View>
  );
}

const local = StyleSheet.create({ hidden: { display: "none" } });
