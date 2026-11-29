import { invoke } from "@tauri-apps/api/core";
import type { Item, Network, Settings } from "./state";

export const api = {
  add: (url: string) => invoke<number>("add_download", { url }),
  pause: (id: number) => invoke<void>("pause", { id }),
  resume: (id: number) => invoke<void>("resume", { id }),
  cancel: (id: number) => invoke<void>("cancel", { id }),
  remove: (id: number) => invoke<void>("remove", { id }),
  list: () => invoke<Item[]>("list"),
  openFile: (id: number) => invoke<void>("open_file", { id }),
  openFolder: (id: number) => invoke<void>("open_folder", { id }),
  getSettings: () => invoke<Settings>("get_settings"),
  setSettings: (settings: Settings) => invoke<void>("set_settings", { settings }),
  networks: () => invoke<Network[]>("list_networks"),
};

/** File name from a Windows or POSIX path. */
export const baseName = (p: string) => p.split(/[\\/]/).pop() ?? p;
