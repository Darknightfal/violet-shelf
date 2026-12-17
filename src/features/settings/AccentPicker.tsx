import { useEffect, useRef, useState } from "react";

type Hsv = { hue: number; saturation: number; value: number; };

const clamp = (number: number) => Math.min(1, Math.max(0, number));
const hexCode = /^#[0-9a-f]{6}$/i;

function fromHex(hex: string): Hsv {
  const rgb = [1, 3, 5].map(index => parseInt(hex.slice(index, index + 2), 16) / 255);
  const [r, g, b] = rgb;
  const value = Math.max(...rgb);
  const delta = value - Math.min(...rgb);
  const sector = !delta ? 0 : value === r ? (g - b) / delta : value === g ? (b - r) / delta + 2 : (r - g) / delta + 4;
  return { hue: (sector * 60 + 360) % 360, saturation: value ? delta / value : 0, value };
}

function toHex({ hue, saturation, value }: Hsv) {
  const channel = (offset: number) => {
    const sector = (offset + hue / 60) % 6;
    const level = value - value * saturation * Math.max(0, Math.min(sector, 4 - sector, 1));
    return Math.round(level * 255).toString(16).padStart(2, "0");
  };
  return "#" + [5, 3, 1].map(channel).join("");
}

export function AccentPicker({ colour, selected, onSave, label = "Custom accent colour" }: {
  colour: string; selected: boolean; onSave: (colour: string) => void; label?: string;
}) {
  const [open, setOpen] = useState(false);
  const [above, setAbove] = useState(false);
  const [hex, setHex] = useState(colour);
  const [hsv, setHsv] = useState(() => fromHex(colour));
  const frame = useRef<HTMLDivElement>(null);
  const toggle = useRef<HTMLButtonElement>(null);
  const validHex = hex.startsWith("#") ? hex : "#" + hex;

  useEffect(() => {
    if (!open) return;
    const outside = (event: PointerEvent) => {
      if (!frame.current?.contains(event.target as Node)) setOpen(false);
    };
    document.addEventListener("pointerdown", outside);
    return () => document.removeEventListener("pointerdown", outside);
  }, [open]);

  function update(next: Hsv) {
    setHsv(next);
    setHex(toHex(next));
  }

  function selectPoint(area: HTMLElement, x: number, y: number) {
    const bounds = area.getBoundingClientRect();
    update({ ...hsv, saturation: clamp((x - bounds.left) / bounds.width), value: clamp(1 - (y - bounds.top) / bounds.height) });
  }

  return <div ref={frame} className="accent-picker" onKeyDown={event => {
    if (open && event.key === "Escape") { event.stopPropagation(); setOpen(false); toggle.current?.focus(); }
  }}>
    <button ref={toggle} type="button" aria-label={label} aria-expanded={open} aria-pressed={selected} onClick={() => {
      if (!open) {
        const bounds = toggle.current?.getBoundingClientRect();
        setAbove(Boolean(bounds && window.innerHeight - bounds.bottom < 246 && bounds.top > window.innerHeight - bounds.bottom));
        setHex(colour);
        setHsv(fromHex(colour));
      }
      setOpen(!open);
    }}><span className="accent-swatch" style={{ background: colour }} aria-hidden="true" />Custom colour</button>
    {open && <form className="accent-picker-menu" data-above={above} aria-label={label} onSubmit={event => {
      event.preventDefault();
      if (!hexCode.test(validHex)) return;
      onSave(validHex.toLowerCase());
      setOpen(false);
      toggle.current?.focus();
    }}>
      <div className="accent-picker-plane" tabIndex={0} role="group"
        aria-label="Saturation and brightness. Use the arrow keys to adjust the colour."
        style={{ backgroundColor: `hsl(${hsv.hue} 100% 50%)` }}
        onPointerDown={event => {
          if (event.button !== 0) return;
          event.currentTarget.setPointerCapture(event.pointerId);
          selectPoint(event.currentTarget, event.clientX, event.clientY);
        }}
        onPointerMove={event => {
          if (event.currentTarget.hasPointerCapture(event.pointerId)) selectPoint(event.currentTarget, event.clientX, event.clientY);
        }}
        onKeyDown={event => {
          const step = event.shiftKey ? 0.1 : 0.01;
          const horizontal = event.key === "ArrowRight" ? step : event.key === "ArrowLeft" ? -step : 0;
          const vertical = event.key === "ArrowUp" ? step : event.key === "ArrowDown" ? -step : 0;
          if (!horizontal && !vertical) return;
          event.preventDefault();
          update({ ...hsv, saturation: clamp(hsv.saturation + horizontal), value: clamp(hsv.value + vertical) });
        }}><span className="accent-picker-marker" aria-hidden="true"
          style={{ left: `${hsv.saturation * 100}%`, top: `${(1 - hsv.value) * 100}%`, background: toHex(hsv) }} /></div>
      <input className="accent-picker-hue" type="range" min={0} max={359} value={Math.round(hsv.hue)}
        aria-label="Hue" onChange={event => update({ ...hsv, hue: Number(event.target.value) })} />
      <div className="accent-picker-actions">
        <input className="accent-picker-hex" aria-label="Hex colour" value={hex} maxLength={7} spellCheck={false}
          aria-invalid={!hexCode.test(validHex)} onChange={event => {
            const next = event.target.value;
            setHex(next);
            const candidate = next.startsWith("#") ? next : "#" + next;
            if (hexCode.test(candidate)) setHsv(fromHex(candidate));
          }} />
        <button type="submit" className="primary-action" disabled={!hexCode.test(validHex)}>Save</button>
      </div>
    </form>}
  </div>;
}
