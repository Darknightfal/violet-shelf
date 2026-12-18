import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { Game } from "./Library";

const clients = [
  { id: "steam", source: "Steam", name: "Steam", field: "App ID or Steam store link", action: "Install in Steam", handoff: "Steam install dialog" },
  { id: "epic", source: "Epic", name: "Epic Games Launcher", field: "Epic product slug or store link", action: "Open game in Epic", handoff: "Epic store page" },
  {
    id: "riot", source: "Riot", name: "Riot Client", field: "Game", action: "Open download page", handoff: "Official game page",
    choices: [["valorant", "VALORANT"], ["league", "League of Legends"], ["tft", "Teamfight Tactics"]]
  },
  { id: "xbox", source: "Xbox", name: "Xbox", field: "Microsoft Store product ID or link", action: "Open Microsoft Store game page", handoff: "Microsoft Store page" },
  { id: "ea", source: "EA", name: "EA app", field: "EA game link", action: "Open EA game page", handoff: "EA game page" },
  { id: "ubisoft", source: "Ubisoft", name: "Ubisoft Connect", field: "Ubisoft Connect game ID", action: "Install in Ubisoft Connect", handoff: "Ubisoft install request" },
  { id: "rockstar", source: "Rockstar", name: "Rockstar Games Launcher", field: "Rockstar Store game link", action: "Open Rockstar game page", handoff: "Rockstar Store page" },
  {
    id: "battle_net", source: "Battle.net", name: "Battle.net", field: "Game", action: "Open game in Battle.net", handoff: "Battle.net game page",
    choices: [["WoW", "World of Warcraft"], ["WoWC", "World of Warcraft Classic"], ["Fen", "Diablo IV"],
    ["D3", "Diablo III"], ["OSI", "Diablo II: Resurrected"], ["WTCG", "Hearthstone"], ["Pro", "Overwatch"],
    ["Hero", "Heroes of the Storm"], ["S1", "StarCraft"], ["S2", "StarCraft II"], ["W3", "Warcraft III: Reforged"],
    ["AUKS", "Call of Duty"]]
  },
] as const;

export function LauncherSupport() {
  return <section aria-labelledby="supported-launchers-heading">
    <h2 id="supported-launchers-heading">Launcher support</h2>
    <p>NYX detects and launches supported installed titles. Sign-in, downloads, and updates are handled by the original clients.</p>
    <div className="launcher-support-scroll" tabIndex={0} role="region" aria-labelledby="supported-launchers-heading">
      <table className="launcher-support-table" aria-labelledby="supported-launchers-heading">
        <thead><tr><th scope="col">Launcher</th><th scope="col">Installed games</th><th scope="col">Install handoff</th><th scope="col">Additional support</th></tr></thead>
        <tbody>{clients.map(client => <tr key={client.id}>
          <th scope="row">{client.id === "xbox" ? "Xbox / PC Game Pass" : client.name}</th>
          <td>Detect and launch</td><td>{client.handoff}</td>
          <td>{client.id === "steam" ? <>Uninstall in Steam<br />Owned library sync and achievements (opt-in)</> : <span aria-label="None">—</span>}</td>
        </tr>)}
          <tr><th scope="row">Lunar Client</th><td>Detect and open Lunar Client</td><td>Choose Minecraft in Lunar</td>
            <td>Playtime starts when the Minecraft game window opens.</td></tr>
        </tbody>
      </table>
    </div>
  </section>;
}

type Client = typeof clients[number];
type Handoff = "client" | "website" | "steam_install" | "client_install" | "game_page";

export function InstallGames({ desktop, game, games, onRescan, onOpenGame, rescanning }: {
  desktop: boolean;
  game?: Game;
  games: Game[] | null;
  onRescan: () => void;
  onOpenGame: (id: number) => void;
  rescanning: boolean;
}) {
  const [client, setClient] = useState<Client>(clients.find(entry => entry.source === game?.source) ?? clients[0]);
  const [reference, setReference] = useState(game?.source === "Steam" ? String(game.id) : "");
  const [opening, setOpening] = useState(false);
  const [message, setMessage] = useState("");
  const [error, setError] = useState("");
  const detected = games?.filter(item => item.source === client.source) ?? [];

  async function handoff(gameReference?: string) {
    if (!desktop || opening) return;
    setError("");
    setMessage("");
    setOpening(true);
    try {
      const result = await invoke<Handoff>("install_game", { client: client.id, gameReference: gameReference ?? null });
      const outcomes: Record<Handoff, string> = {
        client: `Opened ${client.name}. Select a game in its library to install it.`,
        website: `Opened the official ${client.name} website.`,
        steam_install: "Install request sent to Steam. Continue there to choose a drive and confirm.",
        client_install: `Install request sent to ${client.name}. Continue there to confirm.`,
        game_page: "Opened the game page. Continue there for the available download or install options.",
      };
      setMessage(outcomes[result]);
    } catch (failure) {
      setError(String(failure));
    } finally {
      setOpening(false);
    }
  }

  return <div className="install-workspace">
    <nav className="settings-navigation install-clients" aria-label="Game clients">
      {clients.map(item => <button type="button" key={item.id} disabled={opening}
        aria-current={item.id === client.id ? "true" : undefined} onClick={() => {
          setClient(item);
          setReference(item.source === "Steam" && game?.source === "Steam" ? String(game.id) : "");
          setError("");
          setMessage("");
        }}>
        {item.name}{games && <span>{games.filter(game => game.source === item.source && game.installation).length}</span>}
      </button>)}
    </nav>
    <section className="install-games">
      <h2>{client.name}</h2>
      <form className="game-actions" onSubmit={event => {
        event.preventDefault();
        if (reference.trim()) void handoff(reference.trim());
      }}>
        <label>{client.field}
          {"choices" in client ? <select value={reference} onChange={event => setReference(event.target.value)} disabled={opening}>
            <option value="">Choose a game</option>
            {client.choices.map(([id, title]) => <option key={id} value={id}>{title}</option>)}
          </select> : <input value={reference} maxLength={240} onChange={event => setReference(event.target.value)} disabled={opening} />}
        </label>
        <button className="primary-action" disabled={!desktop || opening || !reference.trim()}>{client.action}</button>
      </form>
      <div className="game-actions">
        <button type="button" disabled={!desktop || opening} onClick={() => void handoff()}>Open {client.name}</button>
        <button type="button" disabled={!desktop || rescanning} onClick={onRescan}>{rescanning ? "Scanning…" : "Rescan installed games"}</button>
      </div>
      {message && <p role="status">{message}</p>}
      {error && <p role="alert">{error}</p>}
      <h3>Detected games</h3>
      {detected.length ? <ul className="install-detected">{detected.map(item =>
        <li key={item.id}>
          <button type="button" onClick={() => onOpenGame(item.id)}>{item.name}</button>
          <span>{item.installation ? "Installed" : "Installation missing"}</span>
        </li>)}</ul> : <p>{rescanning ? "Looking for games…" : "No games detected for this client yet."}</p>}
    </section>
  </div>;
}
