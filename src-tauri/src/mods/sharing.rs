use super::*;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use std::collections::HashSet;

const LIMIT: usize = 2 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SharedProfile {
    format: u8,
    game: String,
    name: String,
    category: String,
    picture: String,
    mods: Vec<SharedMod>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SharedMod {
    reference: String,
    version: String,
    enabled: bool,
    name: String,
    author: String,
    #[serde(skip_serializing_if="Option::is_none")]
    manual: Option<String>,
}

fn label(s: &str, max: usize) -> bool {
    !s.trim().is_empty() && s.encode_utf16().count() <= max && !s.chars().any(char::is_control)
}

fn validate(profile: &SharedProfile) -> Result<()> {
    if profile.format != 1 || profile.game != "Satisfactory" {
        return Err("Unsupported game or NYX profile format.".into());
    }
    if !label(&profile.name,60) || !label(&profile.category,40) || profile.mods.len()>100 {
        return Err("Invalid profile name, category or mod count (maximum 100).".into());
    }
    let mut refs=HashSet::new();
    for item in &profile.mods {
        if !valid_id(&item.reference) || item.reference.eq_ignore_ascii_case("GameFeatures")
            || !refs.insert(item.reference.to_ascii_lowercase()) || !label(&item.name,256)
            || item.author.len()>1024 || item.author.chars().any(char::is_control)
            || !label(&item.version,100) {
            return Err("Invalid or duplicate mod in profile.".into());
        }
        if let Some(hash)=&item.manual {
            if hash.len()!=64 || !hash.bytes().all(|c|c.is_ascii_hexdigit()) {
                return Err("Invalid local archive fingerprint.".into());
            }
        } else if semver::Version::parse(&item.version).is_err() {
            return Err(format!("Invalid version for {}.",item.reference));
        }
    }
    if !profile.picture.is_empty() {
        let encoded=profile.picture.strip_prefix("data:image/jpeg;base64,").ok_or("Expected a JPEG profile picture.")?;
        if encoded.len()>1_500_000 { return Err("Profile picture too large.".into()); }
        let bytes=STANDARD.decode(encoded).map_err(|_|"Invalid profile picture.")?;
        let mut decoder=jpeg_decoder::Decoder::new(bytes.as_slice());
        decoder.read_info().map_err(|_|"Invalid JPEG profile picture.")?;
        if !decoder.info().is_some_and(|info|info.width==640 && info.height==360) {
            return Err("Expected a 640 × 360 NYX profile picture.".into());
        }
        decoder.decode().map_err(|_|"Damaged profile picture.")?;
    }
    Ok(())
}

fn parse(bytes: &[u8]) -> Result<SharedProfile> {
    if bytes.len()>LIMIT { return Err("NYX profiles cannot exceed 2 MiB.".into()); }
    let profile=serde_json::from_slice(bytes).map_err(|_|"Invalid NYX profile file.")?;
    validate(&profile)?;
    Ok(profile)
}

#[tauri::command]
pub(crate) async fn export_mod_profile(profile: SharedProfile) -> Result<bool> {
    validate(&profile)?;
    let bytes=serde_json::to_vec_pretty(&profile).map_err(error)?;
    if bytes.len()>LIMIT {return Err("NYX profiles cannot exceed 2 MiB.".into());}
    let name=if safe_component(&profile.name) {profile.name.as_str()} else {"Satisfactory"};
    let Some(file)=rfd::AsyncFileDialog::new().set_title("Export Satisfactory profile")
        .set_file_name(format!("{name}.nyxprofile")).add_filter("NYX profile",&["nyxprofile"]).save_file().await
        else { return Ok(false) };
    let path=file.path();
    if !path.extension().is_some_and(|e|e.eq_ignore_ascii_case("nyxprofile")) {
        return Err("Save with the .nyxprofile extension.".into());
    }
    let mut temp=tempfile::NamedTempFile::new_in(path.parent().ok_or("Choose a folder.")?).map_err(error)?;
    temp.write_all(&bytes).and_then(|_|temp.as_file().sync_all()).map_err(error)?;
    temp.persist_noclobber(path).map_err(|e|format!("Choose a new profile filename. {e}"))?;
    Ok(true)
}

#[tauri::command]
pub(crate) async fn import_mod_profile(app:AppHandle) -> Result<Option<Value>> {
    let Some(file)=rfd::AsyncFileDialog::new().set_title("Import Satisfactory profile")
        .add_filter("NYX profile",&["nyxprofile"]).pick_file().await else { return Ok(None) };
    let folder=management::storage(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let input=fs::File::open(file.path()).map_err(error)?;
        if !input.metadata().map_err(error)?.is_file() {return Err("Choose a regular file.".into());}
        let mut bytes=Vec::new();
        input.take((LIMIT+1) as u64).read_to_end(&mut bytes).map_err(error)?;
        let profile=parse(&bytes)?;
        let missing:Vec<_>=profile.mods.iter().filter_map(|m| {
            let hash=m.manual.as_ref()?;
            (!folder.join(format!("{hash}.smod")).is_file()).then_some(&m.reference)
        }).collect();
        Ok(Some(json!({"profile":profile,"missing":missing})))
    }).await.map_err(error)?
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Value {
        json!({"format":1,"game":"Satisfactory","name":"Build team","category":"Co-op","picture":"",
            "mods":[{"name":"Example","version":"1.0.2","reference":"Example","enabled":true,"author":"Test"},
                    {"name":"Custom","version":"beta","reference":"Local","enabled":false,"author":"","manual":"a".repeat(64)}]})
    }
    fn valid(value:&Value)->bool { parse(&serde_json::to_vec(value).unwrap()).is_ok() }
    #[test]
    fn round_trip() {
        let value=sample();
        let profile=parse(&serde_json::to_vec(&value).unwrap()).unwrap();
        assert_eq!(serde_json::to_value(profile).unwrap(),value);
    }
    #[test]
    fn reject_unsafe_profiles() {
        for (key,bad) in [("game",json!("Other")),("format",json!(2)),("revision",json!("fake")),
            ("history",json!(["foreign"])),("picture",json!("https://invalid.example/a"))] {
            let mut v=sample(); v[key]=bad; assert!(!valid(&v));
        }
        for (key,bad) in [("reference","../x"),("reference","LOCAL"),("manual","../file"),("version","*"),("url","invalid")] {
            let mut v=sample();v["mods"][0][key]=json!(bad);assert!(!valid(&v));
        }
        assert!(parse(&vec![0;LIMIT+1]).is_err());
    }
}
