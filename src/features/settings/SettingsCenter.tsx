import { useEffect, useRef, useState, type ReactNode } from "react";
import { AccentPicker } from "./AccentPicker";
import { OverlaySettings } from "../overlay/GameOverlay";
import { SettingsField, settings, type SettingId } from "./SettingsRows";

export const defaults = {
  theme: "Midnight", customTheme: "#54538a", accent: "Nebula", customAccent: "#8b5cf6", density: "Standard", corners: "Rounded",
  motion: true, hover: true, contrast: false, unread: true, notifyInstall: true, notifyStop: true, notifyMods: true, notifyModErrors: true,
  startupPage: "Overview", scale: "100%", navigation: "Expand on hover",
};
export type Preferences = typeof defaults;
const choices = {
  theme: ["Midnight", "Obsidian", "Eclipse", "Light", "System", "Custom"],
  accent: ["Nebula", "Blue", "Mint", "Rose", "Amber", "Custom"],
  density: ["Compact", "Standard", "Spacious"], corners: ["Sharp", "Subtle", "Rounded"],
  startupPage: ["Overview", "Games", "Last tab"], scale: ["90%", "100%", "110%", "125%"],
  navigation: ["Expand on hover", "Always expanded", "Icons only"],
};
export function loadPreferences(): Preferences {
  const result = { ...defaults };
  try {
    const saved = JSON.parse(localStorage.getItem("nyx.preferences") ?? "{}");
    for (const key of Object.keys(choices) as (keyof typeof choices)[]) {
      if (choices[key].includes(saved[key])) result[key] = saved[key];
    }
    for (const key of ["motion", "contrast", "unread", "notifyInstall", "notifyStop", "notifyMods", "notifyModErrors"] as const) {
      if (typeof saved[key] === "boolean") result[key] = saved[key];
    }
    if (typeof saved.expandedGameHover === "boolean") result.hover = saved.expandedGameHover;
    for (const key of ["customAccent", "customTheme"] as const) {
      if (typeof saved[key] === "string" && /^#[0-9a-f]{6}$/i.test(saved[key])) result[key] = saved[key];
    }
  } catch { return result; }
  return result;
}

const sections = [
  { group: "Application", items: [["general", "General"], ["appearance", "Appearance"]] },
  { group: "Features", items: [["library", "Library"], ["overlay", "Game overlay"], ["platforms", "Platforms", "steam sync api key achievements"]] },
  { group: "System", items: [["notifications", "Notifications"], ["data", "Application Data", "clear delete playtime backup export import"]] },
];

export function SettingsCenter({ desktop, preferences, change, general, library, platforms, data }: {
  desktop: boolean;
  preferences: Preferences;
  change: (patch: Partial<Preferences>) => void;
  general: ReactNode;
  library: ReactNode;
  platforms: ReactNode;
  data: ReactNode;
}) {
  const [section, setSection] = useState("general");
  const [query, setQuery] = useState("");
  const [highlighted, setHighlighted] = useState<SettingId>();
  const content = useRef<HTMLDivElement>(null);
  const search = query.trim().toLocaleLowerCase();
  const activeGroup = sections.find(group => group.items.some(item => item[0] === section));
  const label = activeGroup?.items.find(item => item[0] === section)?.[1];
  const sectionNames = new Map(sections.flatMap(group => group.items.map(([id, name]) => [id, name])));
  const matches = (value: string) => search.split(/\s+/).every(word => value.toLocaleLowerCase().includes(word));
  const results = (Object.entries(settings) as [SettingId, typeof settings[SettingId]][])
    .filter(([, [owner, title, aliases]]) => matches(`${title} ${aliases} ${sectionNames.get(owner)}`))
    .sort((a, b) => Number(b[1][1].toLocaleLowerCase().includes(search)) - Number(a[1][1].toLocaleLowerCase().includes(search)));
  const matchingSections = sections.flatMap(group => group.items).filter(([, name, aliases]) => matches(`${name} ${aliases ?? ""}`));

  useEffect(() => {
    if (!highlighted) return;
    const row = content.current?.querySelector<HTMLElement>(`#setting-${highlighted}`);
    if (!row) return;
    row.classList.add("settings-search-match");
    row.scrollIntoView({ block: "nearest", inline: "nearest" });
    row.focus({ preventScroll: true });
    return () => row.classList.remove("settings-search-match");
  }, [highlighted, section]);

  function open(owner: string, id?: SettingId) {
    setSection(owner);
    setHighlighted(id);
    setQuery("");
    if (id === highlighted && owner === section) content.current?.querySelector<HTMLElement>(`#setting-${id}`)?.focus();
  }

  const toggle = (key: "hover" | "unread" | "notifyInstall" | "notifyStop" | "notifyMods" | "notifyModErrors") => <SettingsField id={key}>
    <input type="checkbox" checked={preferences[key]} onChange={event => change({ [key]: event.target.checked })} />
  </SettingsField>;
  const select = (key: "density" | "corners" | "scale" | "navigation") => <SettingsField id={key}>
    <select value={preferences[key]} onChange={event => change({ [key]: event.target.value })}>
      {choices[key].map(value => <option key={value}>{value}</option>)}
    </select></SettingsField>;

  return <div className="settings-center">
    <nav className="settings-center-nav" aria-label="Settings sections">
      <input type="search" aria-label="Search settings" placeholder="Search settings" value={query} onChange={event => setQuery(event.target.value)}
        onKeyDown={event => {
          if (event.key !== "Enter" || !search) return;
          if (results[0]) open(results[0][1][0], results[0][0]);
          else if (matchingSections[0]) open(matchingSections[0][0]);
        }} />
      {search ? <div className="settings-search-results" aria-label="Settings search results">
        {results.map(([id, [owner, title]]) => <button type="button" key={id} onClick={() => open(owner, id)}>
          <span>{title}</span><small>{sectionNames.get(owner)}</small></button>)}
        {matchingSections.filter(([id]) => !results.some(([, [owner]]) => owner === id)).map(([id, name]) =>
          <button type="button" key={id} onClick={() => open(id)}>{name}</button>)}
        {!results.length && !matchingSections.length && <p>No matching settings.</p>}
      </div> : sections.map(group => <div key={group.group}><h2>{group.group}</h2>
        {group.items.map(([id, name]) => <button type="button" key={id} aria-current={section === id ? "true" : undefined}
          onClick={() => open(id)}>{name}</button>)}
      </div>)}
    </nav>
    <div className="settings-center-content" ref={content}>
      <p className="settings-crumb">Settings / {activeGroup?.group} / {label}</p>
      {section === "general" && general}
      {section === "library" && library}
      {section === "overlay" && <OverlaySettings desktop={desktop} />}
      {section === "platforms" && platforms}
      {section === "data" && data}
      {section === "appearance" && <section className="appearance-settings"><h2>Appearance</h2>
        <fieldset className="settings-card"><legend>Colours</legend>
          <fieldset id="setting-theme" tabIndex={-1} className="appearance-choices"><legend>Theme</legend>
            {choices.theme.filter(theme => theme !== "Custom").map(theme => <button key={theme} type="button" className="theme-choice"
              aria-pressed={preferences.theme === theme} onClick={() => change({ theme })}>
              <span className="theme-sample" data-preview-theme={theme} aria-hidden="true"><i /><i /><i /></span>
              {theme === "System" ? "Follow Windows" : theme}
            </button>)}
          </fieldset>
          <div id="setting-themeColour" tabIndex={-1} className="settings-row">
            <span className="settings-row-label"><strong>Custom theme colour</strong><small>Tints the background and panels.</small></span>
            <AccentPicker colour={preferences.customTheme} selected={preferences.theme === "Custom"} label="Custom theme colour"
              onSave={customTheme => change({ theme: "Custom", customTheme })} />
          </div>
          <fieldset id="setting-accent" tabIndex={-1} className="appearance-choices accent-choices"><legend>Accent colour</legend>
            {choices.accent.filter(accent => accent !== "Custom").map(accent => <button key={accent} type="button"
              aria-pressed={preferences.accent === accent} onClick={() => change({ accent })}>
              <span className="accent-swatch" data-preview-accent={accent} aria-hidden="true" />{accent}
            </button>)}
            <AccentPicker colour={preferences.customAccent} selected={preferences.accent === "Custom"}
              onSave={customAccent => change({ accent: "Custom", customAccent })} />
          </fieldset>
        </fieldset>
        <fieldset className="settings-card"><legend>Layout</legend>{select("density")}{select("corners")}
          {select("scale")}{select("navigation")}{toggle("hover")}</fieldset>
        <div className="settings-reset"><button type="button" onClick={() => {
          const { theme, customTheme, accent, customAccent, density, corners, hover, scale, navigation } = defaults;
          change({ theme, customTheme, accent, customAccent, density, corners, hover, scale, navigation });
        }}>Reset appearance</button></div>
      </section>}
      {section === "notifications" && <section><h2>Notifications</h2><fieldset className="settings-card"><legend>Notification tray</legend>{toggle("unread")}</fieldset>
        <fieldset className="settings-card"><legend>Games</legend>{toggle("notifyInstall")}{toggle("notifyStop")}</fieldset>
        <fieldset className="settings-card"><legend>Mod Manager</legend>{toggle("notifyMods")}{toggle("notifyModErrors")}</fieldset></section>}
    </div>
  </div>;
}
