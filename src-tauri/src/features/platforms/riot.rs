use serde::Deserialize;
use std::{collections::BTreeMap, fs, os::windows::ffi::OsStrExt, path::{Path, PathBuf}, process::Command, ptr};

struct Product {
    slug: &'static str,
    patchline: &'static str,
    title: &'static str,
    executables: &'static [&'static str],
}

const PRODUCTS: &[Product] = &[
    Product { slug: "valorant", patchline: "live", title: "VALORANT", executables: &["VALORANT.exe", "ShooterGame/Binaries/Win64/VALORANT-Win64-Shipping.exe"] },
    Product { slug: "league_of_legends", patchline: "live", title: "League of Legends", executables: &["LeagueClient.exe"] },
    Product { slug: "league_of_legends", patchline: "pbe", title: "League of Legends (PBE)", executables: &["LeagueClient.exe"] },
    Product { slug: "teamfighttactics", patchline: "live", title: "Teamfight Tactics", executables: &["TFT.exe", "TFTClient.exe", "LeagueClient.exe"] },
    Product { slug: "teamfighttactics", patchline: "pbe", title: "Teamfight Tactics (PBE)", executables: &["TFT.exe", "TFTClient.exe", "LeagueClient.exe"] },
];

#[derive(Deserialize)]
struct RiotInstallations {
    rc_live: Option<PathBuf>,
    rc_default: Option<PathBuf>,
}

pub(crate) struct Game {
    pub key: String,
    pub name: &'static str,
    pub location: PathBuf,
    pub executable: PathBuf,
    client: PathBuf,
    product: &'static Product,
}

impl Game {
    pub(crate) fn matches_epic(&self, name: &str) -> bool {
        self.product.patchline == "live" && self.name.eq_ignore_ascii_case(name.trim())
    }

    pub(crate) fn launch(&self) -> Result<(), String> {
        let client_folder = self.client.parent().ok_or("Riot Client folder is unavailable.")?;
        Command::new(&self.client)
            .current_dir(client_folder)
            .args([
                format!("--launch-product={}", self.product.slug),
                format!("--launch-patchline={}", self.product.patchline),
            ])
            .spawn().map(|_| ()).map_err(|error| format!("Could not open Riot Client: {error}"))
    }
}

fn product_path(settings: &str) -> Option<PathBuf> {
    let value = settings.lines()
        .find_map(|line| line.strip_prefix("product_install_full_path:"))?.trim();
    let value = if value.starts_with('"') {
        serde_json::from_str::<String>(value).ok()?
    } else if let Some(quoted) = value.strip_prefix('\'').and_then(|text| text.strip_suffix('\'')) {
        quoted.replace("''", "'")
    } else {
        value.split(" #").next()?.trim().to_owned()
    };
    let path = PathBuf::from(value);
    path.is_absolute().then_some(path)
}

fn find_games(root: &Path, client: PathBuf) -> BTreeMap<String, Game> {
    PRODUCTS.iter().filter_map(|product| {
        let folder = format!("{}.{}", product.slug, product.patchline);
        let settings = root.join("Metadata").join(&folder).join(format!("{folder}.product_settings.yaml"));
        let location = product_path(&fs::read_to_string(settings).ok()?)?;
        let executable = product.executables.iter().map(|file| location.join(file)).find(|file| file.is_file())?;
        let key = format!("riot:{folder}");
        Some((key.clone(), Game { key, name: product.title, location, executable, client: client.clone(), product }))
    }).collect()
}

fn client_in(root: &Path) -> Result<Option<PathBuf>, String> {
    let contents = match fs::read_to_string(root.join("RiotClientInstalls.json")) {
        Ok(contents) => contents,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("Could not read Riot Client installation records: {error}")),
    };
    let record: RiotInstallations = serde_json::from_str(contents.trim_start_matches('\u{feff}'))
        .map_err(|error| format!("Could not parse Riot Client installation records: {error}"))?;
    let client = [record.rc_live, record.rc_default].into_iter().flatten().find(|path| {
        path.is_absolute() && path.file_name().and_then(|file| file.to_str())
            .is_some_and(|file| file.eq_ignore_ascii_case("RiotClientServices.exe")) && path.is_file()
    });
    Ok(client)
}

fn metadata_root() -> Result<PathBuf, String> {
    let program_data = std::env::var_os("ProgramData").ok_or("Windows ProgramData is unavailable.")?;
    Ok(PathBuf::from(program_data).join("Riot Games"))
}

pub(crate) fn client_executable() -> Result<Option<PathBuf>, String> {
    client_in(&metadata_root()?)
}

pub(crate) fn installed() -> Result<BTreeMap<String, Game>, String> {
    let root = metadata_root()?;
    Ok(client_in(&root)?.map(|client| find_games(&root, client)).unwrap_or_default())
}

pub(crate) fn icon_png(executable: &Path) -> Option<Vec<u8>> {
    use windows_sys::Win32::{
        Graphics::Gdi::{
            CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, SelectObject,
            BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS,
        },
        UI::{Shell::ExtractIconExW, WindowsAndMessaging::{DestroyIcon, DrawIconEx, DI_NORMAL}},
    };
    const SIZE: i32 = 64;
    let path: Vec<u16> = executable.as_os_str().encode_wide().chain([0]).collect();
    let mut info = BITMAPINFO::default();
    info.bmiHeader = BITMAPINFOHEADER {
        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: SIZE, biHeight: -SIZE, biPlanes: 1, biBitCount: 32, ..Default::default()
    };
    let rgb = unsafe {
        let mut icon = ptr::null_mut();
        if ExtractIconExW(path.as_ptr(), 0, &mut icon, ptr::null_mut(), 1) == 0 || icon.is_null() {
            return None;
        }
        let dc = CreateCompatibleDC(ptr::null_mut());
        if dc.is_null() {
            DestroyIcon(icon);
            return None;
        }
        let mut bits = ptr::null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
        let result = if !bitmap.is_null() && !bits.is_null() {
            let previous = SelectObject(dc, bitmap);
            if previous.is_null() {
                None
            } else {
                let pixels = std::slice::from_raw_parts_mut(bits.cast::<u8>(), (SIZE * SIZE * 4) as usize);
                for pixel in pixels.chunks_exact_mut(4) {
                    pixel.copy_from_slice(&[28, 19, 17, 0]);
                }
                let drawn = DrawIconEx(dc, 0, 0, icon, SIZE, SIZE, 0, ptr::null_mut(), DI_NORMAL);
                GdiFlush();
                let rgb = (drawn != 0).then(|| pixels.chunks_exact(4)
                    .flat_map(|pixel| [pixel[2], pixel[1], pixel[0]]).collect::<Vec<_>>());
                SelectObject(dc, previous);
                rgb
            }
        } else {
            None
        };
        if !bitmap.is_null() { DeleteObject(bitmap); }
        DeleteDC(dc);
        DestroyIcon(icon);
        result?
    };
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, SIZE as u32, SIZE as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.write_header().ok()?.write_image_data(&rgb).ok()?;
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_custom_install_paths_and_rejects_relative_paths() {
        assert_eq!(product_path(r#"product_install_full_path: "F:/Riot Games/VALORANT/live""#).unwrap(),
            PathBuf::from("F:/Riot Games/VALORANT/live"));
        assert!(product_path("product_install_full_path: relative/game").is_none());
    }

    #[test]
    #[ignore = "requires a real Riot Client game installation"]
    fn installed_riot_games_provide_readable_icon_artwork() {
        let games = installed().unwrap();
        assert!(!games.is_empty(), "Riot metadata contained no supported installed games");
        let rendered = games.values().filter(|game| {
            icon_png(&game.executable).is_some_and(|bytes| bytes.starts_with(b"\x89PNG\r\n\x1a\n"))
        }).count();
        assert!(rendered > 0, "Could not render an installed Riot game icon");
        println!("Rendered {rendered} Riot executable icon(s).");
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let local = PathBuf::from(local);
            let epic_games = crate::epic::installed(&local).unwrap();
            for epic in epic_games.values().filter(|epic| games.values().any(|game| game.matches_epic(&epic.name))) {
                let cover = crate::epic::cached_cover(&local, &epic.key).expect("Expected cached artwork for the matching Epic entry");
                assert!(cover.starts_with(&[0xff, 0xd8, 0xff]));
                println!("Matched {} to cached Epic cover art.", epic.name);
            }
        }
    }
}
