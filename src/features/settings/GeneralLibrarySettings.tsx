import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { LibraryOptions } from "../library/GameTools";
import type { Preferences } from "./SettingsCenter";
import { SettingsField, type SettingId } from "./SettingsRows";

export type GeneralOptions = { start_in_tray: boolean; close_to_tray: boolean; start_with_windows: boolean; };

export function GeneralSettings({ desktop, options, onSaved, preferences, onPreferences, discovery }: {
  desktop: boolean;
  options: GeneralOptions | undefined;
  onSaved: (options: GeneralOptions) => void;
  preferences: Preferences;
  onPreferences: (patch: Partial<Preferences>) => void;
  discovery: React.ReactNode;
}) {
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<{ id: SettingId; message: string; }>();
  async function change(id: SettingId, key: keyof GeneralOptions, enabled: boolean) {
    if (!options || saving) return;
    const next = { ...options, [key]: enabled };
    setSaving(true);
    setError(undefined);
    try {
      if (key === "start_with_windows") await invoke("set_windows_startup", { enabled });
      else await invoke("save_general_settings", { startInTray: next.start_in_tray, closeToTray: next.close_to_tray });
      onSaved(next);
    } catch (failure) { setError({ id, message: String(failure) }); }
    finally { setSaving(false); }
  }
  const toggle = (id: SettingId, key: keyof GeneralOptions, detail?: string) => <SettingsField id={id} detail={detail}
    error={error?.id === id ? error.message : undefined}>
    <input type="checkbox" checked={options?.[key] ?? false} disabled={!desktop || !options || saving}
      onChange={event => void change(id, key, event.target.checked)} /></SettingsField>;
  return <section><h2>General</h2>
    <fieldset className="settings-card"><legend>Startup</legend>
      {toggle("windows", "start_with_windows", "Open NYX when you sign in.")}
      {toggle("tray", "start_in_tray")}
      <SettingsField id="startup">
        <select value={preferences.startupPage} onChange={event => onPreferences({ startupPage: event.target.value })}>
          <option>Overview</option><option>Games</option><option>Last tab</option>
        </select></SettingsField>
    </fieldset>
    <fieldset className="settings-card"><legend>Window and detection</legend>
      {toggle("close", "close_to_tray", "Keep NYX running when you close its window.")}{discovery}
    </fieldset>
  </section>;
}

export function LibrarySettings({ desktop }: { desktop: boolean; }) {
  const [options, setOptions] = useState<LibraryOptions>();
  const [shelfSort, setShelfSort] = useState("az");
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<{ id?: SettingId; message: string; }>();
  useEffect(() => {
    if (!desktop) return;
    let current = true;
    void Promise.all([invoke<LibraryOptions>("library_options"), invoke<{ collection_id: number; sort_mode: string; }[]>("library_shelves")])
      .then(([value, shelves]) => {
        if (current) { setOptions(value); setShelfSort(shelves.find(shelf => shelf.collection_id === 0)?.sort_mode ?? "az"); }
      })
      .catch(failure => { if (current) setError({ message: String(failure) }); });
    return () => { current = false; };
  }, [desktop]);
  async function change(id: SettingId, patch: Partial<LibraryOptions>, sort?: string) {
    if (!options || saving) return;
    setSaving(true);
    setError(undefined);
    try {
      const next = { ...options, ...patch };
      if (sort) {
        await invoke("change_collection", { change: { kind: "shelf_sort", id: 0, sort } });
        setShelfSort(sort);
      }
      await invoke("save_library_options", { options: next });
      setOptions(next);
    } catch (failure) { setError({ id, message: String(failure) }); }
    finally { setSaving(false); }
  }
  const errorFor = (id: SettingId) => error?.id === id ? error.message : undefined;
  return <section><h2>Library</h2>
    {!desktop && <p>Library preferences are available in the desktop app.</p>}
    <fieldset className="settings-card" disabled={saving || !options}><legend>Library view</legend>
      <SettingsField id="layout" error={errorFor("layout")}><select value={options?.layout ?? "grid"} onChange={event => void change("layout", { layout: event.target.value as LibraryOptions["layout"] })}>
        <option value="grid">Cover grid</option><option value="list">List</option>
      </select></SettingsField>
      <SettingsField id="cover" error={errorFor("cover")}><select value={options?.cover_size ?? 130} onChange={event => void change("cover", { cover_size: Number(event.target.value) })}>
        {[...new Set([105, 130, 165, 210, options?.cover_size ?? 130])].sort((a, b) => a - b).map(width => <option key={width} value={width}>{width} px</option>)}
      </select></SettingsField>
      <SettingsField id="sort" error={errorFor("sort")}><select value={options?.recent_order ? "recent" : shelfSort} onChange={event => {
        const sort = event.target.value;
        void change("sort", { recent_order: sort === "recent" }, sort === "recent" ? undefined : sort);
      }}>
        <option value="recent">Recently played first</option><option value="az">Title A–Z</option>
        <option value="za">Title Z–A</option><option value="playtime">Playtime</option>
      </select></SettingsField>
      <SettingsField id="installed" detail="Filters the Library home sidebar." error={errorFor("installed")}><input type="checkbox" checked={options?.installed_only ?? false}
        onChange={event => void change("installed", { installed_only: event.target.checked })} /></SettingsField>
    </fieldset>
    <fieldset className="settings-card" disabled={saving || !options}><legend>Playtime</legend>
      <SettingsField id="tracking" error={errorFor("tracking")}><input type="checkbox" checked={options?.tracking ?? false}
        onChange={event => void change("tracking", { tracking: event.target.checked })} /></SettingsField>
    </fieldset>
    {error && !error.id && <p role="alert">{error.message}</p>}
  </section>;
}
