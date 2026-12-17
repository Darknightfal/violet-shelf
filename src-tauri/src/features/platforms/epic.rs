use serde::Deserialize;
use std::{collections::BTreeMap, ffi::OsStr, fs, io::Read, path::{Path, PathBuf}};
use winreg::{enums::HKEY_CURRENT_USER, RegKey};

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Manifest {
    app_name: String,
    display_name: String,
    catalog_namespace: String,
    catalog_item_id: String,
    install_location: PathBuf,
    #[serde(default)]
    launch_executable: String,
    #[serde(default, rename = "bIsIncompleteInstall")]
    incomplete: bool,
    #[serde(default)]
    main_game_app_name: String,
}

pub(crate) struct Game {
    pub key: String,
    pub name: String,
    pub location: PathBuf,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PreviewEntry {
    installation_id: String,
    #[serde(default)]
    complete: bool,
    #[serde(default)]
    platform: String,
    #[serde(default)]
    dir: PathBuf,
    #[serde(default)]
    namespace: String,
    #[serde(default)]
    item_id: String,
    #[serde(default)]
    artifact_id: String,
    #[serde(default)]
    launch_executable: String,
    parent_installation_id: Option<String>,
}

fn valid_identifier(value: &str) -> bool {
    !value.is_empty() && value.len() <= 128
        && value.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

fn manifest_game(manifest: Manifest) -> Option<Game> {
    if manifest.incomplete || manifest.launch_executable.trim().is_empty()
        || (!manifest.main_game_app_name.is_empty() && manifest.main_game_app_name != manifest.app_name)
        || !manifest.install_location.is_absolute() || !manifest.install_location.is_dir()
        || ![&manifest.catalog_namespace, &manifest.catalog_item_id, &manifest.app_name]
            .into_iter().all(|value| valid_identifier(value))
    {
        return None;
    }
    let name = manifest.display_name.trim();
    if name.is_empty() {
        return None;
    }
    Some(Game {
        key: format!("epic:{}:{}:{}", manifest.catalog_namespace, manifest.catalog_item_id, manifest.app_name),
        name: name.into(),
        location: manifest.install_location,
    })
}

fn classic_installations() -> Result<BTreeMap<String, Game>, String> {
    let program_data = std::env::var_os("ProgramData").ok_or("Windows ProgramData is unavailable.")?;
    let manifests = PathBuf::from(program_data).join("Epic").join("EpicGamesLauncher").join("Data").join("Manifests");
    let entries = match fs::read_dir(manifests) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(error) => return Err(format!("Could not read Epic manifests: {error}")),
    };
    let mut games = BTreeMap::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension() != Some(OsStr::new("item")) || !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let mut bytes = Vec::new();
        if let Ok(file) = fs::File::open(path) {
            if file.take(1024 * 1024 + 1).read_to_end(&mut bytes).is_ok() && bytes.len() <= 1024 * 1024 {
                let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
                if let Some(game) = serde_json::from_slice(bytes).ok().and_then(manifest_game) {
                    games.insert(game.key.clone(), game);
                }
            }
        }
    }
    Ok(games)
}

fn preview_games(contents: &str) -> BTreeMap<String, Game> {
    let mut latest = BTreeMap::new();
    for line in contents.trim_start_matches('\u{feff}').lines() {
        if let Ok(entry) = serde_json::from_str::<PreviewEntry>(line) {
            latest.insert(entry.installation_id.clone(), entry);
        }
    }
    latest.into_values().filter_map(|entry| {
        if !entry.complete || !entry.platform.eq_ignore_ascii_case("windows")
            || entry.parent_installation_id.as_ref().is_some_and(|id| !id.is_empty())
        {
            return None;
        }
        let display_name = entry.dir.file_name()?.to_str()?.to_owned();
        let game = manifest_game(Manifest {
            app_name: entry.artifact_id,
            display_name,
            catalog_namespace: entry.namespace,
            catalog_item_id: entry.item_id,
            install_location: entry.dir,
            launch_executable: entry.launch_executable,
            incomplete: false,
            main_game_app_name: String::new(),
        })?;
        Some((game.key.clone(), game))
    }).collect()
}

fn preview_roots(local_data: &Path) -> impl Iterator<Item = PathBuf> {
    let registered: Option<String> = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey("Software\\Epic Games\\EpicGamesLauncher")
        .and_then(|key| key.get_value("AppDataPath"))
        .ok();
    registered.map(PathBuf::from).into_iter()
        .filter(|path| path.is_absolute())
        .chain(std::iter::once(local_data.join("com.epicgames.eglv2")))
}

pub(crate) fn installed(local_data: &Path) -> Result<BTreeMap<String, Game>, String> {
    let mut games = classic_installations()?;
    for directory in preview_roots(local_data) {
        const MAX_LOG: u64 = 16 * 1024 * 1024;
        let file = match fs::File::open(directory.join("installations.jsonl")) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(format!("Could not read Epic Preview installations: {error}")),
        };
        let mut contents = String::new();
        file.take(MAX_LOG + 1).read_to_string(&mut contents)
            .map_err(|error| format!("Could not read Epic Preview installations: {error}"))?;
        if contents.len() as u64 > MAX_LOG {
            return Err("Epic Preview installation log exceeds 16 MiB.".into());
        }
        for (key, game) in preview_games(&contents) {
            games.entry(key).or_insert(game);
        }
        break;
    }
    Ok(games)
}

pub(crate) fn cached_cover(local_data: &Path, key: &str) -> Option<Vec<u8>> {
    cached_catalog_art(local_data, key, &["DieselGameBoxTall", "OfferImageTall", "DieselGameBox", "Featured"], false)
}

pub(crate) fn cached_banner(local_data: &Path, key: &str) -> Option<Vec<u8>> {
    cached_catalog_art(local_data, key, &["DieselGameBox", "OfferImageWide", "Featured"], true)
}

fn cached_catalog_art(local_data: &Path, key: &str, kinds: &[&str], banner: bool) -> Option<Vec<u8>> {
    const MAX_CATALOG: u64 = 8 * 1024 * 1024;
    const MAX_IMAGE: u64 = 2 * 1024 * 1024;
    let mut ids = key.strip_prefix("epic:")?.split(':');
    let namespace = ids.next()?;
    let item_id = ids.next()?;
    for directory in preview_roots(local_data) {
        let path = directory.join("cache").join("prod").join("catalog-cache.json");
        let Ok(file) = fs::File::open(path) else { continue };
        let mut catalog = Vec::new();
        if file.take(MAX_CATALOG + 1).read_to_end(&mut catalog).is_err() || catalog.len() as u64 > MAX_CATALOG {
            continue;
        }
        let Ok(data) = serde_json::from_slice::<serde_json::Value>(&catalog) else { continue };
        let item = &data["items"][item_id]["item"];
        if item["namespace"].as_str() != Some(namespace) {
            continue;
        }
        let Some(images) = item["keyImages"].as_array() else { continue };
        let Ok(images_root) = fs::canonicalize(directory.join("images")) else { continue };
        for &kind in kinds {
            for image in images.iter().filter(|image| image["type"].as_str() == Some(kind)) {
                let Some(hash) = image["md5"].as_str() else { continue };
                if hash.len() != 32 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                    continue;
                }
                let Ok(file_path) = fs::canonicalize(images_root.join(format!("{hash}.jpg"))) else { continue };
                if !file_path.starts_with(&images_root) || !file_path.is_file() {
                    continue;
                }
                let Ok(file) = fs::File::open(file_path) else { continue };
                let mut bytes = Vec::new();
                if file.take(MAX_IMAGE + 1).read_to_end(&mut bytes).is_ok()
                    && bytes.len() as u64 <= MAX_IMAGE && bytes.starts_with(&[0xff, 0xd8, 0xff])
                    && (!banner || crate::is_landscape_jpeg(&bytes))
                {
                    return Some(bytes);
                }
            }
        }
    }
    None
}

fn launch_uri(key: &str) -> Option<String> {
    let ids: Vec<_> = key.strip_prefix("epic:")?.split(':').collect();
    if ids.len() != 3 || !ids.iter().all(|id| valid_identifier(id)) {
        return None;
    }
    Some(format!("com.epicgames.launcher://apps/{}?action=launch", ids.join("%3A")))
}

pub(crate) fn launch(key: &str) -> Result<(), String> {
    let uri = launch_uri(key).ok_or("This Epic game has an invalid launcher identifier.")?;
    crate::launchers::open_shell_target(&uri)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epic_uri_restricts_values_to_manifest_identifiers() {
        assert_eq!(launch_uri("epic:namespace:catalog:Artifact-Test").as_deref(),
            Some("com.epicgames.launcher://apps/namespace%3Acatalog%3AArtifact-Test?action=launch"));
        assert!(launch_uri("epic:namespace:catalog:bad?query").is_none());
    }

    #[test]
    fn preview_uses_latest_record_and_skips_components() {
        let dir = std::env::current_dir().unwrap();
        let entry = |id: &str, artifact: &str, parent: Option<&str>| serde_json::json!({
            "installationId": id, "complete": true, "platform": "Windows", "dir": &dir,
            "namespace": "namespace", "itemId": "catalog", "artifactId": artifact,
            "launchExecutable": "game.exe", "parentInstallationId": parent,
        });
        let input = [
            serde_json::json!({"version":1,"entries":0}),
            entry("one", "removed", None),
            entry("two", "ready", None),
            entry("three", "component", Some("two")),
            serde_json::json!({"installationId":"one","complete":false}),
        ].map(|record| record.to_string()).join("\n");
        let games = preview_games(&input);
        assert_eq!(games.len(), 1);
        assert!(games.contains_key("epic:namespace:catalog:ready"));
    }
}
