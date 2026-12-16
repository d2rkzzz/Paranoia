//! Live system stats for the HUD strip. Read only when the panel asks
//! (stats enabled + Home open), so idle cost stays zero. CPU/RAM come from
//! cheap Win32 calls; GPU and network come from WMI performance counters,
//! cached for 2s because WMI queries are not free. No FPS: measuring the
//! foreground game's frame rate honestly needs a PresentMon-style hook,
//! which Paranoia does not ship, so the UI simply does not show one.
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;

#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    pub cpu: f64,          // percent, all cores
    pub ram_used_gb: f64,
    pub ram_total_gb: f64,
    pub gpu: Option<f64>,  // percent, None when the counter is unavailable
    pub net_mbps: Option<f64>,
}

fn ft(f: &FILETIME) -> u64 {
    ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
}

static LAST_CPU: Mutex<Option<(u64, u64, u64)>> = Mutex::new(None);

fn cpu_percent() -> f64 {
    unsafe {
        let (mut idle, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
        if GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)).is_err() {
            return 0.0;
        }
        let cur = (ft(&idle), ft(&kernel), ft(&user));
        let mut last = LAST_CPU.lock().unwrap();
        let pct = match *last {
            Some((i, k, u)) => {
                let total = (cur.1 - k) + (cur.2 - u);
                if total == 0 { 0.0 } else { 100.0 * (1.0 - (cur.0 - i) as f64 / total as f64) }
            }
            None => 0.0,
        };
        *last = Some(cur);
        pct.clamp(0.0, 100.0)
    }
}

fn ram() -> (f64, f64) {
    unsafe {
        let mut m = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        if GlobalMemoryStatusEx(&mut m).is_err() {
            return (0.0, 0.0);
        }
        let gb = 1024.0 * 1024.0 * 1024.0;
        ((m.ullTotalPhys - m.ullAvailPhys) as f64 / gb, m.ullTotalPhys as f64 / gb)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct GpuEngine { utilization_percentage: u32 }
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct NetIf { bytes_total_persec: u64 }

static WMI_CACHE: Mutex<Option<(Instant, Option<f64>, Option<f64>)>> = Mutex::new(None);

fn gpu_net() -> (Option<f64>, Option<f64>) {
    {
        let cache = WMI_CACHE.lock().unwrap();
        if let Some((at, g, n)) = *cache {
            if at.elapsed() < Duration::from_secs(2) {
                return (g, n);
            }
        }
    }
    let mut gpu = None;
    let mut net = None;
    if let Ok(com) = wmi::COMLibrary::new() {
        if let Ok(conn) = wmi::WMIConnection::new(com) {
            if let Ok(rows) = conn.raw_query::<GpuEngine>(
                "SELECT UtilizationPercentage FROM Win32_PerfFormattedData_GPUPerformanceCounters_GPUEngine",
            ) {
                if !rows.is_empty() {
                    // Sum of per-engine use, capped: engines overlap, so the
                    // raw sum can pass 100 on busy cards.
                    gpu = Some((rows.iter().map(|r| r.utilization_percentage).sum::<u32>() as f64).min(100.0));
                }
            }
            if let Ok(rows) = conn.raw_query::<NetIf>(
                "SELECT BytesTotalPersec FROM Win32_PerfFormattedData_Tcpip_NetworkInterface",
            ) {
                if !rows.is_empty() {
                    net = Some(rows.iter().map(|r| r.bytes_total_persec).sum::<u64>() as f64 * 8.0 / 1_000_000.0);
                }
            }
        }
    }
    *WMI_CACHE.lock().unwrap() = Some((Instant::now(), gpu, net));
    (gpu, net)
}

#[tauri::command]
pub fn stats_get() -> Stats {
    let (ram_used_gb, ram_total_gb) = ram();
    let (gpu, net_mbps) = gpu_net();
    Stats { cpu: cpu_percent(), ram_used_gb, ram_total_gb, gpu, net_mbps }
}
