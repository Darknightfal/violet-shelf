import { useRef } from "react";
import { version } from "../../../package.json";

// Add each shipped release at the top. The inbox shows the five newest entries.
const releases = [
  { version: "1.1.5", changes: ["Improved Satisfactory mod search and added formatted descriptions, images and links."] },
  { version: "1.1.4", changes: ["Share Satisfactory mod profiles using Export profile and Import profile in Mod Manager.","Profiles include artwork, category, mod versions and enabled states. Share manual mod archives separately."] },
  { version: "1.1.3", changes: ["Enable or disable Satisfactory mods and see their status in Games.","View mod details, import individual local mods and remove multiple mods at once.","Deleting a profile now offers to recycle its linked mod folders."] },
  { version: "1.1.1", changes: ["Fixed Satisfactory mod folders so Structural Solutions, Factory Props and other GameFeature mods load correctly. Added installed dependency details and profile repair options."] },
  { version: "1.1.0", changes: ["Added Satisfactory profiles, custom pictures, sortable categories and mod installation from ficsit.app.", "NYX checks mod compatibility and downloads up to three packages at once.", "Added Lunar Client detection. Minecraft playtime starts when the game window opens.", "Added notification controls and spelling suggestions in Notes."] },
  { version: "1.0.0", changes: ["The Games page stays in place while a game’s right-click menu is open."] },
  {
    version: "0.9.5", changes: [
      "Fixed playtime tracking across midnight, updated the daily average, and excluded opted-out games from the longest-session stat.",
      "Added password-free deletion for locked Notes categories with two confirmations.",
      "Removed unused accessibility settings.",
    ]
  },
  {
    version: "0.9.4", changes: [
      "Added Remove from library for games you added manually.",
      "Recent Games scrolls to the first card once it detects a newly opened game at the front of the shelf.",
    ]
  },
  { version: "0.9.3", changes: ["UI bug patches"] },
  {
    version: "0.9.2",
    changes: ["Updated how NYX tracks playtime"],
  },
  {
    version: "0.9.1",
    changes: [
      "Updated the bundled SQLite database engine to fix a local memory-disclosure vulnerability.",
      "Added a What’s new inbox beside Notifications with the latest five release notes.",
    ],
  },
  {
    version: "0.9.0",
    changes: [
      "Improved library scrolling, game hover cards and Steam achievement displays.",
      "Corrected launcher playtime totals to respect games excluded from overall playtime.",
    ],
  },
  {
    version: "0.7.5",
    changes: [
      "Added Notes with categories and optional password protection and encryption.",
      "Added the option to move NYX application data to another drive or folder.",
    ],
  },
  {
    version: "0.5.2",
    changes: [
      "Added invite-key activation and licence checks on a full startup.",
      "Added a per-game option to keep tracking playtime while excluding it from overall totals.",
    ],
  },
  {
    version: "0.5.1",
    changes: ["Clarified invite status in Settings, added invite-format validation and improved private update downloads."],
  },
];

export function UpdateInbox({ beforeOpen }: { beforeOpen: () => void; }) {
  const dialog = useRef<HTMLDialogElement>(null);

  return (
    <div className="update-inbox" data-tauri-drag-region="false">
      <button type="button" className="update-inbox-trigger" aria-label="What’s new" title="What’s new"
        aria-haspopup="dialog" onClick={() => {
          beforeOpen();
          dialog.current?.showModal();
        }}>
        <svg viewBox="0 0 24 24" width="17" height="17" fill="none" stroke="currentColor"
          strokeWidth="1.65" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
          <path d="M3 13l3-8h12l3 8v6H3zm0 0h5l2 3h4l2-3h5" />
        </svg>
      </button>
      <dialog className="category-dialog update-inbox-dialog" ref={dialog} aria-labelledby="update-inbox-title">
        <header>
          <h2 id="update-inbox-title">What’s new</h2>
          <form method="dialog"><button type="submit" autoFocus>Close</button></form>
        </header>
        <div className="update-inbox-history" tabIndex={0} role="region" aria-label="Release notes">
          {releases.slice(0, 5).map(release => (
            <section key={release.version}>
              <h3>NYX {release.version}{release.version === version && <small>Current version</small>}</h3>
              <ul>{release.changes.map(change => <li key={change}>{change}</li>)}</ul>
            </section>
          ))}
        </div>
      </dialog>
    </div>
  );
}
