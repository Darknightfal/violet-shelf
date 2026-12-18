import type { ReactNode } from "react";

export const settings = {
  windows: ["general", "Start NYX with Windows", "automatically on sign in login boot"],
  tray: ["general", "Start in the system tray", "launch minimized hidden startup"],
  startup: ["general", "Open on startup", "first page overview games last tab default"],
  close: ["general", "Close to the system tray", "exit quit hide window"],
  discovery: ["general", "Detect games and drives on startup", "rescan discovery mounted storage"],
  layout: ["library", "Library layout", "list grid covers"],
  cover: ["library", "Cover width", "size thumbnails artwork"],
  sort: ["library", "All games sort", "order recently played title alphabetical playtime"],
  installed: ["library", "Installed games only", "uninstalled filter library home sidebar"],
  tracking: ["library", "Record game playtime", "track sessions statistics history"],
  overlayEnabled: ["overlay", "Enable game overlay", "performance monitor hud cpu ram session"],
  overlayPosition: ["overlay", "Overlay position", "corner top bottom center placement preview"],
  overlayOrder: ["overlay", "Overlay metrics and order", "cpu ram session arrange preview gpu temperature"],
  theme: ["appearance", "Theme", "midnight light obsidian eclipse system follow windows preset"],
  themeColour: ["appearance", "Custom theme colour", "color background panels surface hex tint"],
  accent: ["appearance", "Accent colour", "color custom swatch hex highlight"],
  density: ["appearance", "Interface density", "compact standard spacious whitespace spacing"],
  corners: ["appearance", "Corner style", "sharp rounded borders"],
  scale: ["appearance", "Interface scale", "zoom text size accessibility"],
  navigation: ["appearance", "Navigation sidebar", "icons only expand hover navigation labels"],
  hover: ["appearance", "Expanded game hover", "preview card effects"],
  notifyInstall: ["notifications", "Steam install requests", "game installation"],
  notifyStop: ["notifications", "Game close and force quit requests", "stop game"],
  notifyMods: ["notifications", "Profiles applied or restored", "mod manager success"],
  notifyModErrors: ["notifications", "Profile installation failures", "mod manager errors downloads"],
  unread: ["notifications", "Show unread notification badge", "bell unread alerts"],
} as const;

export type SettingId = keyof typeof settings;

export function SettingsField({ id, children, detail, error, label = true }: {
  id: SettingId; children: ReactNode; detail?: string; error?: string; label?: boolean;
}) {
  const Row = label ? "label" : "div";
  return <Row id={`setting-${id}`} className="settings-row" tabIndex={-1}>
    <span className="settings-row-label"><strong>{settings[id][1]}</strong>{detail && <small>{detail}</small>}
      {error && <small className="settings-row-error" role="alert">{error}</small>}</span>
    {children}
  </Row>;
}
