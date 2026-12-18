# NYX

I built NYX so I could access my games from one place. Most of the code has been or was written with AI assistance over about a week (Version 0.1 -> 0.9.5). I have not personally reviewed the entire codebase, so expect bugs and use the software at your own risk.

NYX is a local-first Windows game launcher. It brings games from supported launchers and manually added apps into one library, with collections, custom artwork, and playtime tracking.

- **Games** — Organize and launch games from one library. NYX can open Steam’s install and uninstall dialogs. For other supported launchers, it can open a game page or launcher where available so you can continue the installation there.
- **Statistics** — See playtime by game and launcher. Steam library sync and achievements are optional and use your own Steam Web API key.
- **Storage** — Browse drive and folder usage and review recognized cleanup candidates before removing them.
- **Notes** — Organize notes in categories and optionally protect a category with a password.

NYX works alongside your existing launchers, which still handle accounts, entitlements, downloads, and online services. NYX stores its library settings, playtime, and notes locally. Online features contact the services they use.

## Build on Windows

You’ll need Windows 10 or 11, Node.js 20 or newer, the stable Rust MSVC toolchain, the Visual Studio C++ Build Tools with a Windows SDK, and Microsoft Edge WebView2.

```powershell
npm ci
npm run tauri:build
```

Open `src-tauri\target\release\nyx.exe`. For development with hot reload, run `npm run tauri:dev`.

This source build requires no account, activation key, or access to the invite-only release service. It stores its data in `%LOCALAPPDATA%\NYX Source` by default and keeps its Steam connection separate from the invite-only edition. To update a source build, pull the newer source and rebuild it. Signed installers and their automatic updates are distributed separately by invitation.

## Roadmap

In NYX 1.1, open Mod Manager to create Satisfactory profiles, organise them into categories and browse mods from ficsit.app. Close Satisfactory before applying a profile. NYX keeps the original Mods folder as NYX-Original-Mods and retains previous profile folders alongside it, which uses additional disk space. Only install mods you trust.
Minecraft mod support is planned for NYX and has no scheduled release version.

## Licence

NYX source is available under the [MIT License](LICENSE). Third-party dependencies retain their own licences.
