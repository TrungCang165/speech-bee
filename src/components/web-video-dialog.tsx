import { DownloadSimpleIcon, SubtitlesIcon } from "@phosphor-icons/react";
import { useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent } from "@/components/ui/dialog";
import { dubbedSubtitlesUrl, dubbedVideoUrl, registerWebVideoPlayer, triggerDownloadUrl } from "@/lib/bridge";

/** In-browser HTML5 video player modal used in web mode when playing a finished dubbed video. */
export function WebVideoPlayerHost() {
  const [dubbingId, setDubbingId] = useState<string | null>(null);

  useEffect(() => {
    registerWebVideoPlayer((id) => setDubbingId(id));
    return () => registerWebVideoPlayer(null);
  }, []);

  if (!dubbingId) return null;
  const streamUrl = dubbedVideoUrl(dubbingId, false);
  const downloadUrl = dubbedVideoUrl(dubbingId, true);
  const srtUrl = dubbedSubtitlesUrl(dubbingId);

  return (
    <Dialog open onOpenChange={(open) => !open && setDubbingId(null)}>
      <DialogContent title="Xem video đã xuất" className="max-w-4xl" bodyClassName="flex flex-col gap-3">
        <div className="overflow-hidden rounded-xl bg-black">
          <video key={streamUrl} src={streamUrl} controls autoPlay className="max-h-[68vh] w-full" />
        </div>
        <div className="flex flex-wrap items-center justify-between gap-2 pt-1">
          <Button variant="ghost" size="sm" onClick={() => triggerDownloadUrl(srtUrl)}>
            <SubtitlesIcon /> Tải phụ đề .srt (nếu có)
          </Button>
          <div className="flex gap-2">
            <Button variant="outline" onClick={() => triggerDownloadUrl(downloadUrl)}>
              <DownloadSimpleIcon /> Tải video về máy
            </Button>
            <Button onClick={() => setDubbingId(null)}>Đóng</Button>
          </div>
        </div>
      </DialogContent>
    </Dialog>
  );
}
