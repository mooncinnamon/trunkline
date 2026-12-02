import { useEffect, useRef } from "react";
import { events } from "./bindings";

/** Menu item ids sent by the backend (src-tauri/src/menu.rs). */
export type MenuId =
  | "settings"
  | "check-updates"
  | "checkout"
  | "open"
  | "repositories"
  | "view-status"
  | "view-history"
  | "toggle-blame"
  | "toggle-diff-mode"
  | "refresh"
  | "update"
  | "check-remote"
  | "commit"
  | "add"
  | "ignore"
  | "ignore-ext"
  | "changelist"
  | "revert"
  | "delete"
  | "cleanup"
  | "rename"
  | "repair-move"
  | "branch"
  | "delete-branch"
  | "merge";

const bus = new EventTarget();
let started = false;

/**
 * The one place menu commands enter the frontend. Commands are dropped
 * while a dialog is open, so a shortcut never acts behind a modal.
 */
export function startMenuDispatch() {
  if (started) return;
  started = true;
  void events.menuCommand.listen((e) => {
    if (document.querySelector(".modal-backdrop")) return;
    bus.dispatchEvent(new Event(e.payload.id));
  });
}

/** Runs `handler` when menu item `id` is chosen (latest handler wins). */
export function useMenuCommand(id: MenuId, handler: () => void) {
  const latest = useRef(handler);
  latest.current = handler;
  useEffect(() => {
    const listener = () => latest.current();
    bus.addEventListener(id, listener);
    return () => bus.removeEventListener(id, listener);
  }, [id]);
}
