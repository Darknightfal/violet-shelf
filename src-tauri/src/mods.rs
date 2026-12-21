pub(crate) mod management;
pub(crate) mod sharing;
use reqwest::{Client, Response};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, VecDeque}, fs,
    io::{Read, Seek, Write}, os::windows::fs::MetadataExt,
    path::{Path, PathBuf}, time::Duration,
};
use tauri::{AppHandle, Manager};

type Result<T> = std::result::Result<T, String>;
const API: &str = "https://api.ficsit.app";
const FIELDS: &str = "name mod_reference compatibility{EA{state note} EXP{state note}} logo short_description downloads tags{name} authors{user{username}} versions(filter:{limit:12}){id version approved stability game_version dependencies{mod_id condition optional} targets{targetName hash size}}";
static INSTALL: tauri::async_runtime::Mutex<()> = tauri::async_runtime::Mutex::const_new(());

#[tauri::command]
pub(crate) async fn mod_profiles(app: AppHandle, data: Option<String>) -> Result<Option<String>> {
    if data.as_ref().is_some_and(|s| s.len() > 16 * 1024 * 1024 || serde_json::from_str::<Value>(s).is_err()) {
        return Err("Profile data is invalid or exceeds 16 MiB.".into());
    }
    crate::with_database(app, move |db| {
        db.execute_batch("CREATE TABLE IF NOT EXISTS satisfactory_profiles (id INTEGER PRIMARY KEY, data TEXT NOT NULL)")?;
        if let Some(data) = data {
            db.execute("INSERT OR REPLACE INTO satisfactory_profiles VALUES (1, ?1)", [data])?;
            return Ok(None);
        }
        db.query_row("SELECT data FROM satisfactory_profiles WHERE id=1", [], |row| row.get(0)).optional()
    }).await
}

fn client() -> Result<Client> {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
    Client::builder().user_agent("NYX/1.1 Satisfactory mod manager")
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            let url = attempt.url();
            if attempt.previous().len() < 4 && url.scheme() == "https" && url.port().is_none()
                && matches!(url.host_str(), Some("storage.ficsit.app" | "api.ficsit.app")) {
                attempt.follow()
            } else { attempt.stop() }
        }))
        .timeout(Duration::from_secs(180)).connect_timeout(Duration::from_secs(10))
        .build().map_err(|_| "Could not initialise the mod client.".into())
}

async fn read(mut response: Response, limit: usize) -> Result<Vec<u8>> {
    if !response.status().is_success() { return Err(format!("ficsit.app returned HTTP {}.", response.status())); }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "Download interrupted.")? {
        if bytes.len() + chunk.len() > limit { return Err("Response exceeds the permitted size.".into()); }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

async fn query(client: &Client, query: String, variables: Value) -> Result<Value> {
    let response = client.post(format!("{API}/v2/query")).timeout(Duration::from_secs(25))
        .header("Content-Type", "application/json")
        .body(json!({"query":query,"variables":variables}).to_string())
        .send().await.map_err(|_| "Cannot reach ficsit.app. Check your connection.")?;
    let body: Value = serde_json::from_slice(&read(response, 5_000_000).await?).map_err(|_| "Invalid catalogue response.")?;
    if body.get("errors").is_some() || !body["data"].is_object() { return Err("The mod catalogue rejected the request.".into()); }
    Ok(body["data"].clone())
}

fn valid_id(value: &str) -> bool {
    !value.is_empty() && value.len() <= 100 && value.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && safe_component(value)
}

#[tauri::command]
pub(crate) fn open_mod_link(url: String) -> Result<()> {
    let parsed = reqwest::Url::parse(&url).map_err(|_| "Invalid link.")?;
    if parsed.scheme() != "https" || parsed.port().is_some() || parsed.domain().is_none()
        || !parsed.username().is_empty() || parsed.password().is_some() || url.len() > 2048 {
        return Err("Only HTTPS web links are supported.".into());
    }
    crate::launchers::open_shell_target(parsed.as_str())
}

#[cfg(test)]
#[test]
#[ignore = "Requires the live catalogue"]
fn territorial_rights_search() {
    let page = tauri::async_runtime::block_on(browse_mods("Territorial Rights".into(), 0, vec![], None)).unwrap();
    assert_eq!(page["mods"][0]["name"], "Territorial Rights");
}

#[tauri::command]
pub(crate) async fn browse_mods(search: String, offset: u32, references: Vec<String>, tag: Option<String>) -> Result<Value> {
    if search.len() > 300 || offset > 100_000 || references.len() > 24 || !references.iter().all(|s| valid_id(s)) {
        return Err("Invalid mod search.".into());
    }
    let mut filter = json!({"limit":24,"offset":offset,"order_by":"downloads","order":"desc"});
    if !search.trim().is_empty() && references.is_empty() {
        let key = search.split_whitespace().collect::<String>().to_ascii_lowercase();
        match key.as_str() {
            "satisfactory+" | "satisfactoryplus" | "sf+" | "sfp" | "sfplus" => {
                filter["references"] = json!(["SatisfactoryPlus"]);
            }
            _ => {
                filter["order_by"] = json!("search");
                filter["search"] = json!(search.trim());
            }
        }
    }
    if !references.is_empty() { filter["references"] = json!(references); }
    if let Some(tag) = tag {
        if !valid_id(&tag) { return Err("Unknown mod tag.".into()); }
        filter["tagIDs"] = json!([tag]);
    }
    let result = query(&client()?, format!("query($filter:ModFilter!){{getTags(filter:{{limit:100}}){{id name}} getMods(filter:$filter){{count mods{{{FIELDS}}}}}}}"),json!({"filter":filter})).await?;
    if !result["getMods"]["mods"].is_array() { return Err("No catalogue response.".into()); }
    Ok(json!({"mods":result["getMods"]["mods"],"count":result["getMods"]["count"],"tags":result["getTags"]}))
}

#[derive(Serialize)]
pub(crate) struct Installation {
    path: PathBuf,
    build: u64,
    active: Option<String>,
    original: bool,
    disabled: bool,
    enabled: bool,
    packages: BTreeMap<String,String>,
    misplaced: Vec<String>,
}

fn locate(app: &AppHandle, source: &str) -> Result<Installation> {
    let root = match source {
        "Steam" => crate::read_steam_games()?.into_iter().find(|g| g.id == 526870).and_then(|g| g.installation),
        "Epic" => crate::epic::installed(&app.path().local_data_dir().map_err(|e| e.to_string())?)?
            .into_values().find(|g| g.name.eq_ignore_ascii_case("Satisfactory")).map(|g| g.location),
        _ => None,
    }.ok_or("Choose an installed copy of Satisfactory.")?;
    let path = root.join("FactoryGame");
    if !root.join("FactoryGame.exe").is_file() && !root.join("FactoryGameSteam.exe").is_file()
        && !root.join("FactoryGameEGS.exe").is_file() { return Err("Satisfactory executable not found.".into()); }
    check_dir(&path)?;
    let platform = if source == "Steam" { "Steam" } else { "EGS" };
    let file = path.join(format!("Binaries/Win64/FactoryGame{platform}-Win64-Shipping.modules"));
    let modules: Value = serde_json::from_slice(&fs::read(file).map_err(|_| "Could not read the game build.")?).map_err(|_| "Invalid game build.")?;
    let build = modules["BuildId"].as_str().and_then(|s| s.parse().ok()).ok_or("Unknown game build.")?;
    let (folder,disabled)=management::state(&path);
    let active = marker(&folder);
    let original = path.join("NYX-Original-Mods").is_dir();
    let packages = installed_packages(&folder);
    let enabled = if disabled { !installed_packages(&path.join("Mods")).is_empty() } else { !packages.is_empty() };
    let misplaced = if active.is_some() { misplaced_features(&folder) } else { Vec::new() };
    Ok(Installation {path, build, active, original, packages, misplaced, disabled, enabled})
}

#[tauri::command]
pub(crate) async fn mod_installation(app: AppHandle, source: String) -> Result<Installation> {
    tauri::async_runtime::spawn_blocking(move || locate(&app, &source)).await.map_err(error)?
}

fn error(e: impl std::fmt::Display) -> String { e.to_string() }

fn descriptors(root: &Path) -> BTreeMap<String,Value> {
    let mut packages = BTreeMap::new();
    if check_dir(root).is_err() { return packages; }
    let Ok(entries) = fs::read_dir(root) else { return packages };
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else { continue };
        if !valid_id(&name) || name.eq_ignore_ascii_case("GameFeatures") || check_dir(&entry.path()).is_err() { continue; }
        let file = entry.path().join(format!("{name}.uplugin"));
        let Ok(meta) = fs::symlink_metadata(&file) else { continue };
        if !meta.is_file() || meta.len() > 1024*1024 || meta.file_attributes() & 0x400 != 0 { continue; }
        let Ok(bytes) = fs::read(file) else { continue };
        let Ok(data) = serde_json::from_slice::<Value>(bytes.strip_prefix(&[0xef,0xbb,0xbf]).unwrap_or(&bytes)) else { continue };
        packages.insert(name,data);
    }
    packages
}

fn installed_packages(root:&Path) -> BTreeMap<String,String> {
    let mut packages = BTreeMap::new();
    for (folder,feature) in [(root.to_path_buf(),false),(root.join("GameFeatures"),true)] {
        for (name,data) in descriptors(&folder) {
            if (data["GameFeature"] == true) == feature {
                packages.insert(name,data["VersionName"].as_str().unwrap_or("unknown").to_owned());
            }
        }
    }
    packages
}

fn misplaced_features(root:&Path) -> Vec<String> {
    descriptors(root).into_iter().filter(|(_,v)|v["GameFeature"]==true).map(|(name,_)|name).collect()
}

fn place_features(root:&Path) -> Result<()> {
    check_dir(root)?;
    let names = misplaced_features(root);
    if names.is_empty() { return Ok(()); }
    let features = root.join("GameFeatures");
    if !features.try_exists().map_err(error)? { fs::create_dir(&features).map_err(error)?; }
    check_dir(&features)?;
    for name in &names {
        if fs::symlink_metadata(features.join(name)).is_ok() {
            return Err(format!("Two copies of {name} found. No folders moved."));
        }
    }
    for (index,name) in names.iter().enumerate() {
        if let Err(e) = fs::rename(root.join(name),features.join(name)) {
            for moved in names[..index].iter().rev() {
                fs::rename(features.join(moved),root.join(moved)).map_err(|_|format!("Could not roll back {moved}. Check GameFeatures."))?;
            }
            return Err(format!("Could not move {name}: {e}"));
        }
    }
    Ok(())
}

fn verify_packages(root: &Path, selected: &BTreeMap<String,Value>) -> Result<()> {
    let installed = installed_packages(root);
    for name in selected.keys() {
        if !installed.contains_key(name) {
            return Err(format!("Missing or invalid package: {name}. Rebuild the profile before playing."));
        }
    }
    Ok(())
}

fn marker(path: &Path) -> Option<String> {
    check_dir(path).ok()?;
    let file = path.join(".nyx-profile");
    let metadata = fs::symlink_metadata(&file).ok()?;
    if !metadata.is_file() || metadata.len() > 100 || metadata.file_attributes() & 0x400 != 0 { return None; }
    fs::read_to_string(file).ok().filter(|s|valid_id(s))
}

fn check_dir(path: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(path).map_err(error)?;
    if !meta.is_dir() || meta.file_attributes() & 0x400 != 0 { return Err("Unsafe or redirected mod directory.".into()); }
    Ok(())
}

fn safe_component(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").trim().to_uppercase();
    !name.is_empty() && !name.ends_with(['.', ' ']) && !name.contains([':', '\\', '/', '?', '*', '"', '<', '>', '|'])
        && !name.chars().any(char::is_control)
        && !matches!(stem.as_str(), "CON"|"AUX"|"PRN"|"NUL"|"CONIN$"|"CONOUT$")
        && !(stem.len() == 4 && (stem.starts_with("LPT") || stem.starts_with("COM")) && stem.as_bytes()[3].is_ascii_digit())
}

fn extract(file: fs::File, directory: &Path, reference: &str, budget: &mut u64) -> Result<()> {
    let mut archive = zip::ZipArchive::new(file).map_err(error)?;
    if archive.len() > 15000 { return Err("Mod contains too many files.".into()); }
    fs::create_dir(directory).map_err(error)?;
    for index in 0..archive.len() {
        let entry = archive.by_index(index).map_err(error)?;
        if entry.is_symlink() || entry.enclosed_name().is_none() ||
            !entry.name().map_err(error)?.trim_end_matches('/').split('/').all(safe_component) {
            return Err("Unsafe path in mod archive.".into());
        }
        let file = directory.join(entry.name().map_err(error)?.as_ref());
        if entry.is_dir() { fs::create_dir_all(&file).map_err(error)?; continue }
        if entry.size() > *budget { return Err("Profile exceeds the 4 GiB extraction limit.".into()); }
        fs::create_dir_all(file.parent().ok_or("Invalid package path.")?).map_err(error)?;
        let mut output = fs::File::create_new(file).map_err(error)?;
        let size = entry.size();
        let count = std::io::copy(&mut entry.take(size + 1), &mut output).map_err(error)?;
        if count != size { return Err("Unexpected extracted size.".into()); }
        *budget -= count;
    }
    if !directory.join(format!("{reference}.uplugin")).is_file() { return Err(format!("Missing {reference}.uplugin.")); }
    Ok(())
}

#[derive(Deserialize, Clone, Serialize)]
pub(crate) struct Choice { reference: String, version: String, manual: Option<String> }

fn compatible(rule: &str, build: u64) -> bool {
    let rule = rule.trim();
    if rule == "*" { return true; }
    let digits = rule.trim_start_matches(['<','>','=']).trim();
    let Ok(number) = digits.parse::<u64>() else { return false };
    match rule.strip_suffix(digits).unwrap_or("").trim() {
        ">=" => build >= number, ">" => build > number, "<=" => build <= number,
        "<" => build < number, "" | "=" => build == number, _ => false,
    }
}

fn check_status(item: &Value) -> Result<()> {
    let status = &item["compatibility"]["EA"];
    let name = item["name"].as_str().unwrap_or("Unknown mod");
    match status["state"].as_str() {
        Some("Works") => Ok(()),
        Some(state @ ("Broken" | "Damaged")) => Err(format!("{name} is marked {state} on ficsit.app. {} Disable it or wait for an update.",
            status["note"].as_str().unwrap_or_default())),
        _ => Err(format!("Could not verify {name} compatibility on ficsit.app.")),
    }
}

#[cfg(test)]
async fn resolve(client:&Client,choices:Vec<Choice>,build:u64)->Result<BTreeMap<String,Value>> {
    resolve_profile(client,choices,build,Path::new("")).await
}

async fn resolve_profile(client: &Client, choices: Vec<Choice>, build: u64, storage:&Path) -> Result<BTreeMap<String, Value>> {
    let mut queue = VecDeque::new();
    let mut local=BTreeMap::new();
    for choice in choices {
        if let Some(hash)=choice.manual {
            let mut file=management::local_file(storage,&hash)?;
            let (reference,data)=management::descriptor(&mut file)?;
            if reference!=choice.reference || data["VersionName"]!=choice.version {return Err("Local mod metadata changed.".into());}
            if data["GameVersion"].as_str().is_some_and(|v|!v.is_empty() && !compatible(v,build)){
                return Err(format!("{reference} does not support build {build}."));
            }
            let version=data["SemVersion"].as_str().unwrap_or(&choice.version).to_owned();
            let mut deps=Vec::new();
            for plugin in data["Plugins"].as_array().into_iter().flatten() {
                if plugin["Optional"]==true || plugin["Enabled"]==false {continue;}
                let Some(name)=plugin["Name"].as_str() else {continue};
                if let Some(rule)=plugin["SemVersion"].as_str().filter(|v|!v.is_empty()){
                    deps.push(json!({"mod_id":name,"condition":rule}));
                }
            }
            if reference!="SML" && !deps.iter().any(|d|d["mod_id"]=="SML") {
                deps.push(json!({"mod_id":"SML","condition":"*"}));
            }
            local.insert(reference.clone(),json!({"version":version,"local":hash,"dependencies":deps}));
            queue.push_back((reference,"*".into()));
            continue;
        }
        if !valid_id(&choice.reference) || semver::Version::parse(&choice.version).is_err() { return Err("Invalid mod selection.".into()); }
        queue.push_back((choice.reference, format!("={}",choice.version)));
    }
    let mut selected: BTreeMap<String, Value> = BTreeMap::new();
    while let Some((reference, rule)) = queue.pop_front() {
        let requirement = semver::VersionReq::parse(&rule).map_err(|_|format!("Unsupported requirement for {reference}: {rule}"))?;
        let matches = |v: &Value| v["version"].as_str().and_then(|s|semver::Version::parse(s).ok()).is_some_and(|v|requirement.matches(&v));
        if let Some(previous) = selected.get(&reference) {
            if !matches(previous) { return Err(format!("Conflicting versions for {reference}. Required {rule}.")); }
            continue;
        }
        if !valid_id(&reference) || selected.len() >= 100 { return Err("Invalid dependency or more than 100 packages.".into()); }
        if let Some(package)=local.get(&reference) {
            if rule!="*" && !matches(package){return Err(format!("Incompatible local dependency {reference}."));}
            for dep in package["dependencies"].as_array().unwrap(){
                queue.push_back((dep["mod_id"].as_str().unwrap().into(),dep["condition"].as_str().unwrap().into()));
            }
            selected.insert(reference,package.clone());
            continue;
        }
        let data = query(client, format!("{{getModByReference(modReference:\"{reference}\"){{{FIELDS}}}}}"),json!({})).await?;
        let item = &data["getModByReference"];
        if item["mod_reference"] != reference { return Err(format!("Unknown mod {reference}.")); }
        check_status(item)?;
        let version = item["versions"].as_array().and_then(|versions| versions.iter().find(|v|
            v["approved"] == true && v["stability"] == "release" && matches(v)
            && v["game_version"].as_str().is_some_and(|rule| compatible(rule, build))
            && v["targets"].as_array().is_some_and(|targets| targets.iter().any(|t| t["targetName"] == "Windows"))
        )).ok_or_else(||format!("No supported Windows release of {reference} ({rule}) for game build {build}."))?;
        for dependency in version["dependencies"].as_array().ok_or("Missing dependency information.")? {
            if dependency["optional"] == true { continue; }
            queue.push_back((dependency["mod_id"].as_str().ok_or("Missing dependency.")?.into(),
                dependency["condition"].as_str().ok_or("Missing requirement.")?.into()));
        }
        selected.insert(reference,version.clone());
    }
    if !selected.is_empty() && !selected.contains_key("SML") { return Err("This selection requires Satisfactory Mod Loader.".into()); }
    Ok(selected)
}

async fn package(client: &Client, version: &Value, stage: &Path, mut progress: impl FnMut(u64, u64)) -> Result<fs::File> {
    let target = version["targets"].as_array().and_then(|all| all.iter().find(|t| t["targetName"] == "Windows")).ok_or("No Windows download.")?;
    let size = target["size"].as_u64().filter(|&n| n > 0 && n <= 1024 * 1024 * 1024).ok_or("Invalid package size or larger than 1 GiB.")?;
    let id = version["id"].as_str().filter(|s|valid_id(s)).ok_or("Invalid package ID.")?;
    let mut response = client.get(format!("{API}/v1/version/{id}/Windows/download")).timeout(Duration::from_secs(1800)).send().await.map_err(|_| "Mod download failed.")?;
    if !response.status().is_success() { return Err(format!("ficsit.app returned HTTP {}.", response.status())); }
    let mut file = tempfile::tempfile_in(stage).map_err(error)?;
    let mut digest = Sha256::new();
    let mut received = 0u64;
    {
        let mut output = std::io::BufWriter::with_capacity(256 * 1024, &mut file);
        while let Some(chunk) = response.chunk().await.map_err(|_| "Download interrupted.")? {
            received += chunk.len() as u64;
            if received > size { return Err("Package exceeds its published size.".into()); }
            digest.update(&chunk);
            output.write_all(&chunk).map_err(error)?;
            progress(received, size);
        }
        output.flush().map_err(error)?;
    }
    if received != size || target["hash"] != digest.finalize().iter().map(|b|format!("{b:02x}")).collect::<String>() {
        return Err("The downloaded package failed its size or SHA-256 check.".into());
    }
    file.rewind().map_err(error)?;
    Ok(file)
}

async fn install_packages(client: &Client, selected: BTreeMap<String, Value>, stage: &Path,
    budget: &mut u64, report: &(impl Fn(&str, u64) + Sync)) -> Result<()> {
    use futures_util::StreamExt;
    use std::sync::atomic::{AtomicU64, Ordering};
    if selected.keys().any(|name|name.eq_ignore_ascii_case("GameFeatures")) { return Err("Reserved mod directory.".into()); }
    let total = selected.len() as u64;
    let progress = AtomicU64::new(0);
    let downloads = futures_util::stream::iter(selected).map(|(reference, version)| {
        let progress = &progress;
        async move {
            let mut previous = 0;
            let archive = package(client, &version, stage, |received, size| {
                let units = received * 90 / size;
                if units > previous {
                    let delta = units - previous;
                    let before = progress.fetch_add(delta, Ordering::Relaxed);
                    if before / total != (before + delta) / total {
                        report(&format!("Downloading {reference}"), (before + delta) / total);
                    }
                    previous = units;
                }
            }).await.map_err(|e|format!("{reference}: {e}"))?;
            Ok::<_,String>((reference,archive))
        }
    }).buffer_unordered(3);
    futures_util::pin_mut!(downloads);
    let mut done = 0;
    while let Some(result) = downloads.next().await {
        let (reference, archive) = result?;
        done += 1;
        report(&format!("Applying {reference} · {done} of {total}"),progress.load(Ordering::Relaxed)/total);
        let target = stage.join(&reference);
        let mut remaining = *budget;
        *budget = tauri::async_runtime::spawn_blocking(move || {
            extract(archive, &target, &reference, &mut remaining).map_err(|e|format!("{reference}: {e}"))?;
            Ok::<_, String>(remaining)
        }).await.map_err(error)??;
        progress.fetch_add(10,Ordering::Relaxed);
    }
    place_features(stage)
}

fn require_closed() -> Result<()> {
    let mut system = sysinfo::System::new();
    system.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
    if system.processes().values().any(|p| {
        let name = p.name().to_string_lossy().to_ascii_lowercase();
        name.starts_with("factorygame") || name.contains("satisfactorymodmanager") || name.contains("satisfactory mod manager")
    }) { return Err("Close Satisfactory and Satisfactory Mod Manager before switching profiles.".into()); }
    Ok(())
}

fn switch(root: &Path, incoming: &Path) -> Result<()> {
    check_dir(root)?;
    check_dir(incoming)?;
    let mods = root.join("Mods");
    let original = root.join("NYX-Original-Mods");
    let mut displaced = None;
    if mods.try_exists().map_err(error)? {
        check_dir(&mods)?;
        if original.is_dir() && fs::read_dir(&mods).map_err(error)?.next().is_none() {
            fs::remove_dir(&mods).map_err(error)?;
            return fs::rename(incoming,&mods).map_err(error);
        }
        let destination = if let Some(revision) = marker(&mods) {
            root.join(format!("NYX-Profile-{revision}"))
        } else {
            if incoming == original { return Err("External mods changed. Review Mods and NYX-Original-Mods first.".into()); }
            original
        };
        if destination.try_exists().map_err(error)? {
            return Err(format!("Existing folder preserved at {}. Review the conflict before switching.",destination.display()));
        }
        fs::rename(&mods, &destination).map_err(error)?;
        displaced = Some(destination);
    }
    if let Err(e) = fs::rename(incoming, &mods) {
        if let Some(old) = displaced { fs::rename(old, &mods).map_err(|_| "Could not restore Mods. The previous folder is preserved beside it.")?; }
        return Err(error(e));
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn repair_mod_layout(app: AppHandle, source:String, profile:String) -> Result<Installation> {
    let _guard = INSTALL.try_lock().map_err(|_|"Another profile is being installed.")?;
    let game = locate(&app,&source)?;
    if game.disabled { return Err("Enable mods before repairing.".into()); }
    if game.active.as_deref()!=Some(&profile) { return Err("The active NYX profile changed.".into()); }
    require_closed()?;
    place_features(&game.path.join("Mods"))?;
    locate(&app,&source)
}

#[tauri::command]
pub(crate) async fn apply_mods(app: AppHandle, source: String, profile: String, choices: Vec<Choice>, restore: bool, progress: tauri::ipc::Channel<Value>) -> Result<Installation> {
    let _guard = INSTALL.try_lock().map_err(|_| "Another profile is being installed.")?;
    if !valid_id(&profile) || choices.len() > 100 { return Err("Invalid profile.".into()); }
    let game = locate(&app, &source)?;
    require_closed()?;
    if game.disabled {return Err("Enable mods before switching profiles.".into());}
    let storage=management::storage(&app)?;
    let root = &game.path;
    let cached = root.join(format!("NYX-Profile-{profile}"));
    let report = |label: &str, percent: u64| {
        let _ = progress.send(json!({"label":label,"percent":percent}));
    };
    if restore {
        report("Restoring original mods", 0);
        switch(root, &root.join("NYX-Original-Mods"))?;
    } else if cached.try_exists().map_err(error)? {
        if marker(&cached).as_deref() != Some(profile.as_str()) || !cached.join(format!(".nyx-build-{}",game.build)).is_file() {
            return Err("This saved profile belongs to an older game build. Update or duplicate the profile before applying.".into());
        }
        let selected = resolve_profile(&client()?, choices, game.build,&storage).await?;
        require_closed()?;
        place_features(&cached)?;
        verify_packages(&cached, &selected)?;
        report("Activating saved profile", 0);
        switch(root,&cached)?;
    } else {
        let stage = tempfile::Builder::new().prefix("NYX-Staging-").tempdir_in(root).map_err(error)?;
        let client = client()?;
        let selected = resolve_profile(&client, choices, game.build,&storage).await?;
        let mut budget = 4_u64 * 1024 * 1024 * 1024;
        let mut remote=selected.clone();
        for (reference,version) in &selected {
            if let Some(hash)=version["local"].as_str() {
                report(&format!("Applying local mod {reference}"),0);
                extract(management::local_file(&storage,hash)?,&stage.path().join(reference),reference,&mut budget)?;
                remote.remove(reference);
            }
        }
        install_packages(&client, remote, stage.path(), &mut budget, &report).await?;
        verify_packages(stage.path(), &selected)?;
        fs::write(stage.path().join(format!(".nyx-build-{}",game.build)), []).map_err(error)?;
        fs::write(stage.path().join(".nyx-profile"), profile).map_err(error)?;
        require_closed()?;
        let current = locate(&app, &source)?;
        if current.path != game.path || current.build != game.build || current.active != game.active {
            return Err("Installation changed. Refresh and try again.".into());
        }
        report("Activating profile", 99);
        switch(root, stage.path())?;
    }
    let installed = locate(&app, &source)?;
    report("Complete", 100);
    Ok(installed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feature_layout_preserves_standard_mods_and_refuses_conflicts() {
        let fixture=tempfile::tempdir().unwrap();
        let root=fixture.path();
        for name in ["SS_Mod","Factory_Prop_Mod","SML"] {
            fs::create_dir(root.join(name)).unwrap();
            fs::write(root.join(name).join(format!("{name}.uplugin")),json!({"GameFeature":name!="SML","VersionName":"1.0.0"}).to_string()).unwrap();
        }
        assert_eq!(misplaced_features(root).len(),2);
        fs::create_dir_all(root.join("GameFeatures/SS_Mod")).unwrap();
        assert!(place_features(root).is_err());
        assert!(root.join("Factory_Prop_Mod").is_dir());
        fs::remove_dir(root.join("GameFeatures/SS_Mod")).unwrap();
        place_features(root).unwrap();
        place_features(root).unwrap();
        assert!(root.join("GameFeatures/SS_Mod/SS_Mod.uplugin").is_file());
        assert!(root.join("GameFeatures/Factory_Prop_Mod/Factory_Prop_Mod.uplugin").is_file());
        assert!(root.join("SML/SML.uplugin").is_file());
        assert_eq!(installed_packages(root).len(),3);
    }

    #[test]
    fn missing_cached_dependencies_block_activation() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path();
        let selected = BTreeMap::from([("SML".to_owned(),json!({}))]);
        fs::create_dir(root.join("SML")).unwrap();
        assert!(verify_packages(root,&selected).is_err());
        fs::write(root.join("SML/SML.uplugin"),br#"{"VersionName":"3.12.1"}"#).unwrap();
        assert_eq!(installed_packages(root)["SML"],"3.12.1");
        verify_packages(root,&selected).unwrap();
    }

    #[test]
    fn switches_and_restores_external_mods() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path();
        fs::create_dir(root.join("Mods")).unwrap();
        fs::write(root.join("Mods/external"),"preserve").unwrap();
        let stage = tempfile::tempdir_in(root).unwrap();
        fs::write(stage.path().join(".nyx-profile"),"demo").unwrap();
        switch(root, stage.path()).unwrap();
        switch(root, &root.join("NYX-Original-Mods")).unwrap();
        assert_eq!(fs::read_to_string(root.join("Mods/external")).unwrap(),"preserve");
        switch(root,&root.join("NYX-Profile-demo")).unwrap();
        assert_eq!(marker(&root.join("Mods")).as_deref(),Some("demo"));
    }

    #[test]
    fn rejects_unsafe_names_and_unknown_builds() {
        for state in ["Broken","Damaged","Unknown"] {
            assert!(check_status(&json!({"compatibility":{"EA":{"state":state}}})).is_err());
        }
        assert!(check_status(&json!({"compatibility":{"EA":{"state":"Works"}}})).is_ok());
        for name in ["..","C:","bad\\name","NUL.txt","a."] { assert!(!safe_component(name)); }
        assert!(compatible(">=520140",588266));
        assert!(!compatible(">=600000",588266));
        assert!(!compatible("unknown",588266));
    }

    #[test]
    #[ignore = "Uses the live ficsit.app API and extracts into an isolated temporary folder"]
    fn catalogue_and_windows_install() {
        tauri::async_runtime::block_on(async {
            let page = browse_mods("".into(),0,vec![],None).await.unwrap();
            assert!(page["count"].as_u64().unwrap() > 0);
            let tag = page["tags"][0]["id"].as_str().unwrap();
            browse_mods("".into(),0,vec![],Some(tag.to_string())).await.unwrap();
            let results = browse_mods("".into(),0,vec!["WristGrapple".into()],None).await.unwrap();
            let item = results["mods"].as_array().unwrap().iter().find(|m|m["mod_reference"]=="WristGrapple").unwrap();
            let version = item["versions"][0]["version"].as_str().unwrap();
            let client = client().unwrap();
            let mods = resolve(&client,vec![Choice{manual:None,reference:"WristGrapple".into(),version:version.into()}],588266).await.unwrap();
            assert!(mods.contains_key("SML"));
            let fixture = tempfile::tempdir().unwrap();
            let mut budget = 1024_u64 * 1024 * 1024;
            install_packages(&client,mods,fixture.path(),&mut budget,&|_,percent|assert!(percent<=100)).await.unwrap();
            assert!(installed_packages(fixture.path()).contains_key("SML"));
        });
    }
    #[test]
    #[ignore = "Live SF+ dependency and Windows package test"]
    fn sf_plus() {
        tauri::async_runtime::block_on(async {
            let page=browse_mods("SF+".into(),0,vec![],None).await.unwrap();
            let item=&page["mods"][0];
            assert_eq!(item["mod_reference"], "SatisfactoryPlus");
            let client=client().unwrap();
            let result=resolve(&client,vec![Choice{manual:None,reference:"SatisfactoryPlus".into(),version:item["versions"][0]["version"].as_str().unwrap().into()}],588266).await;
            if let Err(reason) = check_status(item) {
                assert_eq!(result.unwrap_err(),reason);
                return;
            }
            let fixture=tempfile::tempdir().unwrap();
            let mut budget=4_u64*1024*1024*1024;
            install_packages(&client,result.unwrap(),fixture.path(),&mut budget,&|_,_|{}).await.unwrap();
        });
    }
}