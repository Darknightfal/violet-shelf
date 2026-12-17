use serde::{Deserialize, Serialize};
use std::{ffi::c_void, ptr};
use windows_sys::Win32::{Foundation::ERROR_NOT_FOUND, Networking::WinHttp::*, Security::Credentials::*};

const TARGET: &str = "NYX Source Steam Library Sync";
const LIMIT: usize = 8 * 1024 * 1024;

#[derive(Deserialize, Serialize)]
pub(crate) struct OwnedGame {
    pub appid: u32,
    pub name: String,
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

fn credential() -> Result<Option<(String, String)>, String> {
    let mut raw = ptr::null_mut();
    if unsafe { CredReadW(wide(TARGET).as_ptr(), CRED_TYPE_GENERIC, 0, &mut raw) } == 0 {
        return if std::io::Error::last_os_error().raw_os_error() == Some(ERROR_NOT_FOUND as i32) {
            Ok(None)
        } else {
            Err("Windows Credential Manager could not read the Steam connection.".into())
        };
    }
    let result = unsafe {
        let info = &*raw;
        let bytes = if info.CredentialBlobSize == 0 { &[] } else {
            std::slice::from_raw_parts(info.CredentialBlob, info.CredentialBlobSize as usize)
        };
        serde_json::from_slice(bytes).map_err(|_| "The stored Steam connection is invalid.".to_string())
    };
    unsafe { CredFree(raw.cast()) };
    result.map(Some)
}

pub(crate) fn account() -> Result<Option<String>, String> {
    credential().map(|entry| entry.map(|(account, _)| account))
}

pub(crate) fn credentials(account: Option<String>, key: Option<String>) -> Result<(String, String), String> {
    let stored = credential()?;
    let account = account.filter(|value| !value.is_empty()).or_else(|| stored.as_ref().map(|entry| entry.0.clone()))
        .ok_or("Enter your SteamID64.")?;
    let key = key.filter(|value| !value.is_empty()).or_else(|| stored.filter(|entry| entry.0 == account).map(|entry| entry.1))
        .ok_or("Enter your Steam Web API key.")?;
    if account.len() != 17 || !account.bytes().all(|byte| byte.is_ascii_digit())
        || key.len() != 32 || !key.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("Enter a valid 17-digit SteamID64 and 32-character Steam Web API key.".into());
    }
    Ok((account, key))
}

pub(crate) fn save(account: &str, key: &str) -> Result<(), String> {
    let mut target = wide(TARGET);
    let mut value = serde_json::to_vec(&(account, key)).map_err(|_| "Could not prepare the Steam connection.")?;
    let record = CREDENTIALW {
        Type: CRED_TYPE_GENERIC, TargetName: target.as_mut_ptr(), Persist: CRED_PERSIST_LOCAL_MACHINE,
        CredentialBlob: value.as_mut_ptr(), CredentialBlobSize: value.len() as u32, ..Default::default()
    };
    let ok = unsafe { CredWriteW(&record, 0) };
    value.fill(0);
    if ok == 0 { Err("Windows Credential Manager could not save the Steam connection.".into()) } else { Ok(()) }
}

pub(crate) fn disconnect() -> Result<(), String> {
    if unsafe { CredDeleteW(wide(TARGET).as_ptr(), CRED_TYPE_GENERIC, 0) } != 0
        || std::io::Error::last_os_error().raw_os_error() == Some(ERROR_NOT_FOUND as i32) {
        Ok(())
    } else {
        Err("Windows Credential Manager could not remove the Steam connection.".into())
    }
}

struct Http(*mut c_void);
impl Http {
    fn open(raw: *mut c_void) -> Result<Self, String> {
        if raw.is_null() { Err("Could not connect to the Steam Web API.".into()) } else { Ok(Self(raw)) }
    }
}
impl Drop for Http {
    fn drop(&mut self) { unsafe { WinHttpCloseHandle(self.0); } }
}

#[derive(Deserialize)]
struct OwnedResponse { response: OwnedList }

#[derive(Deserialize)]
struct OwnedList {
    game_count: usize,
    #[serde(default)]
    games: Vec<OwnedGame>,
}

fn parse_library(body: &[u8]) -> Result<Vec<OwnedGame>, String> {
    let response = serde_json::from_slice::<OwnedResponse>(body)
        .map_err(|_| "Steam did not return a visible game library. Check your Game details privacy setting.")?.response;
    if response.game_count != response.games.len() {
        return Err("Steam returned an incomplete game library.".into());
    }
    Ok(response.games.into_iter().filter(|game| game.appid != 0 && !game.name.trim().is_empty()).collect())
}

pub(crate) fn fetch(account: &str, key: &str) -> Result<Vec<OwnedGame>, String> {
    let path = format!("/IPlayerService/GetOwnedGames/v1/?steamid={account}&include_appinfo=1&include_played_free_games=1");
    let (status, body) = request(&path, key)?;
    if status != 200 {
        return Err(format!("Steam rejected the library request (HTTP {status}). Check the API key and SteamID64."));
    }
    parse_library(&body)
}

#[derive(Deserialize, Serialize)]
pub(crate) struct Achievement {
    apiname: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    description: Option<String>,
    pub(crate) achieved: u8,
    #[serde(default)]
    pub(crate) unlocktime: u64,
}

#[derive(Deserialize)]
struct PlayerResponse { playerstats: PlayerStats }

#[derive(Deserialize)]
struct PlayerStats {
    success: bool,
    #[serde(default)]
    achievements: Vec<Achievement>,
    error: Option<String>,
}

fn parse_achievements(status: u32, body: &[u8]) -> Result<Vec<Achievement>, String> {
    if let Ok(response) = serde_json::from_slice::<PlayerResponse>(body) {
        let stats = response.playerstats;
        if status == 200 && stats.success { return Ok(stats.achievements); }
        if let Some(reason) = stats.error {
            let reason = reason.to_ascii_lowercase();
            if reason.contains("not public") || reason.contains("private") {
                return Err("Steam says the profile or game details are private. Check Steam → Edit Profile → Privacy Settings, including whether this game is marked private.".into());
            }
            if reason == "requested app has no stats" {
                return Err("Steam has no visible statistics for this game. It may have no achievements, or its progress may be private or unavailable for this account.".into());
            }
        }
    }
    match status {
        200 => Err("Steam did not return usable achievement progress for this game.".into()),
        401 => Err("Steam rejected the saved API key (HTTP 401). Check the Steam connection in Settings → Platforms.".into()),
        403 => Err("Steam denied access (HTTP 403) without a specific reason. Try another owned game with achievements. If library sync also fails, check your Steam API key and SteamID64.".into()),
        _ => Err(format!("Steam achievement progress is unavailable (HTTP {status}). Try again later.")),
    }
}

pub(crate) fn fetch_achievements(account: &str, key: &str, app_id: u32) -> Result<Vec<Achievement>, String> {
    let path = format!("/ISteamUserStats/GetPlayerAchievements/v1/?steamid={account}&appid={app_id}&l=english");
    let (status, body) = request(&path, key)?;
    parse_achievements(status, &body)
}

fn request(path: &str, key: &str) -> Result<(u32, Vec<u8>), String> {
    let null = ptr::null();
    let mut headers = wide(&format!("X-WebAPI-Key: {key}\r\n"));
    let path = wide(path);
    unsafe {
        let session = Http::open(WinHttpOpen(wide("NYX").as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null, null, 0))?;
        if WinHttpSetTimeouts(session.0, 5000, 5000, 5000, 10000) == 0 {
            return Err("Could not configure the Steam request.".into());
        }
        let connection = Http::open(WinHttpConnect(session.0, wide("api.steampowered.com").as_ptr(), 443, 0))?;
        let request = Http::open(WinHttpOpenRequest(connection.0, wide("GET").as_ptr(), path.as_ptr(), null, null, ptr::null(), WINHTTP_FLAG_SECURE))?;
        let policy = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
        if WinHttpSetOption(request.0, WINHTTP_OPTION_REDIRECT_POLICY, (&policy as *const u32).cast(), 4) == 0 {
            return Err("Could not configure the Steam request.".into());
        }
        let sent = WinHttpSendRequest(request.0, headers.as_ptr(), u32::MAX, ptr::null(), 0, 0, 0);
        headers.fill(0);
        if sent == 0 || WinHttpReceiveResponse(request.0, ptr::null_mut()) == 0 {
            return Err("The Steam Web API request failed. Check your connection and try again.".into());
        }
        let mut status = 0u32;
        let mut size = 4;
        if WinHttpQueryHeaders(request.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, null,
            (&mut status as *mut u32).cast(), &mut size, ptr::null_mut()) == 0 {
            return Err("Could not read the Steam Web API response status.".into());
        }
        if !matches!(status, 200 | 400 | 401 | 403) { return Ok((status, Vec::new())); }
        let mut body = Vec::new();
        let mut buffer = [0u8; 8192];
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(25);
        loop {
            let mut read = 0;
            if std::time::Instant::now() >= deadline || WinHttpReadData(request.0, buffer.as_mut_ptr().cast(), buffer.len() as u32, &mut read) == 0 {
                return Err("Steam did not finish returning the requested data.".into());
            }
            if read == 0 { break; }
            if body.len() + read as usize > LIMIT { return Err("The Steam response exceeded the size limit.".into()); }
            body.extend_from_slice(&buffer[..read as usize]);
        }
        Ok((status, body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_locked_achievements_from_private_or_unsupported_games() {
        let entries = parse_achievements(200, br#"{"playerstats":{"success":true,"achievements":[{"apiname":"FIRST","achieved":1,"unlocktime":42},{"apiname":"NEXT","achieved":0}]}}"#).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].unlocktime, 42);
        assert_eq!(entries[1].achieved, 0);
        assert!(parse_achievements(403, br#"{"playerstats":{"success":false,"error":"Profile is not public"}}"#).err().unwrap().contains("private"));
        assert!(parse_achievements(400, br#"{"playerstats":{"success":false,"error":"Requested app has no stats"}}"#).err().unwrap().contains("no visible statistics"));
        assert!(parse_achievements(403, b"Forbidden").err().unwrap().contains("HTTP 403"));
    }

    #[test]
    fn distinguishes_private_library_from_empty_and_reads_owned_games() {
        assert!(parse_library(br#"{"response":{}}"#).is_err());
        assert!(parse_library(br#"{"response":{"game_count":0}}"#).unwrap().is_empty());
        let games = parse_library(br#"{"response":{"game_count":1,"games":[{"appid":440,"name":"Team Fortress 2"}]}}"#).unwrap();
        assert_eq!(games[0].appid, 440);
    }
}
