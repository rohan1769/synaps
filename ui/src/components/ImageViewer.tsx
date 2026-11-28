import { useEffect, useState } from "react";
import { asApiError, commands, stem } from "../api";

/** Read-only viewer for image attachments opened from the file tree. */
export function ImageViewer({ path }: { path: string }) {
  const [src, setSrc] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    setSrc(null);
    setError(null);
    commands
      .readImage(path)
      .then(setSrc)
      .catch((e) => setError(asApiError(e).message));
  }, [path]);
  return (
    <div className="note">
      <div className="note-header">
        <span className="note-path">{path}</span>
        <span className="muted">Embed with ![[{stem(path)}…]]</span>
      </div>
      <div className="image-viewer">
        {error && <p className="error">{error}</p>}
        {src && <img src={src} alt={path} />}
      </div>
    </div>
  );
}

export const isImagePath = (p: string) => /\.(png|jpe?g|gif|webp|avif|bmp|svg)$/i.test(p);
