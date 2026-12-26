import { ArrowUpIcon, CheckIcon, FileIcon, FolderIcon, HardDrivesIcon } from "@phosphor-icons/react";
import { cn } from "cn";
import { useCallback, useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { listServerFs, registerServerPicker, type ServerFsEntry, type ServerFsList, type ServerPickRequest } from "@/lib/bridge";
import { errorMessage, fileSize } from "@/lib/format";

interface PendingRequest {
  req: ServerPickRequest;
  resolve: (paths: string[] | null) => void;
}

/** Modal browser for picking files or folders directly on the self-hosted Speech Bee server without re-uploading. */
export function ServerFsPickerHost() {
  const [pending, setPending] = useState<PendingRequest | null>(null);
  const [listing, setListing] = useState<ServerFsList | null>(null);
  const [pathInput, setPathInput] = useState("");
  const [selected, setSelected] = useState<string[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    registerServerPicker(
      (req) =>
        new Promise((resolve) => {
          setPending({ req, resolve });
        }),
    );
    return () => registerServerPicker(null);
  }, []);

  const load = useCallback(async (targetPath: string, req: ServerPickRequest) => {
    setLoading(true);
    setError(null);
    setSelected([]);
    try {
      const data = await listServerFs({
        path: targetPath,
        extensions: req.directory ? [] : (req.extensions ?? []),
        dirsOnly: Boolean(req.directory),
      });
      setListing(data);
      setPathInput(data.path);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    if (!pending) return;
    void load(pending.req.initialPath ?? "", pending.req);
  }, [pending, load]);

  const close = (result: string[] | null) => {
    if (!pending) return;
    const { resolve } = pending;
    setPending(null);
    setListing(null);
    setSelected([]);
    setError(null);
    resolve(result);
  };

  if (!pending) return null;
  const { req } = pending;

  const toggleSelect = (entry: ServerFsEntry) => {
    if (req.directory) {
      if (!entry.isDir) return;
      if (req.multiple) {
        setSelected((prev) => (prev.includes(entry.path) ? prev.filter((p) => p !== entry.path) : [...prev, entry.path]));
      } else {
        setSelected([entry.path]);
      }
      return;
    }
    if (entry.isDir) {
      void load(entry.path, req);
      return;
    }
    if (req.multiple) {
      setSelected((prev) => (prev.includes(entry.path) ? prev.filter((p) => p !== entry.path) : [...prev, entry.path]));
    } else {
      setSelected([entry.path]);
    }
  };

  const confirm = () => {
    if (selected.length > 0) {
      close(selected);
    } else if (req.directory && listing?.path) {
      close([listing.path]);
    }
  };

  const canConfirm = selected.length > 0 || (Boolean(req.directory) && Boolean(listing?.path));

  return (
    <Dialog open onOpenChange={(open) => !open && close(null)}>
      <DialogContent title={req.title} className="max-w-2xl" bodyClassName="flex max-h-[75vh] flex-col gap-3">
        <DialogDescription className="text-muted-foreground text-sm">
          {req.directory
            ? "Chọn thư mục trực tiếp trên máy chủ (không cần tải tệp qua mạng)."
            : "Chọn tệp có sẵn trên máy chủ (không cần tải lên lại). Nhấp đúp vào thư mục để mở."}
        </DialogDescription>

        {listing && listing.roots.length > 0 && (
          <div className="flex flex-wrap items-center gap-1.5">
            <HardDrivesIcon className="text-muted-foreground size-4 shrink-0" />
            {listing.roots.map((root) => (
              <Button key={root} type="button" variant="outline" size="xs" onClick={() => void load(root, req)}>
                {root}
              </Button>
            ))}
          </div>
        )}

        <form
          className="flex items-center gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            void load(pathInput, req);
          }}
        >
          <Button
            type="button"
            variant="outline"
            size="icon-sm"
            disabled={!listing?.parent || loading}
            title="Thư mục cha"
            onClick={() => listing?.parent && void load(listing.parent, req)}
          >
            <ArrowUpIcon />
          </Button>
          <Input
            value={pathInput}
            onChange={(e) => setPathInput(e.target.value)}
            placeholder="Nhập đường dẫn trên máy chủ, ví dụ D:\Phim"
            className="flex-1 text-sm"
          />
          <Button type="submit" variant="secondary" size="sm" disabled={loading}>
            Đi tới
          </Button>
        </form>

        {error && (
          <p role="alert" className="text-destructive text-sm">
            {error}
          </p>
        )}

        <div className="min-h-60 flex-1 overflow-y-auto rounded-xl border p-1.5">
          {loading ? (
            <p className="text-muted-foreground py-12 text-center text-sm">Đang đọc thư mục…</p>
          ) : !listing || listing.entries.length === 0 ? (
            <p className="text-muted-foreground py-12 text-center text-sm">
              {req.directory ? "Không có thư mục con. Bạn có thể bấm Chọn để dùng thư mục hiện tại." : "Không có tệp phù hợp trong thư mục này."}
            </p>
          ) : (
            <ul className="grid gap-0.5">
              {listing.entries.map((entry) => {
                const isSelected = selected.includes(entry.path);
                return (
                  <li key={entry.path}>
                    <button
                      type="button"
                      onClick={() => toggleSelect(entry)}
                      onDoubleClick={() => {
                        if (entry.isDir) {
                          void load(entry.path, req);
                        } else {
                          close([entry.path]);
                        }
                      }}
                      className={cn(
                        "hover:bg-accent/60 flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-left text-sm transition-colors",
                        isSelected && "bg-primary/12 text-primary font-medium",
                      )}
                    >
                      {entry.isDir ? (
                        <FolderIcon weight="duotone" className="text-primary size-4.5 shrink-0" />
                      ) : (
                        <FileIcon className="text-muted-foreground size-4.5 shrink-0" />
                      )}
                      <span className="min-w-0 flex-1 truncate">{entry.name}</span>
                      {!entry.isDir && <span className="text-muted-foreground shrink-0 text-xs tabular-nums">{fileSize(entry.size)}</span>}
                      {isSelected && <CheckIcon weight="bold" className="size-4 shrink-0" />}
                    </button>
                  </li>
                );
              })}
            </ul>
          )}
        </div>

        <div className="flex flex-wrap items-center justify-between gap-2 border-t pt-3">
          <span className="text-muted-foreground truncate text-xs">
            {selected.length > 0
              ? `Đã chọn ${selected.length} mục`
              : req.directory && listing?.path
                ? `Thư mục hiện tại: ${listing.path}`
                : "Bấm chọn một mục hoặc nhấp đúp để mở"}
          </span>
          <div className="flex gap-2">
            <Button type="button" variant="outline" onClick={() => close(null)}>
              Hủy
            </Button>
            <Button type="button" disabled={!canConfirm} onClick={confirm}>
              {req.directory ? "Chọn thư mục" : "Chọn"}
            </Button>
          </div>
        </div>
      </DialogContent>
    </Dialog>
  );
}
