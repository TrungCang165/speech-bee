import { getCurrentWebview } from "@tauri-apps/api/webview";
import { useEffect, useRef, useState } from "react";
import { toast } from "sonner";
import { isTauri, uploadFiles } from "@/lib/bridge";
import { errorMessage } from "@/lib/format";

interface Options {
  /** Lower case, without the dot. */
  extensions: string[];
  /** Only the visible screen may react to files dropped on the window. */
  enabled: boolean;
  /** Gets the first usable file, and how many files were dropped. */
  onFile: (path: string, count: number) => void;
  /** Gets everything that was dropped, also folders, instead of `onFile`. */
  onAll?: (paths: string[]) => void;
  /** Gets the name of a file of another type. */
  onReject: (fileName: string) => void;
}

/** Returns whether files are being dragged over the window. */
export function useFileDrop({ extensions, enabled, onFile, onAll, onReject }: Options): boolean {
  const [hovering, setHovering] = useState(false);
  const latest = useRef({ extensions, onFile, onAll, onReject });
  latest.current = { extensions, onFile, onAll, onReject };

  useEffect(() => {
    if (!enabled) return;

    if (isTauri) {
      const stop = getCurrentWebview().onDragDropEvent(({ payload }) => {
        setHovering(payload.type === "enter" || payload.type === "over");
        if (payload.type !== "drop") return;
        const { extensions, onFile, onAll, onReject } = latest.current;
        if (onAll) return onAll(payload.paths);
        const usable = payload.paths.find((path) => extensions.includes(path.split(".").pop()?.toLowerCase() ?? ""));
        if (usable) onFile(usable, payload.paths.length);
        else if (payload.paths.length > 0) onReject(payload.paths[0].split(/[\\/]/).pop() ?? "");
      });
      return () => {
        setHovering(false);
        void stop.then((unlisten) => unlisten());
      };
    }

    let depth = 0;
    const hasFiles = (event: DragEvent) => Array.from(event.dataTransfer?.types ?? []).includes("Files");

    const onDragEnter = (event: DragEvent) => {
      if (!hasFiles(event)) return;
      event.preventDefault();
      depth += 1;
      setHovering(true);
    };
    const onDragOver = (event: DragEvent) => {
      if (!hasFiles(event)) return;
      event.preventDefault();
      setHovering(true);
    };
    const onDragLeave = (event: DragEvent) => {
      if (!hasFiles(event)) return;
      depth = Math.max(0, depth - 1);
      if (depth === 0) setHovering(false);
    };
    const onDrop = (event: DragEvent) => {
      if (!hasFiles(event)) return;
      event.preventDefault();
      depth = 0;
      setHovering(false);
      const dropped = Array.from(event.dataTransfer?.files ?? []);
      if (dropped.length === 0) return;

      const { extensions, onFile, onAll, onReject } = latest.current;
      if (onAll) {
        void uploadFiles(dropped)
          .then((paths) => {
            if (paths.length > 0) onAll(paths);
          })
          .catch((e) => toast.error(errorMessage(e)));
        return;
      }

      const usable = dropped.find((file) => extensions.includes(file.name.split(".").pop()?.toLowerCase() ?? ""));
      if (!usable) {
        onReject(dropped[0].name);
        return;
      }
      void uploadFiles([usable])
        .then((paths) => {
          if (paths[0]) onFile(paths[0], dropped.length);
        })
        .catch((e) => toast.error(errorMessage(e)));
    };

    window.addEventListener("dragenter", onDragEnter);
    window.addEventListener("dragover", onDragOver);
    window.addEventListener("dragleave", onDragLeave);
    window.addEventListener("drop", onDrop);
    return () => {
      setHovering(false);
      window.removeEventListener("dragenter", onDragEnter);
      window.removeEventListener("dragover", onDragOver);
      window.removeEventListener("dragleave", onDragLeave);
      window.removeEventListener("drop", onDrop);
    };
  }, [enabled]);

  return hovering;
}
