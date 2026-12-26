import { LockKeyIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { loginWithToken } from "@/lib/bridge";
import { errorMessage } from "@/lib/format";

interface Props {
  onAuthenticated: () => void;
}

/** Shown in self-hosted web mode when the server is protected with `--token` / `SPEECH_BEE_TOKEN`. */
export function WebAuthGate({ onAuthenticated }: Props) {
  const [token, setToken] = useState("");
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!token.trim()) return;
    setSubmitting(true);
    setError(null);
    try {
      await loginWithToken(token.trim());
      onAuthenticated();
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className="grid h-full place-items-center bg-(image:--shell) p-6">
      <form onSubmit={(e) => void submit(e)} className="bg-card studio-surface w-full max-w-sm rounded-3xl border p-7 shadow-(--shadow-elevated)">
        <div className="bg-primary/12 text-primary mb-4 grid size-12 place-items-center rounded-2xl">
          <LockKeyIcon weight="duotone" className="size-6" />
        </div>
        <h1 className="font-heading text-xl font-semibold">Speech Bee Web</h1>
        <p className="text-muted-foreground mt-1 mb-5 text-sm">Máy chủ này yêu cầu mã truy cập để sử dụng.</p>
        <div className="grid gap-3">
          <Input
            type="password"
            autoFocus
            value={token}
            onChange={(e) => setToken(e.target.value)}
            placeholder="Nhập mã truy cập (SPEECH_BEE_TOKEN)"
            disabled={submitting}
          />
          {error && (
            <p role="alert" className="text-destructive text-sm">
              {error}
            </p>
          )}
          <Button type="submit" size="lg" disabled={submitting || !token.trim()}>
            {submitting ? "Đang kiểm tra…" : "Mở Speech Bee"}
          </Button>
        </div>
      </form>
    </div>
  );
}
