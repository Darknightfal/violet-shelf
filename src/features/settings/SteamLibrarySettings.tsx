import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

export function SteamLibrarySettings({ desktop, refreshGames }: { desktop: boolean; refreshGames: () => Promise<void>; }) {
  const [account, setAccount] = useState("");
  const [connected, setConnected] = useState(false);
  const [savedAccount, setSavedAccount] = useState<string | null>(null);
  const [achievements, setAchievements] = useState(false);
  const [key, setKey] = useState("");
  const [busy, setBusy] = useState(false);
  const [loaded, setLoaded] = useState(!desktop);
  const [message, setMessage] = useState("");
  const [error, setError] = useState("");
  const [achievementError, setAchievementError] = useState("");
  useEffect(() => {
    if (!desktop) return;
    let current = true;
    void invoke<string | null>("steam_sync_account").then(saved => {
      if (current) { setAccount(saved ?? ""); setConnected(Boolean(saved)); setSavedAccount(saved); }
    }).catch(failure => { if (current) setError(String(failure)); })
      .finally(() => { if (current) setLoaded(true); });
    void invoke<boolean>("steam_achievements_enabled").then(enabled => { if (current) setAchievements(enabled); })
      .catch(failure => { if (current) setAchievementError(String(failure)); });
    return () => { current = false; };
  }, [desktop]);

  async function sync() {
    setBusy(true);
    setError("");
    setMessage("");
    try {
      const count = await invoke<number>("sync_steam_library", { account: account.trim(), key: key.trim() || null });
      setConnected(true);
      setSavedAccount(account.trim());
      setKey("");
      setMessage(`Synced ${count} Steam games.`);
      await refreshGames();
      try {
        setAchievements(await invoke<boolean>("steam_achievements_enabled"));
        setAchievementError("");
      } catch (failure) { setAchievementError(String(failure)); }
    } catch (failure) { setError(String(failure)); }
    finally { setBusy(false); }
  }

  async function disconnect() {
    setBusy(true);
    setError("");
    setMessage("");
    try {
      await invoke("disconnect_steam_library");
      setConnected(false);
      setSavedAccount(null);
      setAchievementError("");
      setAchievements(false);
      setAccount("");
      setKey("");
      setMessage("Steam Library Sync disconnected.");
      await refreshGames();
    } catch (failure) { setError(String(failure)); }
    finally { setBusy(false); }
  }

  async function toggleAchievements(enabled: boolean) {
    setBusy(true);
    setError("");
    setMessage("");
    try {
      await invoke("set_steam_achievements_enabled", { enabled });
      setAchievements(enabled);
      setAchievementError("");
    } catch (failure) { setAchievementError(String(failure)); }
    finally { setBusy(false); }
  }

  return <section className="steam-sync">
    <h2>Steam Library Sync</h2>
    <p>Opt in to add Steam achievements and owned Steam games to NYX.
      Get your API key at <button type="button" className="settings-text-link" disabled={!desktop} onClick={() => {
        void invoke("open_steam_api_key_page").catch(failure => setError(String(failure)));
      }}>steamcommunity.com/dev/apikey</button>. Your synced data is stored locally. You can remove it in Application Data.</p>
    <form className="game-actions" autoComplete="off" onSubmit={event => { event.preventDefault(); void sync(); }}>
      <label>SteamID64<input inputMode="numeric" maxLength={17} value={account} disabled={busy} onChange={event => setAccount(event.target.value)} /></label>
      <label>Steam Web API key<input type="password" maxLength={32} value={key} disabled={busy}
        placeholder={connected ? "Saved in Windows" : undefined} onChange={event => setKey(event.target.value)} /></label>
      <button className="primary-action" disabled={!desktop || !loaded || busy || !/^\d{17}$/.test(account.trim())
        || (key.trim() ? !/^[a-f0-9]{32}$/i.test(key.trim()) : savedAccount !== account.trim())}>
        {busy ? "Working…" : connected ? "Sync library" : "Connect and sync"}
      </button>
      {connected && <button type="button" disabled={busy} onClick={() => void disconnect()}>Disconnect</button>}
    </form>
    {error && <p role="alert">{error}</p>}
    {message && <p role="status">{message}</p>}
    <label className="steam-achievement-opt-in"><input type="checkbox" checked={achievements}
      disabled={!desktop || !loaded || !connected || busy} onChange={event => void toggleAchievements(event.target.checked)} />
      Enable Steam achievements</label>
    <p>NYX checks Steam games while visible, starting with recently played titles. View progress in Overview or Statistics.</p>
    {achievementError && <p role="alert">{achievementError}</p>}
    <p>Epic discovery currently uses local installation records.</p>
  </section>;
}
