use crate::{data, database_path, monitor::Monitor, overlay_hardware};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use std::{ffi::OsString, os::windows::{ffi::OsStringExt, io::{AsRawHandle, FromRawHandle, OwnedHandle}},
    path::PathBuf, sync::{Arc, Mutex}, thread, time::{Duration, Instant}};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT}, Graphics::Gdi::ClientToScreen,
    System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION},
    UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::{GetClientRect, GetForegroundWindow,
        GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetWindowPos, ShowWindow,
        HWND_TOPMOST, SW_HIDE, SWP_NOACTIVATE, SWP_SHOWWINDOW}},
};

pub(crate) const LABEL: &str = "game-overlay";

#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Metric { #[serde(alias = "cpu_temp")] Cpu, Ram, Session, #[serde(rename = "fps", skip_serializing)] RetiredFps, #[serde(alias = "gpu_temp")] Gpu }

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Position { TopLeft, TopCenter, #[default] TopRight, BottomLeft, BottomCenter, BottomRight }

#[derive(Clone, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct Settings { enabled: bool, position: Position, metrics: Vec<Metric>, metric_order: Vec<Metric> }

impl Default for Settings {
    fn default() -> Self {
        Self { enabled: false, position: Position::TopRight, metrics: vec![Metric::Cpu, Metric::Gpu, Metric::Ram, Metric::Session], metric_order: Vec::new() }
    }
}

impl Settings {
    fn normalize_order(&mut self) {
        let mut order = Vec::new();
        for metric in self.metric_order.iter().chain(&self.metrics).chain(&Self::default().metrics) {
            if !order.contains(metric) { order.push(*metric); }
        }
        self.metrics = order.iter().copied().filter(|metric| self.metrics.contains(metric)).collect();
        self.metric_order = order;
    }

    fn valid(&self) -> bool {
        !self.metrics.is_empty() && self.metrics.len() <= 4 && !self.metrics.contains(&Metric::RetiredFps)
            && self.metrics.iter().enumerate().all(|(i, metric)| !self.metrics[..i].contains(metric))
    }
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
struct Config { settings: Settings, metric_layout: u8 }

#[derive(Default)]
pub(crate) struct Overlay {
    config: Mutex<Config>,
}

#[derive(Serialize)]
pub(crate) struct Preferences { settings: Settings }

impl Config {
    fn upgrade(mut self) -> Self {
        if self.settings.metrics.contains(&Metric::RetiredFps) {
            self.settings.metrics.retain(|metric| *metric != Metric::RetiredFps);
            if self.settings.metrics.is_empty() { self.settings.metrics.push(Metric::Cpu); }
        }
        self.settings.metric_order.retain(|metric| *metric != Metric::RetiredFps);
        if self.metric_layout == 0 {
            let mut metrics = Vec::new();
            for metric in self.settings.metrics {
                if !metrics.contains(&metric) { metrics.push(metric); }
            }
            if !metrics.contains(&Metric::Gpu) {
                let index = metrics.iter().position(|metric| *metric == Metric::Cpu)
                    .map_or(metrics.len(), |index| index + 1);
                metrics.insert(index, Metric::Gpu);
            }
            self.settings.metrics = metrics;
            self.metric_layout = 1;
        }
        self.settings.normalize_order();
        self
    }

    fn preferences(&self) -> Preferences {
        Preferences { settings: self.settings.clone() }
    }
}

fn ensure_window(app: &AppHandle) -> Result<(), String> {
    if app.get_webview_window(LABEL).is_some() { return Ok(()) }
    let window = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("index.html".into()))
        .title("NYX performance overlay").visible(false).focused(false).focusable(false)
        .decorations(false).resizable(false).shadow(false).transparent(true)
        .always_on_top(true).skip_taskbar(true).inner_size(320.0, 20.0)
        .build().map_err(|error| error.to_string())?;
    if let Err(error) = window.set_ignore_cursor_events(true) {
        let _ = window.destroy();
        return Err(error.to_string());
    }
    Ok(())
}

fn save(app: &AppHandle, edit: impl FnOnce(&mut Config)) -> Result<Preferences, String> {
    let state = app.state::<Overlay>();
    let mut current = state.config.lock().map_err(|_| "Overlay settings are unavailable.")?;
    let mut next = current.clone();
    edit(&mut next);
    next.metric_layout = 1;
    let raw = serde_json::to_string(&next).map_err(|error| error.to_string())?;
    data::connect(&database_path(app)?)?.execute("INSERT OR REPLACE INTO overlay_preferences VALUES (1, ?1)", [raw])
        .map_err(|error| error.to_string())?;
    *current = next;
    Ok(current.preferences())
}

#[tauri::command]
pub(crate) fn overlay_preferences(state: tauri::State<'_, Overlay>) -> Result<Preferences, String> {
    state.config.lock().map(|config| config.preferences())
        .map_err(|_| "Overlay settings are unavailable.".into())
}

#[tauri::command]
pub(crate) async fn save_overlay_preferences(app: AppHandle, mut settings: Settings) -> Result<Preferences, String> {
    if !settings.valid() { return Err("Select at least one metric, without duplicates.".into()) }
    settings.metric_order.retain(|metric| *metric != Metric::RetiredFps);
    settings.normalize_order();
    tauri::async_runtime::spawn_blocking(move || {
        if settings.enabled { ensure_window(&app)?; }
        let enabled = settings.enabled;
        let current = save(&app, |config| config.settings = settings)?;
        if !enabled {
            if let Some(window) = app.get_webview_window(LABEL) { let _ = window.destroy(); }
        } else if !app.state::<Arc<Monitor>>().has_targets() {
            let handle = app.clone();
            tauri::async_runtime::spawn(async move { let _ = crate::discover_games(handle).await; });
        }
        Ok(current)
    }).await.map_err(|error| error.to_string())?
}

fn foreground() -> Option<(HWND, u32)> {
    unsafe {
        let window = GetForegroundWindow();
        if window.is_null() || IsIconic(window) != 0 || IsWindowVisible(window) == 0 { return None }
        let mut pid = 0;
        GetWindowThreadProcessId(window, &mut pid);
        (pid != 0 && pid != std::process::id()).then_some((window, pid))
    }
}

fn executable(pid: u32) -> Option<PathBuf> {
    unsafe {
        let raw = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if raw.is_null() { return None }
        let handle = OwnedHandle::from_raw_handle(raw);
        let mut path = [0u16; 32768];
        let mut length = path.len() as u32;
        if QueryFullProcessImageNameW(handle.as_raw_handle(), 0, path.as_mut_ptr(), &mut length) == 0 { return None }
        Some(PathBuf::from(OsString::from_wide(&path[..length as usize])))
    }
}

fn overlay_bounds(client: RECT, dpi: u32, metrics: &[Metric], position: Position) -> Option<(i32, i32, i32, i32)> {
    let scale = |px: i32| (i64::from(px) * i64::from(dpi.max(96)) / 96) as i32;
    let gap = scale(2);
    let width = scale(10 + metrics.iter().map(|metric| match metric {
        Metric::Gpu => 100,
        Metric::Session => 86,
        _ => 64,
    }).sum::<i32>());
    let height = scale(20);
    if client.right - client.left < width + 2 * gap || client.bottom - client.top < height + 2 * gap { return None }
    let x = match position {
        Position::TopLeft | Position::BottomLeft => client.left + gap,
        Position::TopCenter | Position::BottomCenter => client.left + (client.right - client.left - width) / 2,
        Position::TopRight | Position::BottomRight => client.right - gap - width,
    };
    let y = match position {
        Position::TopLeft | Position::TopCenter | Position::TopRight => client.top + gap,
        _ => client.bottom - gap - height,
    };
    Some((x, y, width, height))
}

fn bounds(window: HWND, settings: &Settings) -> Option<(i32, i32, i32, i32)> {
    unsafe {
        let mut client = RECT::default();
        let mut origin = POINT::default();
        if GetClientRect(window, &mut client) == 0 || ClientToScreen(window, &mut origin) == 0 { return None }
        client.left += origin.x; client.right += origin.x;
        client.top += origin.y; client.bottom += origin.y;
        overlay_bounds(client, GetDpiForWindow(window), &settings.metrics, settings.position)
    }
}

#[derive(Clone, Serialize)]
struct Sample { metrics: Vec<Metric>, cpu: Option<f32>, gpu: Option<f64>, ram: Option<f64>, session: u64,
    gpu_temp: Option<f64> }

struct GameSample {
    pid: u32,
    measured: Option<Instant>,
    hardware_polled: Option<Instant>,
}

pub(crate) fn start(app: AppHandle, database: PathBuf) {
    let config = data::connect(&database).ok().and_then(|connection| connection.query_row(
        "SELECT settings FROM overlay_preferences WHERE id = 1", [], |row| row.get::<_, String>(0),
    ).optional().ok().flatten()).and_then(|raw| serde_json::from_str::<Config>(&raw).ok())
        .map(Config::upgrade).filter(|config| config.settings.valid()).unwrap_or_else(|| Config::default().upgrade());
    if config.settings.enabled {
        let _ = ensure_window(&app);
    }
    if let Ok(mut current) = app.state::<Overlay>().config.lock() { *current = config; }
    let _ = thread::Builder::new().name("nyx-overlay".into()).spawn(move || run(app));
}

fn run(app: AppHandle) {
    let monitor = app.state::<Arc<Monitor>>().inner().clone();
    let state = app.state::<Overlay>();
    let mut system = System::new();
    let mut game: Option<GameSample> = None;
    let mut displayed = None;
    let mut verified = None;
    let mut hardware_reader: Option<overlay_hardware::Reader> = None;
    loop {
        let config = state.config.lock().map(|config| config.clone()).unwrap_or_default();
        let window = app.get_webview_window(LABEL);
        let overlay = window.as_ref().and_then(|window| window.hwnd().ok()).map(|handle| handle.0 as HWND);
        let focused = config.settings.enabled.then(foreground).flatten().filter(|&(hwnd, pid)| {
            if let Some((previous, matched, checked)) = verified {
                if pid == previous && Instant::now().duration_since(checked) < Duration::from_secs(1) { return matched }
            }
            let matched = executable(pid).and_then(|path| monitor.match_game_window(hwnd, &path)).is_some();
            verified = Some((pid, matched, Instant::now()));
            matched
        });
        let target = focused.and_then(|(window, pid)| bounds(window, &config.settings).map(|area| (window, pid, area)));
        if let (Some(window), Some(overlay), Some((focused, pid, area))) = (window.as_ref(), overlay, target) {
            if game.as_ref().is_none_or(|game| game.pid != pid) {
                if displayed.take().is_some() { unsafe { ShowWindow(overlay, SW_HIDE); } }
                let _ = window.emit_to(tauri::EventTarget::webview_window(LABEL), "overlay-sample", Option::<Sample>::None);
                game = Some(GameSample { pid, measured: None, hardware_polled: None });
            }
            if let Some(sample) = &mut game {
                let now = Instant::now();
                if sample.measured.is_none_or(|last| now.duration_since(last) >= Duration::from_secs(1)) {
                    let previous = sample.measured.replace(now);
                    let mut hardware = overlay_hardware::Hardware::default();
                    let cpu_enabled = config.settings.metrics.contains(&Metric::Cpu);
                    let gpu_enabled = config.settings.metrics.contains(&Metric::Gpu);
                    if gpu_enabled {
                        if hardware_reader.is_none() { hardware_reader = overlay_hardware::Reader::start(); }
                        if let Some(reader) = &hardware_reader {
                            if sample.hardware_polled.is_none_or(|last| now.duration_since(last) >= Duration::from_secs(2)) {
                                sample.hardware_polled = Some(now);
                                reader.poll();
                            }
                            hardware = reader.latest();
                        }
                    }
                    if cpu_enabled { system.refresh_cpu_usage(); }
                    let ram = if config.settings.metrics.contains(&Metric::Ram) {
                        system.refresh_memory();
                        let total = system.total_memory();
                        (total > 0).then(|| (system.used_memory() as f64 * 100.0 / total as f64).clamp(0.0, 100.0))
                    } else { None };
                    let process_id = Pid::from_u32(pid);
                    system.refresh_processes_specifics(ProcessesToUpdate::Some(&[process_id]), true,
                        ProcessRefreshKind::nothing());
                    if let Some(process) = system.process(process_id) {
                        let _ = window.emit_to(tauri::EventTarget::webview_window(LABEL), "overlay-sample", Sample { metrics: config.settings.metrics.clone(),
                            cpu: previous.filter(|_| cpu_enabled).map(|_| system.global_cpu_usage().clamp(0.0, 100.0)),
                            gpu: hardware.gpu_usage, ram, session: process.run_time(),
                            gpu_temp: hardware.gpu_temp });
                    }
                }
                if foreground() == Some((focused, pid)) {
                    if displayed != Some(area) {
                        let (x, y, width, height) = area;
                        if unsafe { SetWindowPos(overlay, HWND_TOPMOST, x, y, width, height, SWP_NOACTIVATE | SWP_SHOWWINDOW) } != 0 {
                            displayed = Some(area);
                        }
                    }
                    thread::sleep(Duration::from_millis(125));
                    continue;
                }
            }
        }
        if displayed.take().is_some() {
            if let Some(overlay) = overlay { unsafe { ShowWindow(overlay, SW_HIDE); } }
        }
        game = None;
        thread::sleep(Duration::from_millis(if config.settings.enabled { 125 } else { 500 }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_overlay_inside_game_and_validates_metric_order() {
        let game = RECT { left: -1200, top: 50, right: -200, bottom: 650 };
        let metrics = Settings::default().metrics;
        assert_eq!(overlay_bounds(game, 96, &metrics, Position::TopRight), Some((-526, 52, 324, 20)));
        assert_eq!(overlay_bounds(game, 144, &[Metric::Cpu], Position::BottomLeft), Some((-1197, 617, 111, 30)));
        assert!(overlay_bounds(RECT { right: 150, bottom: 100, ..Default::default() }, 96, &metrics, Position::TopLeft).is_none());
        assert!(Settings::default().valid());
        assert!(!Settings { metrics: vec![Metric::Cpu, Metric::Cpu], ..Default::default() }.valid());
    }

    #[test]
    fn removes_legacy_fps_and_coalesces_temperature_metrics() {
        let config: Config = serde_json::from_str(r#"{"settings":{"enabled":true,"metrics":["cpu","fps","ram","cpu_temp","gpu_temp"]}}"#).unwrap();
        assert_eq!(config.upgrade().settings.metrics, [Metric::Cpu, Metric::Ram, Metric::Gpu]);
        let fps_only: Config = serde_json::from_str(r#"{"metric_layout":1,"settings":{"enabled":true,"position":"bottom_left","metrics":["fps"],"metric_order":["ram","fps","cpu"]}}"#).unwrap();
        let settings = fps_only.upgrade().settings;
        assert!(settings.enabled);
        assert!(matches!(settings.position, Position::BottomLeft));
        assert_eq!(settings.metrics, [Metric::Cpu]);
        assert_eq!(settings.metric_order, [Metric::Ram, Metric::Cpu, Metric::Gpu, Metric::Session]);
    }

    #[test]
    fn disabled_metric_keeps_its_position_after_serialization() {
        let mut config = Config::default().upgrade();
        config.settings.metrics.retain(|metric| *metric != Metric::Cpu);
        let raw = serde_json::to_string(&config).unwrap();
        let mut restored = serde_json::from_str::<Config>(&raw).unwrap().upgrade().settings;
        assert_eq!(restored.metric_order[0], Metric::Cpu);
        assert!(!restored.metrics.contains(&Metric::Cpu));
        restored.metrics.push(Metric::Cpu);
        restored.normalize_order();
        assert_eq!(restored.metrics[0], Metric::Cpu);
    }
}
