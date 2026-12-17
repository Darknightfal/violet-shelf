use std::{collections::BTreeMap, ffi::c_void, sync::{Arc, Mutex, mpsc::{SyncSender, sync_channel}}, thread, time::{Duration, Instant}};
use windows::{
    core::{BSTR, PCWSTR, s, w},
    Win32::{Foundation::{FreeLibrary, HMODULE}, System::{
        Com::{CoCreateInstance, CoInitializeEx, CoSetProxyBlanket, CoUninitialize, CLSCTX_INPROC_SERVER,
            COINIT_MULTITHREADED, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE},
        Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE},
        LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32},
        Variant::VARIANT,
        Wmi::{IWbemClassObject, IWbemLocator, IWbemServices, WbemLocator, WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY},
    }},
};

#[derive(Clone, Copy, Default)]
pub(crate) struct Hardware { pub gpu_temp: Option<f64>, pub gpu_usage: Option<f64> }

type Snapshot = Arc<Mutex<Option<(Instant, Hardware)>>>;

pub(crate) struct Reader {
    request: SyncSender<()>,
    latest: Snapshot,
}

impl Reader {
    pub(crate) fn start() -> Option<Self> {
        let (request, receiver) = sync_channel::<()>(1);
        let latest = Arc::new(Mutex::new(None));
        let samples = latest.clone();
        thread::Builder::new().name("nyx-overlay-hardware".into()).spawn(move || {
            if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok() }.is_err() { return }
            {
                let mut sensors = None;
                let mut counters = None;
                let mut nvml = None;
                while receiver.recv().is_ok() {
                    if sensors.is_none() {
                        sensors = connect(r"ROOT\LibreHardwareMonitor").or_else(|_| connect(r"ROOT\OpenHardwareMonitor")).ok();
                    }
                    let temperature = sensors.as_ref().and_then(|connection| read_gpu_temperature(connection).ok());
                    if temperature.is_none() { sensors = None; }
                    let gpu_temp = temperature.flatten().or_else(|| {
                        nvml.get_or_insert_with(Nvml::load).as_ref().and_then(Nvml::temperature)
                    });
                    if counters.is_none() { counters = connect(r"ROOT\CIMV2").ok(); }
                    let gpu_usage = counters.as_ref().and_then(|connection| gpu_usage(connection).ok()).flatten();
                    let values = Hardware { gpu_temp, gpu_usage };
                    if let Ok(mut cached) = samples.lock() { *cached = Some((Instant::now(), values)); }
                }
            }
            unsafe { CoUninitialize(); }
        }).ok()?;
        Some(Self { request, latest })
    }

    pub(crate) fn poll(&self) { let _ = self.request.try_send(()); }

    pub(crate) fn latest(&self) -> Hardware {
        self.latest.lock().ok().and_then(|value| *value)
            .filter(|(at, _)| at.elapsed() < Duration::from_secs(8)).map(|(_, values)| values).unwrap_or_default()
    }
}

fn connect(namespace: &str) -> windows::core::Result<IWbemServices> {
    unsafe {
        let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
        let empty = BSTR::new();
        let services = locator.ConnectServer(&BSTR::from(namespace), &empty, &empty, &empty, 0, &empty, None)?;
        CoSetProxyBlanket(&services, RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE, PCWSTR::null(), RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE)?;
        Ok(services)
    }
}

fn read_gpu_temperature(services: &IWbemServices) -> windows::core::Result<Option<f64>> {
    let rows = unsafe { services.ExecQuery(&BSTR::from("WQL"),
        &BSTR::from("SELECT Identifier, Name, Value FROM Sensor WHERE SensorType = 'Temperature' AND Identifier LIKE '/gpu-%'"),
        WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None)? };
    let mut temperatures = SensorSelection::default();
    for _ in 0..256 {
        let mut record = [None];
        let mut returned = 0;
        unsafe { rows.Next(1200, &mut record, &mut returned).ok()?; }
        let Some(row) = record[0].take() else { break };
        let Some(id) = property(&row, w!("Identifier")).and_then(|value| BSTR::try_from(&value).ok()) else { continue };
        let Some(name) = property(&row, w!("Name")).and_then(|value| BSTR::try_from(&value).ok()) else { continue };
        let Some(value) = property(&row, w!("Value")).and_then(|value| f64::try_from(&value).ok()) else { continue };
        temperatures.add(&id.to_string(), &name.to_string(), value);
    }
    Ok(temperatures.gpu)
}

fn gpu_usage(services: &IWbemServices) -> windows::core::Result<Option<f64>> {
    let rows = unsafe { services.ExecQuery(&BSTR::from("WQL"),
        &BSTR::from("SELECT Name, UtilizationPercentage FROM Win32_PerfFormattedData_GPUPerformanceCounters_GPUEngine"),
        WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None)? };
    let mut engines = BTreeMap::new();
    let mut batch = [const { None }; 32];
    for _ in 0..64 {
        let mut returned = 0;
        unsafe { rows.Next(1200, &mut batch, &mut returned).ok()?; }
        if returned == 0 { break; }
        for row in batch.iter_mut().filter_map(Option::take) {
            let Some(name) = property(&row, w!("Name")).and_then(|value| BSTR::try_from(&value).ok()) else { continue };
            let Some(value) = property(&row, w!("UtilizationPercentage")).and_then(|value| f64::try_from(&value).ok()) else { continue };
            add_engine(&mut engines, &name.to_string(), value);
        }
    }
    Ok(engines.into_values().reduce(f64::max).map(|value| value.clamp(0.0, 100.0)))
}

fn add_engine(engines: &mut BTreeMap<String, f64>, instance: &str, value: f64) {
    // The same physical engine is reported separately for every process.
    let Some((pid, engine)) = instance.split_once("_luid_") else { return };
    if pid.starts_with("pid_") && engine.contains("_eng_") && (0.0..=100.0).contains(&value) {
        *engines.entry(engine.into()).or_default() += value;
    }
}

type NvmlDevice = *mut c_void;
type NvmlStatus = unsafe extern "C" fn() -> i32;
type NvmlCount = unsafe extern "C" fn(*mut u32) -> i32;
type NvmlHandle = unsafe extern "C" fn(u32, *mut NvmlDevice) -> i32;
type NvmlTemp = unsafe extern "C" fn(NvmlDevice, u32, *mut u32) -> i32;

struct SystemLibrary(HMODULE);
impl Drop for SystemLibrary {
    fn drop(&mut self) { let _ = unsafe { FreeLibrary(self.0) }; }
}

struct Nvml { _library: SystemLibrary, count: NvmlCount, handle: NvmlHandle, temp: NvmlTemp, shutdown: NvmlStatus }

impl Nvml {
    fn load() -> Option<Self> {
        unsafe {
            // Only the already installed NVIDIA driver library in System32 is eligible.
            let library = SystemLibrary(LoadLibraryExW(w!("nvml.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?);
            let init: NvmlStatus = std::mem::transmute(GetProcAddress(library.0, s!("nvmlInit_v2"))?);
            let shutdown: NvmlStatus = std::mem::transmute(GetProcAddress(library.0, s!("nvmlShutdown"))?);
            let count: NvmlCount = std::mem::transmute(GetProcAddress(library.0, s!("nvmlDeviceGetCount_v2"))?);
            let handle: NvmlHandle = std::mem::transmute(GetProcAddress(library.0, s!("nvmlDeviceGetHandleByIndex_v2"))?);
            let temp: NvmlTemp = std::mem::transmute(GetProcAddress(library.0, s!("nvmlDeviceGetTemperature"))?);
            if init() != 0 { return None; }
            Some(Self { _library: library, shutdown, count, handle, temp })
        }
    }

    fn temperature(&self) -> Option<f64> {
        let mut count = 0;
        if unsafe { (self.count)(&mut count) } != 0 { return None; }
        (0..count.min(16)).filter_map(|index| {
            let mut device = std::ptr::null_mut();
            let mut degrees = 0;
            unsafe {
                if (self.handle)(index, &mut device) != 0 || (self.temp)(device, 0, &mut degrees) != 0 { return None }
            }
            (1..=150).contains(&degrees).then_some(f64::from(degrees))
        }).reduce(f64::max)
    }
}

impl Drop for Nvml {
    fn drop(&mut self) { let _ = unsafe { (self.shutdown)() }; }
}

fn property(row: &IWbemClassObject, name: PCWSTR) -> Option<VARIANT> {
    let mut value = VARIANT::default();
    unsafe { row.Get(name, 0, &mut value, None, None).ok()?; }
    Some(value)
}

#[derive(Default)]
struct SensorSelection { gpu: Option<f64> }

impl SensorSelection {
    fn add(&mut self, id: &str, name: &str, value: f64) {
        if !(-10.0..=150.0).contains(&value) || value == 0.0 { return }
        let name = name.to_ascii_lowercase();
        let Some(hardware) = id.trim_start_matches('/').split('/').next() else { return };
        if matches!(hardware, "gpu-nvidia" | "gpu-amd" | "gpu-intel")
            && matches!(name.as_str(), "gpu core" | "gpu package" | "gpu temperature") {
            self.gpu = Some(self.gpu.map_or(value, |current| current.max(value)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::SensorSelection;

    #[test]
    fn uses_gpu_core_without_confusing_cpu_or_hotspot_sensors() {
        let mut sensors = SensorSelection::default();
        for (id, name, value) in [
            ("/lpc/0/temperature/0", "CPU", 80.0), ("/intelcpu/0/temperature/0", "Core #1", 85.0),
            ("/intelcpu/0/temperature/1", "CPU Package", 66.0), ("/gpu-amd/0/temperature/1", "GPU Hot Spot", 88.0),
            ("/gpu-nvidia/1/temperature/0", "GPU Core", 54.0), ("/gpu-intel/0/temperature/0", "GPU Core", f64::NAN),
        ] { sensors.add(id, name, value); }
        assert_eq!(sensors.gpu, Some(54.0));
    }

}
