import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { SettingsField } from "../settings/SettingsRows";

const labels = { cpu: "CPU", gpu: "GPU", ram: "RAM", session: "Session" } as const;
type Metric = keyof typeof labels;
const positions = ["top_left", "top_center", "top_right", "bottom_left", "bottom_center", "bottom_right"] as const;
type Position = typeof positions[number];
type OverlayOptions = { enabled: boolean; position: Position; metrics: Metric[]; metric_order?: Metric[]; };
type OverlayPreferences = { settings: OverlayOptions; };
type Sample = { metrics: Metric[]; cpu: number | null; gpu: number | null; ram: number | null; session: number; gpu_temp: number | null; };

const defaults: OverlayOptions = { enabled: false, position: "top_right", metrics: ["cpu", "gpu", "ram", "session"] };
const mock: Sample = { metrics: defaults.metrics, cpu: 13, gpu: 29, ram: 48, session: 18 * 60 + 24, gpu_temp: 53 };

function sessionTime(seconds: number) {
  const hours = Math.floor(seconds / 3600);
  const minutes = Math.floor(seconds / 60) % 60;
  return `${hours ? hours + ":" : ""}${String(minutes).padStart(2, "0")}:${String(seconds % 60).padStart(2, "0")}`;
}

function OverlayReadout({ sample }: { sample: Sample; }) {
  const percent = (value: number | null) => value === null ? "—" : `${Math.round(value)}%`;
  const temperature = (value: number | null) => value === null ? "—" : `${Math.round(value)}°C`;
  const values: Record<Metric, string> = {
    cpu: percent(sample.cpu),
    gpu: percent(sample.gpu),
    ram: percent(sample.ram),
    session: sessionTime(sample.session),
  };
  return <div className="performance-readout">{sample.metrics.map(metric => <div key={metric}>
    <span>{labels[metric]}</span><strong>{values[metric]}</strong>
    {metric === "gpu" && <>
      <span aria-hidden="true">|</span><strong>{temperature(sample.gpu_temp)}</strong>
    </>}
  </div>)}</div>;
}

export function OverlayWindow() {
  const [sample, setSample] = useState<Sample | null>(null);
  useEffect(() => {
    const subscription = getCurrentWebviewWindow().listen<Sample | null>("overlay-sample", event => setSample(event.payload));
    return () => { void subscription.then(unlisten => unlisten()).catch(() => { }); };
  }, []);
  return sample ? <OverlayReadout sample={sample} /> : null;
}

export function OverlaySettings({ desktop }: { desktop: boolean; }) {
  const [preferences, setPreferences] = useState<OverlayPreferences>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [dragging, setDragging] = useState<Metric>();
  const [dropTarget, setDropTarget] = useState<{ metric: Metric; after: boolean; }>();
  const dragFromControl = useRef(false);
  const options = preferences?.settings ?? defaults;
  const ready = desktop && Boolean(preferences) && !busy;
  useEffect(() => {
    if (!desktop) return;
    let current = true;
    void invoke<OverlayPreferences>("overlay_preferences").then(result => { if (current) setPreferences(result); })
      .catch(failure => { if (current) setError(String(failure)); });
    return () => { current = false; };
  }, [desktop]);

  async function save(patch: Partial<OverlayOptions>) {
    if (!ready) return;
    setBusy(true);
    setError("");
    try {
      setPreferences(await invoke<OverlayPreferences>("save_overlay_preferences", { settings: { ...options, ...patch } }));
    } catch (failure) { setError(String(failure)); }
    finally { setBusy(false); }
  }

  const ordered = options.metric_order ?? [...options.metrics, ...defaults.metrics.filter(metric => !options.metrics.includes(metric))];

  function saveOrder(metric_order: Metric[], selected = options.metrics) {
    void save({ metric_order, metrics: metric_order.filter(metric => selected.includes(metric)) });
  }

  function move(index: number, step: number) {
    const order = [...ordered];
    const destination = index + step;
    if (destination < 0 || destination >= order.length) return;
    const [metric] = order.splice(index, 1);
    order.splice(destination, 0, metric);
    saveOrder(order);
  }

  return <section className="overlay-settings"><h2>Game overlay</h2>
    <fieldset className="settings-card"><legend>In-game display</legend>
      <SettingsField id="overlayEnabled" detail="Shows only over a focused game NYX recognises. Use windowed or borderless mode.">
        <input type="checkbox" disabled={!ready} checked={options.enabled} onChange={event => void save({ enabled: event.target.checked })} />
      </SettingsField>
      <SettingsField id="overlayPosition"><select value={options.position} disabled={!ready}
        onChange={event => void save({ position: event.target.value as Position })}>
        {positions.map(position => <option key={position} value={position}>{position.replace("_", " ").replace(/^./, letter => letter.toUpperCase())}</option>)}
      </select></SettingsField>
      <div className="overlay-preview" data-position={options.position} aria-label="Overlay preview with sample values">
        <span>Preview · sample data</span><OverlayReadout sample={{ ...mock, metrics: options.metrics }} />
      </div>
    </fieldset>
    <fieldset className="settings-card" id="setting-overlayOrder" tabIndex={-1}><legend>Metrics and order</legend>
      <ul className="overlay-metric-order">{ordered.map((metric, index) => {
        const enabled = options.metrics.includes(metric);
        return <li key={metric} data-dragging={dragging === metric} draggable={ready}
          data-drop={dropTarget?.metric === metric ? (dropTarget.after ? "after" : "before") : undefined}
          onPointerDown={event => {
            dragFromControl.current = event.target instanceof Element && Boolean(event.target.closest("input, button"));
          }}
          onDragStart={event => {
            if (!ready || dragFromControl.current) { event.preventDefault(); return; }
            event.dataTransfer.effectAllowed = "move";
            event.dataTransfer.setData("text/plain", metric);
            setDragging(metric);
          }}
          onDragEnd={() => { setDragging(undefined); setDropTarget(undefined); }}
          onDragOver={event => {
            if (!ready || !dragging || dragging === metric) return;
            event.preventDefault();
            event.dataTransfer.dropEffect = "move";
            const row = event.currentTarget.getBoundingClientRect();
            setDropTarget({ metric, after: event.clientY >= row.top + row.height / 2 });
          }}
          onDragLeave={event => {
            if (event.relatedTarget instanceof Node && event.currentTarget.contains(event.relatedTarget)) return;
            setDropTarget(target => target?.metric === metric ? undefined : target);
          }}
          onDrop={event => {
            if (!ready || !dragging || dragging === metric) return;
            event.preventDefault();
            const row = event.currentTarget.getBoundingClientRect();
            const after = event.clientY >= row.top + row.height / 2;
            const order = ordered.filter(value => value !== dragging);
            order.splice(order.indexOf(metric) + Number(after), 0, dragging);
            setDragging(undefined);
            setDropTarget(undefined);
            saveOrder(order);
          }}>
          <label><input type="checkbox" checked={enabled} disabled={!ready || (enabled && options.metrics.length === 1)}
            onChange={() => saveOrder(ordered, enabled ? options.metrics.filter(value => value !== metric) : [...options.metrics, metric])} />{labels[metric]}</label>
          <span className="overlay-order-grip" aria-hidden="true">{Array.from({ length: 6 }, (_, dot) => <i key={dot} />)}</span>
          <div><button type="button" aria-label={`Move ${labels[metric]} up`} disabled={!ready || index < 1} onClick={() => move(index, -1)}>↑</button>
            <button type="button" aria-label={`Move ${labels[metric]} down`} disabled={!ready || index === ordered.length - 1} onClick={() => move(index, 1)}>↓</button></div></li>;
      })}</ul>
      <small>CPU and RAM show total system usage. GPU shows the busiest engine. Session time starts when the game process opens.</small>
    </fieldset>
    {error && <p role="alert">{error}</p>}
  </section>;
}
