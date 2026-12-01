import { Menu } from "@tauri-apps/api/menu";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import type { FileStatus } from "../../lib/bindings";
import { changelistNames, changelistable, movePair, revertable, unversioned } from "./useWcActions";

type Actions = {
  add: (paths: string[]) => void;
  ignore: (path: string, byExtension: boolean) => void;
  requestRevert: (paths: string[]) => void;
  requestDelete: (paths: string[]) => void;
  requestChangelist: (paths: string[], existing: string[]) => void;
  setChangelist: (paths: string[], name: string | null) => void;
  requestRename: (from: string) => void;
  repairMove: (missing: string, renamed: string) => void;
};

/** Native right-click menu for `paths` in the file status list. */
export async function showStatusMenu(root: string, files: FileStatus[], paths: string[], actions: Actions) {
  const toAdd = unversioned(files, paths);
  const toRevert = revertable(files, paths);
  const single = paths.length === 1 ? paths[0] : null;
  const name = single?.split("/").pop() ?? "";
  const ext = /\.([^./]+)$/.exec(name)?.[1];
  const count = paths.length > 1 ? ` (${paths.length})` : "";

  const items = [];
  if (toAdd.length > 0) {
    items.push({ id: "add", text: `추가${toAdd.length > 1 ? ` (${toAdd.length})` : ""}`, action: () => actions.add(toAdd) });
  }
  if (single && toAdd.length === 1) {
    items.push({
      text: "무시",
      items: [
        { id: "ignore-name", text: `'${name}' 무시`, action: () => actions.ignore(single, false) },
        ...(ext ? [{ id: "ignore-ext", text: `'*.${ext}' 모두 무시`, action: () => actions.ignore(single, true) }] : []),
      ],
    });
  }
  if (toRevert.length > 0) {
    items.push({
      id: "revert",
      text: `되돌리기…${toRevert.length > 1 ? ` (${toRevert.length})` : ""}`,
      action: () => actions.requestRevert(toRevert),
    });
  }
  const pair = movePair(files, paths);
  if (pair) {
    items.push({
      id: "repair-move",
      text: `이동으로 표시 (${pair.missing} → ${pair.renamed})`,
      action: () => actions.repairMove(pair.missing, pair.renamed),
    });
  }
  const renamable = single && single !== "." && files.some((f) => f.path === single && !["missing", "deleted"].includes(f.item));
  if (renamable) {
    items.push({ id: "rename", text: "이름 바꾸기 / 이동…", action: () => actions.requestRename(single) });
  }
  const toList = changelistable(files, paths);
  if (toList.length > 0) {
    const listed = toList.filter((p) => files.some((f) => f.path === p && f.changelist));
    const names = changelistNames(files);
    items.push({
      text: "변경 목록",
      items: [
        ...names.map((n, i) => ({ id: `cl-${i}`, text: `'${n}'(으)로 이동`, action: () => actions.setChangelist(toList, n) })),
        { id: "cl-new", text: "새 변경 목록…", action: () => actions.requestChangelist(toList, []) },
        ...(listed.length > 0
          ? [{ item: "Separator" as const }, { id: "cl-remove", text: "변경 목록에서 빼기", action: () => actions.setChangelist(listed, null) }]
          : []),
      ],
    });
  }
  items.push({ id: "delete", text: `휴지통으로 이동…${count}`, action: () => actions.requestDelete(paths) });
  if (single) {
    items.push({ item: "Separator" as const });
    items.push({ id: "reveal", text: "Finder에서 보기", action: () => void revealItemInDir(`${root}/${single}`) });
  }

  const menu = await Menu.new({ items });
  await menu.popup();
}
