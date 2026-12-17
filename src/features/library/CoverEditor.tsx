import { useEffect, useRef, useState, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";

export const artKinds = {
  cover: { label: "Cover", width: 600, height: 900, png: false },
  hero: { label: "Banner", width: 1920, height: 1080, png: false },
  logo: { label: "Logo", width: 600, height: 260, png: true },
  icon: { label: "Icon", width: 256, height: 256, png: true },
  hover: { label: "Hover", width: 600, height: 900, png: false },
} as const;
export type ArtKind = keyof typeof artKinds;

export function CoverEditor({ appId, hasOverride, onChange, kind, preview, description, disabled }: {
  appId: number;
  hasOverride: boolean;
  onChange: (custom: boolean) => void;
  kind: "cover" | "hero" | "icon";
  preview: ReactNode;
  description: string;
  disabled: boolean;
}) {
  const { width, height, png, label } = artKinds[kind];
  const [open, setOpen] = useState(false);
  const [bitmap, setBitmap] = useState<ImageBitmap | null>(null);
  const [zoom, setZoom] = useState(100);
  const [horizontal, setHorizontal] = useState(50);
  const [vertical, setVertical] = useState(50);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState("");
  const canvas = useRef<HTMLCanvasElement>(null);
  const loadVersion = useRef(0);

  useEffect(() => () => bitmap?.close(), [bitmap]);
  useEffect(() => () => { loadVersion.current++; }, []);
  useEffect(() => {
    const context = canvas.current?.getContext("2d");
    if (!context || !bitmap) return;
    const fit = png ? Math.min(width / bitmap.width, height / bitmap.height) : Math.max(width / bitmap.width, height / bitmap.height);
    const scale = fit * zoom / 100;
    const imageWidth = bitmap.width * scale;
    const imageHeight = bitmap.height * scale;
    context.clearRect(0, 0, width, height);
    if (!png) {
      context.fillStyle = "#11131c";
      context.fillRect(0, 0, width, height);
    }
    context.drawImage(bitmap, (width - imageWidth) * horizontal / 100,
      (height - imageHeight) * vertical / 100, imageWidth, imageHeight);
  }, [bitmap, zoom, horizontal, vertical, width, height, png]);

  async function load(file: File | undefined) {
    if (!file || busy || disabled) return;
    const version = ++loadVersion.current;
    setMessage("");
    try {
      if (!["image/jpeg", "image/png", "image/webp"].includes(file.type) || file.size > 12 * 1024 ** 2) {
        throw new Error("Choose a JPEG, PNG, or WebP image up to 12 MiB.");
      }
      const image = await createImageBitmap(file);
      if (version !== loadVersion.current || image.width * image.height > 24_000_000) {
        image.close();
        if (version !== loadVersion.current) return;
        throw new Error("Choose an image up to 24 megapixels.");
      }
      setBitmap(image);
      setZoom(100);
      setHorizontal(50);
      setVertical(50);
    } catch (error) {
      if (version === loadVersion.current) setMessage(String(error));
    }
  }

  async function save(reset: boolean) {
    setBusy(true);
    setMessage("");
    try {
      let jpeg: number[] | null = null;
      if (!reset) {
        const preview = canvas.current;
        if (!preview) throw new Error("Choose an image first.");
        const image = await new Promise<Blob>((resolve, reject) => {
          preview.toBlob(blob => blob ? resolve(blob) : reject(new Error("Could not export the artwork.")), png ? "image/png" : "image/jpeg", 0.85);
        });
        if (image.size > (kind === "cover" ? 512 * 1024 : 2 * 1024 * 1024)) {
          throw new Error("This image is too detailed. Try another crop or source.");
        }
        jpeg = Array.from(new Uint8Array(await image.arrayBuffer()));
      }
      if (kind === "cover") await invoke("set_custom_cover", { appId, jpeg });
      else await invoke("save_game_art", { appId, kind, bytes: jpeg });
      onChange(!reset);
      loadVersion.current++;
      setBitmap(null);
      setOpen(false);
      setMessage(reset ? `${label} reset.` : `${label} saved.`);
    } catch (error) {
      setMessage(String(error));
    } finally {
      setBusy(false);
    }
  }

  return <div className={`artwork-slot artwork-slot-${kind}`}>
    <div className="artwork-slot-heading">
      <h3>{label}</h3>
      <div className="game-actions">
        <button type="button" aria-label={open ? `Cancel ${label.toLowerCase()} edit` : `Change ${label.toLowerCase()}`}
          aria-expanded={open} disabled={busy || disabled} onClick={() => {
            loadVersion.current++;
            setBitmap(null);
            setMessage("");
            setOpen(!open);
          }}>{open ? "Cancel" : "Change"}</button>
        <button type="button" aria-label={`Reset ${label.toLowerCase()}`} disabled={busy || disabled || !hasOverride}
          onClick={() => void save(true)}>Reset</button>
      </div>
    </div>
    <div className="artwork-slot-body">
      <div className="artwork-slot-preview">{preview}</div>
      <div><p>{description}</p><small>Recommended {width} × {height} px</small></div>
    </div>
    {open && <div className="cover-tool">
      <label className="cover-drop" onDragOver={event => event.preventDefault()} onDrop={event => {
        event.preventDefault();
        void load(event.dataTransfer.files[0]);
      }}>
        Choose or drop a JPEG, PNG, or WebP image
        <input type="file" accept="image/jpeg,image/png,image/webp" disabled={busy || disabled}
          onChange={event => void load(event.target.files?.[0])} />
      </label>
      {bitmap && <div className="crop-controls">
        <canvas ref={canvas} width={width} height={height} aria-label={`${label} preview`} />
        <div>
          <label>Zoom <input type="range" min="100" max="250" value={zoom} disabled={busy}
            onChange={event => setZoom(Number(event.target.value))} /></label>
          <label>Horizontal position <input type="range" min="0" max="100" value={horizontal} disabled={busy}
            onChange={event => setHorizontal(Number(event.target.value))} /></label>
          <label>Vertical position <input type="range" min="0" max="100" value={vertical} disabled={busy}
            onChange={event => setVertical(Number(event.target.value))} /></label>
          <button type="button" className="primary-action" disabled={busy || disabled} onClick={() => void save(false)}>Save {label.toLowerCase()}</button>
        </div>
      </div>}
    </div>}
    {message && <p role="status">{message}</p>}
  </div>;
}
