/** Rust commands in `src-tauri/src/storage.rs`. */
import { toast } from "sonner";
import { getCachedBootstrap, invoke, isWeb } from "@/lib/bridge";
import type { StorageItem } from "@/lib/storage-items";

export interface StorageUsage {
  items: StorageItem[];
  /** Sound files that no reading in the list belongs to. */
  unlistedBytes: number;
  /** Null when the drive does not tell. */
  freeBytes: number | null;
  folder: string;
  /** What is wrong with the saved data. */
  notice: string | null;
}

export const storageUsage = () => invoke<StorageUsage>("storage_usage");
export async function showDataFolder(): Promise<void> {
  if (isWeb) {
    const folder = getCachedBootstrap()?.dataFolder;
    toast.info(folder ? `Thư mục dữ liệu trên máy chủ: ${folder}` : "Thư mục dữ liệu nằm trên máy chủ Speech Bee.");
    return;
  }
  return invoke<void>("show_data_folder");
}
