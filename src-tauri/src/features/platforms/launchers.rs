use prost::Message;
use serde::Deserialize;
use std::{
    collections::BTreeMap, ffi::OsStr, fs, io::{self, Read},
    os::windows::{ffi::OsStrExt, process::CommandExt},
    path::{Path, PathBuf}, process::Command,
};
use winreg::{enums::{HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY}, RegKey};

const UNINSTALL: &str = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall";
const UBISOFT_INSTALLS: &str = "SOFTWARE\\Ubisoft\\Launcher\\Installs";

pub(crate) struct Entry {
    pub key: String,
    pub name: String,
    pub source: &'static str,
    pub location: PathBuf,
    pub artwork: Option<PathBuf>,
    target: Target,
}

enum Target {
    Shell(String),
    Lunar(PathBuf),
    Rockstar(PathBuf),
    BattleNet { launcher: PathBuf, code: &'static str },
    Unavailable,
}

impl Entry {
    pub(crate) fn available(&self) -> bool {
        !matches!(self.target, Target::Unavailable)
    }

    pub(crate) fn launch(&self) -> Result<(), String> {
        match &self.target {
            Target::Shell(uri) => open_shell_target(uri),
            Target::Lunar(exe) => Command::new(exe).current_dir(&self.location)
                .spawn().map(|_| ()).map_err(|error| error.to_string()),
            Target::Rockstar(exe) => Command::new(exe)
                .current_dir(exe.parent().ok_or("Rockstar Launcher folder is unavailable.")?)
                .arg("-launchTitleInFolder").arg(&self.location)
                .spawn().map(|_| ()).map_err(|error| error.to_string()),
            Target::BattleNet { launcher, code } => Command::new(launcher)
                .arg(format!("--exec=launch {code}"))
                .spawn().map(|_| ()).map_err(|error| error.to_string()),
            Target::Unavailable => Err(format!("The {} launch handler is unavailable.", self.source)),
        }
    }
}

pub(crate) fn open_shell_target(target: &str) -> Result<(), String> {
    let wide: Vec<u16> = OsStr::new(target).encode_wide().chain([0]).collect();
    // Callers supply a launcher URI or a Windows application ID assembled from local install records.
    let result = unsafe {
        windows_sys::Win32::UI::Shell::ShellExecuteW(
            std::ptr::null_mut(), std::ptr::null(), wide.as_ptr(), std::ptr::null(),
            std::ptr::null(), windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        )
    } as isize;
    if result > 32 { Ok(()) } else { Err(format!("Windows could not open the launch target (code {result}).")) }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum InstallClient { Steam, Epic, Riot, Xbox, Ea, Ubisoft, Rockstar, BattleNet }

#[derive(serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum InstallHandoff { Client, Website, SteamInstall, ClientInstall, GamePage }

fn client_executable(name: &str, relative: &str, files: &[&str]) -> Option<PathBuf> {
    installed_programs().into_iter().filter(|program| program.name.eq_ignore_ascii_case(name))
        .filter_map(|program| absolute_dir(&program.location))
        .chain(["ProgramFiles", "ProgramFiles(x86)"].into_iter().filter_map(std::env::var_os)
            .map(|root| PathBuf::from(root).join(relative)))
        .find_map(|root| files.iter().find_map(|file| {
            let path = root.join(file);
            path.is_file().then_some(path)
        }))
}

fn start_client(executable: &Path) -> Result<(), String> {
    let directory = executable.parent().ok_or("The launcher folder is unavailable.")?;
    Command::new(executable).current_dir(directory).spawn()
        .map(|_| ()).map_err(|error| format!("Could not open the launcher: {error}"))
}

fn official_path<'a>(value: &'a str, prefixes: &[&str]) -> Option<&'a str> {
    let path = prefixes.iter().find_map(|prefix| value.strip_prefix(prefix))?
        .split(['?', '#']).next()?.trim_end_matches('/');
    (!path.is_empty() && path.len() <= 160 && path.split('/').all(|part|
        !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    )).then_some(path)
}

fn numeric_id(value: &str) -> Option<u32> {
    let id = value.trim_end_matches('/').split('/').next()?;
    if id.is_empty() || !id.bytes().all(|byte| byte.is_ascii_digit()) { return None; }
    id.parse::<u32>().ok().filter(|id| *id != 0)
}

fn game_install_target(client: InstallClient, reference: &str) -> Result<(String, InstallHandoff), String> {
    let reference = reference.trim();
    let target = match client {
        InstallClient::Steam => {
            let id = if reference.bytes().all(|byte| byte.is_ascii_digit()) {
                numeric_id(reference)
            } else {
                official_path(reference, &["https://store.steampowered.com/app/"]).and_then(numeric_id)
            }.ok_or("Enter a Steam App ID or Steam store link.")?;
            (format!("steam://install/{id}"), InstallHandoff::SteamInstall)
        }
        InstallClient::Ubisoft => {
            let id = reference.bytes().all(|byte| byte.is_ascii_digit()).then(|| numeric_id(reference)).flatten()
                .ok_or("Enter a numeric Ubisoft Connect game ID.")?;
            (format!("uplay://install/{id}"), InstallHandoff::ClientInstall)
        }
        InstallClient::Epic => {
            let slug = if reference.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-') {
                reference
            } else {
                official_path(reference, &["https://store.epicgames.com/en-US/p/", "https://store.epicgames.com/p/"])
                    .ok_or("Enter an Epic Games Store product link or slug.")?
            };
            if slug.is_empty() || slug.len() > 120 || slug.contains('/') {
                return Err("Enter a single Epic Games Store product slug.".into());
            }
            (format!("com.epicgames.launcher://store/product/{slug}"), InstallHandoff::GamePage)
        }
        InstallClient::Xbox => {
            let id = if reference.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
                reference
            } else {
                official_path(reference, &["https://www.xbox.com/en-US/games/store/", "https://www.xbox.com/en-GB/games/store/",
                    "https://apps.microsoft.com/detail/"]).and_then(|path| path.rsplit('/').next())
                    .ok_or("Enter an Xbox or Microsoft Store product ID.")?
            };
            if id.len() != 12 || !id.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
                return Err("Enter a 12-character Microsoft Store product ID.".into());
            }
            (format!("ms-windows-store://pdp/?ProductId={}", id.to_ascii_uppercase()), InstallHandoff::GamePage)
        }
        InstallClient::BattleNet => {
            let (_, code, _) = BATTLE_GAMES.iter().find(|(_, code, _)| code.eq_ignore_ascii_case(reference))
                .ok_or("Choose a supported Battle.net game.")?;
            (format!("battlenet://{code}"), InstallHandoff::GamePage)
        }
        InstallClient::Ea => {
            let path = official_path(reference, &["https://www.ea.com/games/"]).ok_or("Enter an EA game page from ea.com/games.")?;
            (format!("https://www.ea.com/games/{path}"), InstallHandoff::GamePage)
        }
        InstallClient::Rockstar => {
            let path = official_path(reference, &["https://store.rockstargames.com/game/"])
                .filter(|path| !path.contains('/')).ok_or("Enter a Rockstar Store game link.")?;
            (format!("https://store.rockstargames.com/game/{path}"), InstallHandoff::GamePage)
        }
        InstallClient::Riot => {
            let url = match reference {
                "valorant" => "https://playvalorant.com/en-us/download/",
                "league" => "https://www.leagueoflegends.com/en-us/download/",
                "tft" => "https://teamfighttactics.leagueoflegends.com/en-us/",
                _ => return Err("Choose a supported Riot game.".into()),
            };
            (url.into(), InstallHandoff::GamePage)
        }
    };
    Ok(target)
}

pub(crate) fn install_handoff(client: InstallClient, game_reference: Option<&str>) -> Result<InstallHandoff, String> {
    if let Some(reference) = game_reference {
        let (target, handoff) = game_install_target(client, reference)?;
        if matches!(client, InstallClient::Steam) {
            let executable = crate::steam_executable()?;
            let directory = executable.parent().ok_or("The Steam folder is unavailable.")?;
            Command::new(&executable)
                .current_dir(directory)
                .arg("-silent")
                .arg(&target)
                .spawn().map_err(|error| format!("Could not open Steam's install dialog: {error}"))?;
        } else {
            open_shell_target(&target)?;
        }
        return Ok(handoff);
    }
    let (executable, website) = match client {
        InstallClient::Steam => (crate::steam_executable().ok(), "https://store.steampowered.com/about/"),
        InstallClient::Epic => (client_executable("Epic Games Launcher", "Epic Games/Launcher", &[
            "Portal/Binaries/Win64/EpicGamesLauncher.exe", "Portal/Binaries/Win32/EpicGamesLauncher.exe",
        ]), "https://store.epicgames.com/download"),
        InstallClient::Riot => (crate::riot::client_executable()?, "https://www.riotgames.com/en"),
        InstallClient::Xbox => {
            if let Some(app) = xbox_registrations().ok().and_then(|snapshot| snapshot.apps.into_iter()
                .find(|entry| safe_aumid(&entry.app_id) && entry.app_id.starts_with("Microsoft.GamingApp_"))) {
                open_shell_target(&format!("shell:AppsFolder\\{}", app.app_id))?;
                return Ok(InstallHandoff::Client);
            }
            (None, "https://www.xbox.com/en-us/apps/xbox-app-on-pc")
        }
        InstallClient::Ea => (client_executable("EA app", "Electronic Arts/EA Desktop/EA Desktop", &["EADesktop.exe", "EA Desktop/EADesktop.exe"]),
            "https://www.ea.com/ea-app"),
        InstallClient::Ubisoft => (client_executable("Ubisoft Connect", "Ubisoft/Ubisoft Game Launcher", &["UbisoftConnect.exe", "upc.exe"]),
            "https://www.ubisoft.com/en-us/ubisoft-connect"),
        InstallClient::Rockstar => (rockstar_launcher(&installed_programs()), "https://www.rockstargames.com/rockstar-games-launcher"),
        InstallClient::BattleNet => (client_executable("Battle.net", "Battle.net", &["Battle.net.exe"]), "https://download.battle.net/desktop"),
    };
    if let Some(executable) = executable {
        start_client(&executable)?;
        Ok(InstallHandoff::Client)
    } else {
        open_shell_target(website)?;
        Ok(InstallHandoff::Website)
    }
}

fn launcher_target(uri: String, protocol: &str) -> Target {
    let handler = format!("{protocol}\\shell\\open\\command");
    if RegKey::predef(HKEY_CLASSES_ROOT).open_subkey(handler).is_ok() { Target::Shell(uri) }
    else { Target::Unavailable }
}

fn read_limited(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    fs::File::open(path)?.take(limit + 1).read_to_end(&mut data)?;
    if data.len() as u64 > limit {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "file exceeds the read limit"));
    }
    Ok(data)
}

fn read_xml(path: &Path) -> Option<String> {
    let bytes = read_limited(path, 2 * 1024 * 1024).ok()?;
    if bytes.starts_with(&[0xff, 0xfe]) {
        let chars: Vec<_> = bytes[2..].chunks_exact(2).map(|part| u16::from_le_bytes([part[0], part[1]])).collect();
        String::from_utf16(&chars).ok()
    } else {
        String::from_utf8(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes).to_vec()).ok()
    }
}

fn absolute_dir(value: &str) -> Option<PathBuf> {
    let path = PathBuf::from(value.trim().trim_matches('"'));
    (path.is_absolute() && path.is_dir()).then_some(path)
}

fn local_artwork(root: &Path, relative: &str) -> Option<PathBuf> {
    let root = fs::canonicalize(root).ok()?;
    let path = fs::canonicalize(root.join(relative)).ok()?;
    (path.starts_with(&root) && path.is_file()).then_some(path)
}

pub(crate) fn artwork(path: &Path) -> Option<Vec<u8>> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    if extension == "exe" {
        return crate::riot::icon_png(path);
    }
    let bytes = read_limited(path, 2 * 1024 * 1024).ok()?;
    (bytes.starts_with(b"\x89PNG\r\n\x1a\n") || bytes.starts_with(&[0xff, 0xd8, 0xff])).then_some(bytes)
}

struct Program {
    id: String,
    name: String,
    publisher: String,
    location: String,
    uninstaller: String,
    icon: String,
}

fn registry_views(path: &str) -> impl Iterator<Item = RegKey> + '_ {
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].into_iter().flat_map(move |hive| {
        [KEY_WOW64_64KEY, KEY_WOW64_32KEY].into_iter().filter_map(move |view| {
            RegKey::predef(hive).open_subkey_with_flags(path, KEY_READ | view).ok()
        })
    })
}

fn installed_programs() -> Vec<Program> {
    let mut programs = Vec::new();
    for root in registry_views(UNINSTALL) {
        for id in root.enum_keys().flatten() {
            let Ok(key) = root.open_subkey(&id) else { continue };
            let Ok(name) = key.get_value::<String, _>("DisplayName") else { continue };
            programs.push(Program {
                id, name, publisher: key.get_value("Publisher").unwrap_or_default(),
                location: key.get_value("InstallLocation").unwrap_or_default(),
                uninstaller: key.get_value("UninstallString").unwrap_or_default(),
                icon: key.get_value("DisplayIcon").unwrap_or_default(),
            });
        }
    }
    programs
}

fn program_icon(program: &Program, location: &Path) -> Option<PathBuf> {
    let value = program.icon.trim();
    let path = if let Some(quoted) = value.strip_prefix('"') { quoted.split('"').next()? }
        else { value.split(',').next()?.trim() };
    if !path.to_ascii_lowercase().ends_with(".exe") { return None }
    local_artwork(location, path)
}

fn add_ubisoft(entries: &mut BTreeMap<String, Entry>, programs: &[Program]) {
    for root in registry_views(UBISOFT_INSTALLS) {
        for id in root.enum_keys().flatten() {
            if id.is_empty() || id.len() > 12 || !id.bytes().all(|byte| byte.is_ascii_digit()) { continue }
            let Ok(info) = root.open_subkey(&id) else { continue };
            let Some(location) = info.get_value::<String, _>("InstallDir").ok().and_then(|p| absolute_dir(&p)) else { continue };
            let program = programs.iter().find(|entry| entry.id.eq_ignore_ascii_case(&format!("Uplay Install {id}")));
            let name = program.map(|entry| entry.name.clone())
                .or_else(|| info.get_value("DisplayName").ok())
                .or_else(|| location.file_name().map(|name| name.to_string_lossy().into_owned()));
            let Some(name) = name.filter(|name| !name.trim().is_empty()) else { continue };
            let artwork = program.and_then(|entry| program_icon(entry, &location));
            let key = format!("ubisoft:{id}");
            entries.entry(key.clone()).or_insert(Entry {
                key, name, location, artwork, source: "Ubisoft",
                target: launcher_target(format!("uplay://launch/{id}"), "uplay"),
            });
        }
    }
}

fn ea_offer(xml: &str) -> Option<String> {
    let document = roxmltree::Document::parse(xml).ok()?;
    document.descendants().find_map(|node| {
        if !node.tag_name().name().eq_ignore_ascii_case("contentID") { return None }
        let value = node.text()?.trim();
        if value.is_empty() || value.len() > 100 || !value.bytes().all(|byte|
            byte.is_ascii_alphanumeric() || matches!(byte, b':' | b'_' | b'-' | b'.')) { return None }
        Some(value.replace(':', "%3A"))
    })
}

fn add_ea(entries: &mut BTreeMap<String, Entry>, programs: &[Program]) {
    for entry in programs {
        let uninstall = entry.uninstaller.to_ascii_lowercase().replace('/', "\\");
        let publisher = entry.publisher.to_ascii_lowercase();
        if !uninstall.contains("eainstaller") && !publisher.contains("electronic arts") && publisher != "ea" {
            continue;
        }
        if uninstall.contains("steam://") || uninstall.contains("com.epicgames.launcher:") { continue }
        let location = absolute_dir(&entry.location).or_else(|| {
            let quoted = entry.uninstaller.trim_start().strip_prefix('"')?.split('"').next()?;
            let path = Path::new(quoted);
            let installer = path.parent()?;
            installer.file_name()?.to_str()?.eq_ignore_ascii_case("__installer")
                .then(|| installer.parent()).flatten().and_then(|dir| absolute_dir(dir.to_str()?))
        });
        let Some(location) = location else { continue };
        let Some(offer) = read_xml(&location.join("__Installer").join("installerdata.xml"))
            .and_then(|xml| ea_offer(&xml)) else { continue };
        let key = format!("ea:{offer}");
        let artwork = program_icon(entry, &location);
        entries.entry(key.clone()).or_insert(Entry {
            key, name: entry.name.clone(), location, artwork, source: "EA",
            target: launcher_target(format!("origin2://game/launch/?offerIds={offer}"), "origin2"),
        });
    }
}

fn rockstar_launcher(programs: &[Program]) -> Option<PathBuf> {
    programs.iter().filter(|entry| entry.name.eq_ignore_ascii_case("Rockstar Games Launcher"))
        .filter_map(|entry| absolute_dir(&entry.location))
        .chain(registry_views("SOFTWARE\\Rockstar Games\\Launcher")
            .filter_map(|key| key.get_value::<String, _>("InstallFolder").ok().and_then(|path| absolute_dir(&path))))
        .chain(["ProgramFiles", "ProgramFiles(x86)"].into_iter().filter_map(std::env::var_os)
            .map(|root| PathBuf::from(root).join("Rockstar Games").join("Launcher")))
        .map(|dir| dir.join("Launcher.exe"))
        .find(|path| path.is_file())
}

const ROCKSTAR_TITLES: &[(&str, &[&str])] = &[
    ("Grand Theft Auto V", &["PlayGTAV.exe", "GTAV.exe"]),
    ("Grand Theft Auto V Enhanced", &["GTA5_Enhanced.exe", "PlayGTAV.exe"]),
    ("Red Dead Redemption 2", &["PlayRDR2.exe", "RDR2.exe"]),
    ("Red Dead Redemption", &["RDR.exe"]),
    ("Grand Theft Auto IV", &["GTAIV.exe"]),
    ("Max Payne 3", &["MaxPayne3.exe"]),
    ("L.A. Noire", &["LANoire.exe", "LANLauncher.exe"]),
    ("Bully: Scholarship Edition", &["Bully.exe"]),
    ("Grand Theft Auto III – The Definitive Edition", &["Gameface/Binaries/Win64/LibertyCity.exe"]),
    ("Grand Theft Auto: Vice City – The Definitive Edition", &["Gameface/Binaries/Win64/ViceCity.exe"]),
    ("Grand Theft Auto: San Andreas – The Definitive Edition", &["Gameface/Binaries/Win64/SanAndreas.exe"]),
];

fn add_rockstar(entries: &mut BTreeMap<String, Entry>, programs: &[Program]) {
    let launcher = rockstar_launcher(programs);
    let mut locations = Vec::new();
    for root in registry_views("SOFTWARE\\Rockstar Games") {
        for name in root.enum_keys().flatten() {
            if let Some(location) = root.open_subkey(&name).ok()
                .and_then(|game| game.get_value::<String, _>("InstallFolder").ok())
                .and_then(|path| absolute_dir(&path))
            {
                locations.push((name, location));
            }
        }
    }
    for entry in programs {
        let publisher = entry.publisher.to_ascii_lowercase();
        let uninstall = entry.uninstaller.to_ascii_lowercase();
        if !publisher.contains("rockstar") || uninstall.contains("steam://") || uninstall.contains("com.epicgames.launcher:") {
            continue;
        }
        if let Some(location) = absolute_dir(&entry.location) {
            locations.push((entry.name.clone(), location));
        }
    }
    for (name, location) in locations {
        let name = name.replace(['®', '™'], "").replace(" - The Definitive Edition", " – The Definitive Edition");
        let title_name = name.trim().trim_end_matches(" Legacy");
        let Some((title, binaries)) = ROCKSTAR_TITLES.iter().find(|(title, _)| title.eq_ignore_ascii_case(title_name)) else { continue };
        let Some(artwork) = binaries.iter().find_map(|relative| local_artwork(&location, relative)) else { continue };
        let key = format!("rockstar:{}", title.to_ascii_lowercase());
        entries.entry(key.clone()).or_insert(Entry {
            key, name: (*title).into(), location, artwork: Some(artwork), source: "Rockstar",
            target: launcher.clone().map_or(Target::Unavailable, Target::Rockstar),
        });
    }
}

#[derive(Message)]
struct AgentDb {
    #[prost(message, repeated, tag = "1")]
    products: Vec<ProductInstall>,
}

#[derive(Message)]
struct ProductInstall {
    #[prost(string, tag = "2")]
    product_code: String,
    #[prost(message, optional, tag = "3")]
    settings: Option<ProductSettings>,
    #[prost(message, optional, tag = "4")]
    state: Option<ProductState>,
}

#[derive(Message)]
struct ProductSettings {
    #[prost(string, tag = "1")]
    install_path: String,
}

#[derive(Message)]
struct ProductState {
    #[prost(message, optional, tag = "1")]
    base: Option<BaseState>,
}

#[derive(Message)]
struct BaseState {
    #[prost(bool, tag = "1")]
    installed: bool,
}

const BATTLE_GAMES: &[(&str, &str, &str)] = &[
    ("wow", "WoW", "World of Warcraft"), ("wow_classic", "WoWC", "World of Warcraft Classic"),
    ("d3", "D3", "Diablo III"), ("fen", "Fen", "Diablo IV"),
    ("osi", "OSI", "Diablo II: Resurrected"), ("d1", "D1", "Diablo"),
    ("wtcg", "WTCG", "Hearthstone"), ("hero", "Hero", "Heroes of the Storm"),
    ("s1", "S1", "StarCraft"), ("s2", "S2", "StarCraft II"), ("w3", "W3", "Warcraft III: Reforged"),
    ("pro", "Pro", "Overwatch"), ("prometheus", "Pro", "Overwatch"),
    ("viper", "VIPR", "Call of Duty: Black Ops 4"),
    ("odin", "ODIN", "Call of Duty: Modern Warfare"), ("zeus", "ZEUS", "Call of Duty: Black Ops Cold War"),
    ("fore", "FORE", "Call of Duty: Vanguard"), ("auks", "AUKS", "Call of Duty"),
    ("anbs", "ANBS", "Diablo Immortal"), ("rtro", "RTRO", "Blizzard Arcade Collection"),
    ("lazr", "LAZR", "Call of Duty: Modern Warfare 2 Campaign Remastered"),
    ("lazarus", "LAZR", "Call of Duty: Modern Warfare 2 Campaign Remastered"),
    ("wlby", "WLBY", "Crash Bandicoot 4"),
];

fn battle_entry(entries: &mut BTreeMap<String, Entry>, programs: &[Program], code: &str, location: PathBuf) {
    let Some((_, launch_code, name)) = BATTLE_GAMES.iter().find(|entry| entry.0.eq_ignore_ascii_case(code)) else { return };
    let key = format!("battlenet:{}", launch_code.to_ascii_lowercase());
    let artwork = programs.iter().find(|program| absolute_dir(&program.location).as_ref() == Some(&location))
        .and_then(|program| program_icon(program, &location))
        .or_else(|| local_artwork(&location, &format!("{name} Launcher.exe")));
    let target = match launcher_target(format!("battlenet://{launch_code}"), "battlenet") {
        Target::Unavailable => programs.iter()
            .filter(|entry| entry.name.eq_ignore_ascii_case("Battle.net"))
            .filter_map(|entry| absolute_dir(&entry.location))
            .chain(["ProgramFiles(x86)", "ProgramFiles"].into_iter().filter_map(std::env::var_os)
                .map(|root| PathBuf::from(root).join("Battle.net")))
            .map(|root| root.join("Battle.net.exe"))
            .find(|path| path.is_file())
            .map_or(Target::Unavailable, |launcher| Target::BattleNet { launcher, code: launch_code }),
        protocol => protocol,
    };
    entries.entry(key.clone()).or_insert(Entry {
        key, name: (*name).into(), source: "Battle.net", location, artwork, target,
    });
}

fn add_battle(entries: &mut BTreeMap<String, Entry>, programs: &[Program]) -> Option<String> {
    let args = regex::Regex::new(r#"(?i)Battle\.net.*--uid="?([a-z0-9_]+)"#).expect("fixed Battle.net registry pattern");
    for entry in programs {
        let Some(location) = absolute_dir(&entry.location) else { continue };
        if let Some(captures) = args.captures(&entry.uninstaller) {
            battle_entry(entries, programs, &captures[1], location);
        }
    }
    let Some(root) = std::env::var_os("ProgramData") else { return None };
    let db = PathBuf::from(root).join("Battle.net").join("Agent").join("product.db");
    let data = match read_limited(&db, 8 * 1024 * 1024) {
        Ok(data) => data,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return None,
        Err(error) => return Some(format!("Battle.net install records: {error}")),
    };
    match AgentDb::decode(data.as_slice()) {
        Ok(db) => {
            for product in db.products {
                if !product.state.and_then(|state| state.base).is_some_and(|state| state.installed) { continue }
                if let Some(location) = product.settings.and_then(|settings| absolute_dir(&settings.install_path)) {
                    battle_entry(entries, programs, &product.product_code, location);
                }
            }
            None
        }
        Err(error) => Some(format!("Battle.net install records: {error}")),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct StorePackage { name: String, package_family_name: String, install_location: Option<String> }

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct StartApp { name: String, #[serde(rename = "AppID")] app_id: String }

#[derive(Deserialize)]
struct XboxSnapshot { packages: Vec<StorePackage>, apps: Vec<StartApp> }

fn xbox_registrations() -> Result<XboxSnapshot, String> {
    let root = std::env::var_os("SystemRoot").ok_or("Windows system directory is unavailable.")?;
    let powershell = PathBuf::from(root).join("System32/WindowsPowerShell/v1.0/powershell.exe");
    // Windows' built-in current-user package cmdlets read registrations, with no profile or user-supplied script text.
    let query = r#"[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
$ErrorActionPreference = 'Stop'
@{packages=@(Get-AppxPackage -PackageTypeFilter Main | Select-Object Name,PackageFamilyName,InstallLocation);apps=@(Get-StartApps | Select-Object Name,AppID)} | ConvertTo-Json -Compress -Depth 4"#;
    let output = Command::new(powershell).creation_flags(0x08000000)
        .args(["-NoProfile", "-NonInteractive", "-Command", query])
        .output().map_err(|error| error.to_string())?;
    if !output.status.success() { return Err("Windows package registration lookup failed.".into()) }
    serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())
}

struct XboxConfig { identity: String, artwork: Option<String> }

fn parse_xbox_config(xml: &str) -> Option<XboxConfig> {
    let xml = roxmltree::Document::parse(xml).ok()?;
    let identity = xml.descendants().find(|node| node.tag_name().name() == "Identity")?.attribute("Name")?;
    let visuals = xml.descendants().find(|node| node.tag_name().name() == "ShellVisuals");
    let artwork = visuals.and_then(|node|
        node.attribute("Square480x480Logo").or_else(|| node.attribute("Square150x150Logo"))).map(str::to_owned);
    Some(XboxConfig { identity: identity.into(), artwork })
}

fn xbox_config(folder: &Path) -> Option<XboxConfig> {
    parse_xbox_config(&read_xml(&folder.join("MicrosoftGame.config"))?)
}

fn xbox_folders() -> BTreeMap<String, PathBuf> {
    let mut folders = BTreeMap::new();
    for disk in sysinfo::Disks::new_with_refreshed_list().iter() {
        let root = disk.mount_point().join("XboxGames");
        let Ok(children) = fs::read_dir(root) else { continue };
        for child in children.flatten().filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir())) {
            let content = child.path().join("Content");
            if let Some(config) = xbox_config(&content) {
                folders.insert(config.identity.to_ascii_lowercase(), content);
            }
        }
    }
    folders
}

fn safe_aumid(value: &str) -> bool {
    let Some((family, application)) = value.split_once('!') else { return false };
    [family, application].iter().all(|part| !part.is_empty() && part.len() <= 160
        && part.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-')))
}

fn add_xbox(entries: &mut BTreeMap<String, Entry>) -> Result<(), String> {
    let registered = xbox_registrations()?;
    let folders = xbox_folders();
    for package in registered.packages {
        if package.name.eq_ignore_ascii_case("Microsoft.4297127D64EC6") { continue }
        let location = folders.get(&package.name.to_ascii_lowercase()).cloned()
            .or_else(|| package.install_location.as_deref().and_then(absolute_dir));
        let Some(location) = location else { continue };
        let config = xbox_config(&location);
        if config.is_none() && !package.name.eq_ignore_ascii_case("Microsoft.MinecraftUWP") {
            continue;
        }
        for app in registered.apps.iter().filter(|app| safe_aumid(&app.app_id) &&
            app.app_id.split_once('!').is_some_and(|(family, _)| family.eq_ignore_ascii_case(&package.package_family_name))) {
            if app.name.trim().is_empty() { continue }
            let key = format!("xbox:{}", app.app_id.to_ascii_lowercase());
            let artwork = config.as_ref().and_then(|config| config.artwork.as_deref())
                .and_then(|art| local_artwork(&location, art));
            entries.insert(key.clone(), Entry {
                key, name: app.name.clone(), location: location.clone(), artwork, source: "Xbox",
                target: Target::Shell(format!("shell:AppsFolder\\{}", app.app_id)),
            });
        }
    }
    Ok(())
}

pub(crate) struct Scan {
    pub entries: BTreeMap<String, Entry>,
    pub warnings: Vec<String>,
}

fn lunar_executable(programs: &[Program]) -> Option<PathBuf> {
    let mut roots = Vec::new();
    for program in programs.iter().filter(|p| p.name.eq_ignore_ascii_case("Lunar Client")
        || p.name.eq_ignore_ascii_case("Uninstall Lunar Client")) {
        if let Some(root) = absolute_dir(&program.location) { roots.push(root); }
        for value in [&program.icon, &program.uninstaller] {
            let cleaned = value.trim().trim_start_matches('"').split('"').next()?.split(',').next()?;
            if let Some(parent) = Path::new(cleaned).parent() { roots.push(parent.to_owned()); }
        }
    }
    for (variable, subpath) in [("LOCALAPPDATA", r"Programs\Lunar Client"), ("LOCALAPPDATA",r"Programs\lunarclient"),
        ("ProgramFiles","Lunar Client"), ("ProgramFiles(x86)","Lunar Client")] {
        if let Some(base) = std::env::var_os(variable) { roots.push(PathBuf::from(base).join(subpath)); }
    }
    roots.into_iter().filter(|root| root.is_absolute()).map(|root| root.join("Lunar Client.exe")).find(|exe|exe.is_file())
}

fn add_lunar(entries: &mut BTreeMap<String, Entry>, programs: &[Program]) {
    let Some(exe) = lunar_executable(programs) else { return };
    let Some(location) = exe.parent().map(Path::to_owned) else { return };
    let key = "lunar:minecraft".to_string();
    entries.insert(key.clone(), Entry {
        key, name: "Minecraft (Lunar Client)".into(), source: "Lunar Client", location,
        artwork: Some(exe.clone()), target: Target::Lunar(exe),
    });
}

pub(crate) fn scan(include_xbox: bool) -> Scan {
    let programs = installed_programs();
    let mut entries = BTreeMap::new();
    let mut warnings = Vec::new();
    add_lunar(&mut entries, &programs);
    add_ubisoft(&mut entries, &programs);
    add_ea(&mut entries, &programs);
    add_rockstar(&mut entries, &programs);
    if let Some(warning) = add_battle(&mut entries, &programs) { warnings.push(warning); }
    if include_xbox {
        if let Err(error) = add_xbox(&mut entries) { warnings.push(format!("Xbox: {error}")); }
    }
    Scan { entries, warnings }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lunar_custom_location() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("Lunar Client.exe");
        fs::write(&exe, []).unwrap();
        let record = Program { name:"Uninstall Lunar Client".into(), location:String::new(),
            icon:format!("\"{}\",0",dir.path().join("uninstallerIcon.ico").display()),
            publisher:String::new(), id:String::new(), uninstaller:String::new() };
        assert_eq!(lunar_executable(&[record]), Some(exe));
    }

    #[test]
    fn title_handoffs_build_only_expected_targets() {
        for (client, input, expected) in [
            (InstallClient::Steam, "https://store.steampowered.com/app/440/Team_Fortress_2/", "steam://install/440"),
            (InstallClient::Epic, "fortnite", "com.epicgames.launcher://store/product/fortnite"),
            (InstallClient::Xbox, "9nv0zmv5gb11", "ms-windows-store://pdp/?ProductId=9NV0ZMV5GB11"),
            (InstallClient::Ubisoft, "123", "uplay://install/123"),
            (InstallClient::BattleNet, "fen", "battlenet://Fen"),
            (InstallClient::BattleNet, "vipr", "battlenet://VIPR"),
            (InstallClient::Ea, "https://www.ea.com/games/the-sims/the-sims-4", "https://www.ea.com/games/the-sims/the-sims-4"),
            (InstallClient::Rockstar, "https://store.rockstargames.com/game/buy-gta-v", "https://store.rockstargames.com/game/buy-gta-v"),
            (InstallClient::Riot, "valorant", "https://playvalorant.com/en-us/download/"),
        ] {
            assert_eq!(game_install_target(client, input).unwrap().0, expected);
        }
        assert!(game_install_target(InstallClient::Steam, "0").is_err());
        assert!(game_install_target(InstallClient::Steam, "steam://run/440").is_err());
        assert!(game_install_target(InstallClient::Ea, "https://www.ea.com/games/../../bad").is_err());
        assert!(game_install_target(InstallClient::Rockstar, "https://store.rockstargames.com.evil.test/game/buy-gta-v").is_err());
        assert!(game_install_target(InstallClient::BattleNet, "fen?x=y").is_err());
        assert!(serde_json::from_str::<InstallClient>("\"standalone\"").is_err());
    }

    #[test]
    fn parses_ea_offers_and_rejects_uri_injection() {
        assert_eq!(ea_offer("<root><contentID>OFB-EAST:123</contentID></root>").as_deref(), Some("OFB-EAST%3A123"));
        assert_eq!(ea_offer("<root><contentID>A&amp;next=other</contentID></root>"), None);
    }

    #[test]
    fn xbox_config_and_aumid_are_separate_from_unrelated_app_links() {
        let config = parse_xbox_config(r#"<Game><Identity Name="Publisher.Game"/><ShellVisuals Square150x150Logo="Art.png"/></Game>"#).unwrap();
        assert_eq!(config.identity, "Publisher.Game");
        assert_eq!(config.artwork.as_deref(), Some("Art.png"));
        assert!(safe_aumid("Publisher.Game_1234!Game"));
        assert!(!safe_aumid("steam://rungameid/12"));
    }

    #[test]
    fn battle_db_decodes_install_flag_and_directory() {
        let db = AgentDb { products: vec![ProductInstall {
            product_code: "fen".into(), settings: Some(ProductSettings { install_path: "D:/Games/Diablo IV".into() }),
            state: Some(ProductState { base: Some(BaseState { installed: true }) }),
        }] };
        let decoded = AgentDb::decode(db.encode_to_vec().as_slice()).unwrap();
        assert_eq!(decoded.products[0].product_code, "fen");
        assert!(decoded.products[0].state.as_ref().unwrap().base.as_ref().unwrap().installed);
    }

    #[test]
    #[ignore = "read-only check of launchers installed on the current PC"]
    fn inspect_local_game_registrations() {
        let result = scan(true);
        for game in result.entries.values() {
            println!("{}: {} (launch route {}, artwork {})", game.source, game.name, game.available(),
                game.artwork.as_deref().and_then(artwork).is_some());
        }
        for warning in result.warnings { println!("{warning}"); }
    }
}
