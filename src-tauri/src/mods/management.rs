use super::*;
use crate::cleanup_actions::{folder_identity, pin_directories, recycle, RecycleApartment};

const DISABLED: &str = "NYX-Disabled-Mods";

pub(super) fn state(root: &Path) -> (PathBuf, bool) {
    let disabled = root.join(DISABLED);
    if disabled.is_dir() { (disabled, true) } else { (root.join("Mods"), false) }
}

fn toggle(root: &Path, enable: bool) -> Result<()> {
    check_dir(root)?;
    let (from, disabled) = state(root);
    if disabled != enable { return Err("Mod state changed. Refresh before switching.".into()); }
    let to = root.join(if enable { "Mods" } else { DISABLED });
    check_dir(&from)?;
    if !enable && marker(&from).is_none() {
        return Err("Apply a NYX profile first. External mod folders are managed by their original manager.".into());
    }
    if enable && marker(&from).is_none() { return Err("Unrecognised disabled folder.".into()); }
    if to.try_exists().map_err(error)? {
        check_dir(&to)?;
        if enable && to.join("GameFeatures").is_dir() {
            let empty=to.join("GameFeatures");
            check_dir(&empty)?;
            if fs::read_dir(&to).map_err(error)?.count()==1 && fs::read_dir(&empty).map_err(error)?.next().is_none() {
                fs::remove_dir(empty).map_err(error)?;
            }
        }
        if !enable || fs::read_dir(&to).map_err(error)?.next().is_some() {
            return Err("Another Mods folder exists. Both folders were preserved.".into());
        }
        fs::remove_dir(&to).map_err(error)?;
    }
    fs::rename(from,to).map_err(error)
}

#[tauri::command]
pub(crate) async fn toggle_mods(app:AppHandle, source:String, enable:bool) -> Result<Installation> {
    let _guard = INSTALL.try_lock().map_err(|_|"Another profile operation is in progress.")?;
    let game = locate(&app,&source)?;
    require_closed()?;
    toggle(&game.path,enable)?;
    locate(&app,&source)
}

#[tauri::command]
pub(crate) async fn mod_details(reference:String) -> Result<Value> {
    if !valid_id(&reference) { return Err("Invalid mod reference.".into()); }
    let response = query(&client()?, "query($ref:ModReference!){getModByReference(modReference:$ref){name logo short_description full_description downloads tags{name} authors{user{username}} versions(filter:{limit:12}){version game_version dependencies{mod_id optional condition}}}}".into(),json!({"ref":reference})).await?;
    let item = &response["getModByReference"];
    if !item.is_object() { return Err("No mod details available.".into()); }
    Ok(item.clone())
}

fn owned(root:&Path, revisions:&[String]) -> Result<Vec<PathBuf>> {
    check_dir(root)?;
    let mut found=Vec::new();
    for revision in revisions {
        if revision.len()!=32 || !revision.bytes().all(|b|b.is_ascii_hexdigit()) {return Err("Invalid profile revision.".into());}
        let folder=root.join(format!("NYX-Profile-{revision}"));
        if folder.try_exists().map_err(error)? {
            if marker(&folder).as_ref()!=Some(revision){return Err(format!("Unverified profile folder: {}",folder.display()));}
            found.push(folder);
        }
    }
    for name in ["Mods",DISABLED] {
        let folder=root.join(name);
        if marker(&folder).is_some_and(|id| revisions.contains(&id)) {found.push(folder);}
    }
    Ok(found)
}

#[tauri::command]
pub(crate) async fn profile_folders(app:AppHandle, profile:String, sources:Vec<String>, review:Option<Vec<String>>) -> Result<Vec<String>> {
    let _guard=INSTALL.try_lock().map_err(|_|"Another profile operation is in progress.")?;
    let data=super::mod_profiles(app.clone(),None).await?.ok_or("No saved library.")?;
    let library:Value=serde_json::from_str(&data).map_err(error)?;
    let profiles=library["profiles"].as_array().ok_or("Invalid library.")?;
    let mut revisions=Vec::new();
    let mut others=Vec::new();
    for item in profiles {
        let list=if item["id"]==profile {&mut revisions} else {&mut others};
        if let Some(rev)=item["revision"].as_str(){list.push(rev.to_owned());}
        if let Some(history)=item["history"].as_array(){list.extend(history.iter().filter_map(|v|v.as_str().map(str::to_owned)));}
    }
    if revisions.is_empty() || revisions.iter().any(|v|others.contains(v)){return Err("Could not confirm exclusive ownership of these revisions.".into());}
    revisions.sort();
    revisions.dedup();
    let mut folders=Vec::new();
    for source in sources {
        let game=locate(&app,&source)?;
        folders.extend(owned(&game.path,&revisions)?);
    }
    folders.sort();
    folders.dedup();
    let paths:Vec<String>=folders.iter().map(|p|p.display().to_string()).collect();
    if let Some(approved)=review {
        if approved!=paths {return Err("Folders changed. Review deletion again.".into());}
        if !folders.is_empty() {
            require_closed()?;
            tauri::async_runtime::spawn_blocking(move || -> Result<()> {
                let apartment=RecycleApartment::new().map_err(error)?;
                for (count,folder) in folders.iter().enumerate(){
                    let _pins=pin_directories(folder).map_err(error)?;
                    let identity=folder_identity(folder).map_err(error)?;
                    if !marker(folder).is_some_and(|id|revisions.contains(&id)){return Err("Profile changed during deletion.".into());}
                    recycle(folder,identity,&apartment).map_err(|e|format!("{count} folders recycled. Could not recycle {}: {e}",folder.display()))?;
                }
                Ok(())
            }).await.map_err(error)??;
        }
    }
    Ok(paths)
}

pub(super) fn storage(app:&AppHandle) -> Result<PathBuf> {
    Ok(crate::database_path(app)?.with_file_name("SatisfactoryImports"))
}

fn digest(file:&mut fs::File) -> Result<String> {
    file.rewind().map_err(error)?;
    let mut hash=Sha256::new();
    let mut buffer=[0u8;65536];
    loop {
        let n=file.read(&mut buffer).map_err(error)?;
        if n==0 {break;}
        hash.update(&buffer[..n]);
    }
    file.rewind().map_err(error)?;
    Ok(hash.finalize().iter().map(|b|format!("{b:02x}")).collect())
}

pub(super) fn local_file(folder:&Path, hash:&str) -> Result<fs::File> {
    if hash.len()!=64 || !hash.bytes().all(|b|b.is_ascii_hexdigit()){return Err("Invalid local mod identifier.".into());}
    check_dir(folder)?;
    let path=folder.join(format!("{hash}.smod"));
    let meta=fs::symlink_metadata(&path).map_err(|_|"Local mod is missing. Import the archive again.")?;
    if !meta.is_file() || meta.file_attributes()&0x400!=0 || meta.len()>1024*1024*1024{return Err("Invalid local archive.".into());}
    let mut file=fs::File::open(path).map_err(error)?;
    if digest(&mut file)?!=hash{return Err("Local mod changed. Import it again.".into());}
    Ok(file)
}

pub(super) fn descriptor(file:&mut fs::File) -> Result<(String,Value)> {
    file.rewind().map_err(error)?;
    let mut zip=zip::ZipArchive::new(file).map_err(error)?;
    if zip.len()>15000 {return Err("Too many files.".into());}
    let mut found=None;
    let mut remaining=4u64*1024*1024*1024;
    for index in 0..zip.len(){
        let entry=zip.by_index(index).map_err(error)?;
        let name=entry.name().map_err(error)?.to_string();
        if entry.is_symlink() || entry.enclosed_name().is_none() || !name.trim_end_matches('/').split('/').all(safe_component){
            return Err("Unsafe path in local archive.".into());
        }
        remaining=remaining.checked_sub(entry.size()).ok_or("Local archive exceeds 4 GiB extracted.")?;
        let Some(reference)=name.strip_suffix(".uplugin") else {continue};
        if found.is_some() || !valid_id(reference) || reference.eq_ignore_ascii_case("GameFeatures") || entry.size()>1048576 {
            return Err("Choose one packaged mod with its .uplugin at the archive root.".into());
        }
        let mut bytes=Vec::new();
        entry.take(1048577).read_to_end(&mut bytes).map_err(error)?;
        let data:Value=serde_json::from_slice(bytes.strip_prefix(&[0xef,0xbb,0xbf]).unwrap_or(&bytes)).map_err(error)?;
        if data["VersionName"].as_str().is_none(){return Err("The mod has no VersionName.".into());}
        found=Some((reference.to_owned(),data));
    }
    found.ok_or_else(||"Choose a packaged Windows mod containing a .uplugin file.".into())
}

#[tauri::command]
pub(crate) async fn import_mod(app:AppHandle) -> Result<Option<Value>> {
    let Some(selected)=rfd::AsyncFileDialog::new().set_title("Select a trusted Satisfactory mod")
        .add_filter("Satisfactory mod",&["smod","zip"]).pick_file().await else {return Ok(None)};
    let folder=storage(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let source=fs::File::open(selected.path()).map_err(error)?;
        let meta=source.metadata().map_err(error)?;
        if !meta.is_file() || meta.len()>1024*1024*1024 {return Err("Select an archive up to 1 GiB.".into());}
        fs::create_dir_all(&folder).map_err(error)?;
        check_dir(&folder)?;
        let mut copy=tempfile::NamedTempFile::new_in(&folder).map_err(error)?;
        let size=std::io::copy(&mut source.take(meta.len()+1),&mut copy).map_err(error)?;
        if size!=meta.len(){return Err("File changed during import.".into());}
        let (reference,data)=descriptor(copy.as_file_mut())?;
        let hash=digest(copy.as_file_mut())?;
        let path=folder.join(format!("{hash}.smod"));
        if !path.exists(){copy.persist_noclobber(path).map_err(error)?;}
        Ok(Some(json!({"reference":reference,"version":data["VersionName"],"manual":hash,
            "name":data["FriendlyName"].as_str().unwrap_or(&reference),"author":data["CreatedBy"].as_str().unwrap_or("Local"),
            "description":data["Description"].as_str().unwrap_or(""),"logo":"","enabled":true})))
    }).await.map_err(error)?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn manual_archive_validation(){
        let folder=tempfile::tempdir().unwrap();
        let file=tempfile::NamedTempFile::new_in(folder.path()).unwrap();
        let mut archive=zip::ZipWriter::new(file);
        archive.start_file("Example.uplugin",zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored)).unwrap();
        archive.write_all(br#"{"VersionName":"1.0.0","GameFeature":true}"#).unwrap();
        let mut file=archive.finish().unwrap();
        let (name,data)=descriptor(file.as_file_mut()).unwrap();
        assert_eq!(name,"Example");
        assert_eq!(data["GameFeature"],true);
        let hash=digest(file.as_file_mut()).unwrap();
        let path=folder.path().join(format!("{hash}.smod"));
        file.persist(&path).unwrap();
        let verified=local_file(folder.path(),&hash).unwrap();
        let stage=folder.path().join("Example");
        extract(verified,&stage,"Example",&mut 4096).unwrap();
        assert!(stage.join("Example.uplugin").is_file());
        fs::write(&path,b"altered").unwrap();
        assert!(local_file(folder.path(),&hash).is_err());
        assert!(local_file(folder.path(),"../example").is_err());
    }

    #[test]
    #[ignore="Recycles a disposable test folder on Windows"]
    fn recycle_test_profile(){
        let tmp=tempfile::tempdir().unwrap();
        let dir=tmp.path().join("NYX-Profile-test-fixture");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join(".nyx-profile"),"fixture").unwrap();
        let _pins=pin_directories(&dir).unwrap();
        let identity=folder_identity(&dir).unwrap();
        let apartment=RecycleApartment::new().unwrap();
        recycle(&dir,identity,&apartment).unwrap();
        assert!(!dir.exists());
    }

    #[test]
    #[ignore="Uses ficsit.app"]
    fn read_live_details(){
        let info=tauri::async_runtime::block_on(mod_details("SS_Mod".into())).unwrap();
        assert_eq!(info["name"],"Structural Solutions");
        assert!(!info["full_description"].as_str().unwrap().is_empty());
    }

    #[test]
    fn toggle_and_review_only_owned_folders(){
        let tmp=tempfile::tempdir().unwrap();
        let root=tmp.path();
        let id="a".repeat(32);
        let mods=root.join("Mods");
        fs::create_dir(&mods).unwrap();
        assert!(toggle(root,false).is_err());
        fs::write(mods.join(".nyx-profile"),&id).unwrap();
        toggle(root,false).unwrap();
        assert!(!mods.exists());
        assert_eq!(owned(root,&[id.clone()]).unwrap(),vec![root.join(DISABLED)]);
        fs::create_dir(&mods).unwrap();
        fs::write(mods.join("outside"),[]).unwrap();
        assert!(toggle(root,true).is_err());
        fs::remove_file(mods.join("outside")).unwrap();
        fs::create_dir(mods.join("GameFeatures")).unwrap();
        toggle(root,true).unwrap();
        assert_eq!(marker(&mods),Some(id.clone()));
        assert!(owned(root,&["b".repeat(32)]).unwrap().is_empty());
        assert!(owned(root,&["../bad".into()]).is_err());
        let old=root.join(format!("NYX-Profile-{id}"));
        fs::rename(&mods,&old).unwrap();
        assert_eq!(owned(root,&[id.clone()]).unwrap(),vec![old.clone()]);
        fs::write(old.join(".nyx-profile"),"b".repeat(32)).unwrap();
        assert!(owned(root,&[id]).is_err());
    }
}
