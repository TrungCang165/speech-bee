import { StrictMode, useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import { WebAuthGate } from "@/components/web-auth-gate";
import { fetchBootstrap, isTauri, onAuthRequired } from "@/lib/bridge";
import { errorMessage } from "@/lib/format";
import { logPageErrors } from "@/lib/page-errors";
import "@/styles/theme.css";

logPageErrors();

function WebBootstrap() {
  const [stage, setStage] = useState<"loading" | "auth" | "ready" | "error">("loading");
  const [error, setError] = useState<string | null>(null);
  const [AppComponent, setAppComponent] = useState<React.ComponentType | null>(null);

  const load = async () => {
    setStage("loading");
    setError(null);
    try {
      const info = await fetchBootstrap();
      if (info.authRequired && !info.authenticated) {
        setStage("auth");
        return;
      }
      const mod = await import("@/app");
      setAppComponent(() => mod.App);
      setStage("ready");
    } catch (e) {
      setError(errorMessage(e));
      setStage("error");
    }
  };

  useEffect(() => {
    void load();
    return onAuthRequired(() => setStage("auth"));
  }, []);

  if (stage === "auth") {
    return <WebAuthGate onAuthenticated={() => void load()} />;
  }
  if (stage === "error") {
    return (
      <div className="grid h-full place-items-center bg-(image:--shell) p-6">
        <div className="bg-card studio-surface max-w-md rounded-3xl border p-7 text-center">
          <h1 className="font-heading text-lg font-semibold">Không kết nối được tới máy chủ Speech Bee</h1>
          <p className="text-muted-foreground mt-2 text-sm">{error}</p>
          <button
            type="button"
            onClick={() => void load()}
            className="bg-primary text-primary-foreground mt-5 cursor-pointer rounded-xl px-4 py-2 text-sm font-medium"
          >
            Thử lại
          </button>
        </div>
      </div>
    );
  }
  if (stage === "ready" && AppComponent) {
    return <AppComponent />;
  }
  return <div className="h-full bg-(image:--shell)" />;
}

const root = createRoot(document.getElementById("root")!);

if (isTauri) {
  void import("@/app").then(({ App }) => {
    root.render(
      <StrictMode>
        <App />
      </StrictMode>,
    );
  });
} else {
  root.render(
    <StrictMode>
      <WebBootstrap />
    </StrictMode>,
  );
}
