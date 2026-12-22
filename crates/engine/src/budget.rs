//! Memory budgets of the preview (design `docs/design/performance.md` §6): how much it caches and
//! how many readers it opens on this machine, and what it gives up when GPU memory runs short.
//!
//! The policy is pure: [`budgets`] picks the limits for an adapter, [`pressure`] turns readings
//! into a level with hysteresis, [`degraded`] shrinks the limits for a level. The preview thread
//! reads the memory ([`read_vram`]) once a second and applies the result to its own caches and
//! readers. An export does not use any of it: it keeps `CacheBudget::EXPORT` and its own reader
//! limits, so its output and speed never depend on the preview.
//!
//! `CUTFRAME_VRAM_BUDGET_MB=<n>` replaces the budget the system reports (the usage stays the
//! real one), to see the degradation by hand.

use std::sync::Arc;

use app_core::Time;

use crate::playback::scheduler::LOOKAHEAD;
use crate::render::{CacheBudget, DeviceKind, GpuContext};

/// Debugging override of the GPU memory budget, in MB.
const VRAM_BUDGET_ENV: &str = "CUTFRAME_VRAM_BUDGET_MB";

const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;

/// A discrete GPU with a smaller budget than this gets the limits of an integrated one.
const SMALL_VRAM: u64 = 4 * GIB;
/// A machine with at most this much RAM gets the smallest hardware limits.
const SMALL_RAM: u64 = 8 * GIB;

/// Clips that start this soon get a reader while memory is critical.
const CRITICAL_LOOKAHEAD: Time = Time(app_core::FLICKS_PER_SECOND / 2);
/// Hardware readers while memory is critical.
const CRITICAL_HW_READERS: usize = 2;

/// GPU memory of this process, in bytes: what the system lets it use now, and what it uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryReading {
    pub budget: u64,
    pub used: u64,
}

/// Where the preview gets its readings from ([`read_vram`]; tests force their own). Called on
/// the preview thread once a second; must not block.
pub type VramReader = Arc<dyn Fn(&GpuContext) -> Option<MemoryReading> + Send + Sync>;

/// What [`budgets`] decides on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BudgetInputs {
    pub device: DeviceKind,
    pub vram: Option<MemoryReading>,
    /// Physical memory in bytes; `None` when unknown.
    pub ram_total: Option<u64>,
}

/// The limits of the preview.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budgets {
    /// GPU bytes of converted source frames.
    pub source_cache: u64,
    /// GPU bytes of text and shape rasters.
    pub raster_cache: u64,
    /// CPU bytes of decoded images.
    pub image_cache: u64,
    pub max_readers: usize,
    pub max_hw_readers: usize,
    /// How far ahead of playback clips get a reader, at 1x.
    pub lookahead: Time,
    /// Play at half the resolution, or less when the user chose less.
    pub half_quality: bool,
    /// Cost from which a frame counts as heavy (render cache, §4.4).
    pub heavy_threshold: u32,
}

impl Budgets {
    /// The compositor's part.
    pub fn caches(&self) -> CacheBudget {
        CacheBudget {
            max_bytes: self.source_cache,
            max_raster_bytes: self.raster_cache,
            max_per_media: None,
        }
    }
}

/// How short GPU memory is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum Pressure {
    #[default]
    Normal,
    Tight,
    Critical,
}

impl Pressure {
    /// Whether making derived files (proxies, render cache) has to wait: the first step of the
    /// degradation, done by the shell.
    pub fn holds_derived_work(self) -> bool {
        self != Self::Normal
    }
}

/// The limits for a machine without memory pressure (the table of §6.1).
pub fn budgets(inputs: &BudgetInputs) -> Budgets {
    let limits = |source: u64, raster: u64, image: u64, readers: usize, hw: usize| Budgets {
        source_cache: source * MIB,
        raster_cache: raster * MIB,
        image_cache: image * MIB,
        max_readers: readers,
        max_hw_readers: hw,
        lookahead: LOOKAHEAD,
        half_quality: false,
        heavy_threshold: match inputs.device {
            DeviceKind::Software => 6,
            DeviceKind::Integrated => 10,
            DeviceKind::Discrete | DeviceKind::Virtual | DeviceKind::Other => 24,
        },
    };
    if inputs.device == DeviceKind::Software {
        return limits(128, 96, 256, 4, 0);
    }
    if inputs.ram_total.is_some_and(|ram| ram <= SMALL_RAM) {
        return limits(128, 96, 256, 6, 3);
    }
    match inputs.vram {
        Some(vram) if inputs.device == DeviceKind::Integrated || vram.budget < SMALL_VRAM => {
            limits(192, 128, 384, 8, 4)
        }
        _ => limits(256, 256, 512, 8, 4),
    }
}

/// The level after `previous` for a new reading: up at once from 85 % and 95 % of the budget, down
/// one level per reading and only below 75 % (from `Tight`) and 88 % (from `Critical`), so a
/// usage near a limit does not switch the limits every second. `Normal` without a reading.
pub fn pressure(previous: Pressure, vram: Option<MemoryReading>) -> Pressure {
    let Some(vram) = vram.filter(|vram| vram.budget > 0) else {
        return Pressure::Normal;
    };
    let at_least =
        |percent: u64| u128::from(vram.used) * 100 >= u128::from(vram.budget) * u128::from(percent);
    match previous {
        _ if at_least(95) => Pressure::Critical,
        Pressure::Critical if at_least(88) => Pressure::Critical,
        Pressure::Critical => Pressure::Tight,
        _ if at_least(85) => Pressure::Tight,
        Pressure::Tight if at_least(75) => Pressure::Tight,
        _ => Pressure::Normal,
    }
}

/// `base` under `pressure` (§6.1): smaller caches from `Tight`; fewer hardware readers, a shorter
/// lookahead and half quality while playing at `Critical`.
pub fn degraded(base: Budgets, pressure: Pressure) -> Budgets {
    let mut limits = base;
    if pressure >= Pressure::Tight {
        limits.source_cache /= 2;
        limits.raster_cache /= 2;
        limits.image_cache /= 2;
    }
    if pressure == Pressure::Critical {
        limits.max_hw_readers = limits.max_hw_readers.min(CRITICAL_HW_READERS);
        limits.lookahead = limits.lookahead.min(CRITICAL_LOOKAHEAD);
        limits.half_quality = true;
    }
    limits
}

/// The GPU memory of `gpu`'s adapter: DXGI's local segment on Windows (for an integrated GPU that
/// is system memory), with the budget of [`VRAM_BUDGET_ENV`] when set. `None` elsewhere and when
/// the query fails.
pub fn read_vram(gpu: &GpuContext) -> Option<MemoryReading> {
    let reading = query_vram(gpu)?;
    Some(MemoryReading {
        budget: forced_budget().unwrap_or(reading.budget),
        ..reading
    })
}

/// The value of [`VRAM_BUDGET_ENV`] in bytes, read once.
fn forced_budget() -> Option<u64> {
    static BUDGET: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *BUDGET.get_or_init(|| {
        let value = std::env::var(VRAM_BUDGET_ENV).ok()?;
        let budget = parse_budget_mb(&value);
        if budget.is_none() {
            tracing::warn!(value, "invalid {VRAM_BUDGET_ENV} value, ignored");
        }
        budget
    })
}

fn parse_budget_mb(value: &str) -> Option<u64> {
    let mb: u64 = value.trim().parse().ok()?;
    mb.checked_mul(MIB).filter(|&bytes| bytes > 0)
}

#[cfg(windows)]
fn query_vram(gpu: &GpuContext) -> Option<MemoryReading> {
    use windows::Win32::Graphics::Dxgi::DXGI_MEMORY_SEGMENT_GROUP_LOCAL;

    // SAFETY: the guard only lives for this function, and the adapter is only queried.
    let adapter = unsafe { gpu.adapter.as_hal::<wgpu::hal::api::Dx12>() }?;
    let info = adapter
        .raw_adapter()
        .query_video_memory_info(DXGI_MEMORY_SEGMENT_GROUP_LOCAL)
        .ok()?;
    Some(MemoryReading {
        budget: info.Budget,
        used: info.CurrentUsage,
    })
}

#[cfg(not(windows))]
fn query_vram(_: &GpuContext) -> Option<MemoryReading> {
    None
}

/// The physical memory of this machine in bytes (Windows; `None` elsewhere).
pub fn ram_total() -> Option<u64> {
    #[cfg(windows)]
    {
        use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

        let mut status = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        // SAFETY: a writable struct with its length set, as the call requires.
        unsafe { GlobalMemoryStatusEx(&mut status) }.ok()?;
        Some(status.ullTotalPhys)
    }
    #[cfg(not(windows))]
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vram(budget_gib: u64) -> Option<MemoryReading> {
        Some(MemoryReading {
            budget: budget_gib * GIB,
            used: 0,
        })
    }

    #[test]
    fn budgets_of_each_kind_of_machine() {
        let row = |device, vram, ram_gib: Option<u64>| {
            let b = budgets(&BudgetInputs {
                device,
                vram,
                ram_total: ram_gib.map(|gib| gib * GIB),
            });
            assert_eq!(b.lookahead, LOOKAHEAD);
            assert!(!b.half_quality);
            (
                [b.source_cache, b.raster_cache, b.image_cache].map(|bytes| bytes / MIB),
                (b.max_readers, b.max_hw_readers),
                b.heavy_threshold,
            )
        };
        use DeviceKind::{Discrete, Integrated, Other, Software};
        let large = [256, 256, 512];
        let medium = [192, 128, 384];
        let small = [128, 96, 256];
        for (device, vram, ram, expected) in [
            (Discrete, vram(8), Some(32), (large, (8, 4), 24)),
            (Discrete, vram(4), Some(32), (large, (8, 4), 24)),
            (Discrete, vram(3), Some(32), (medium, (8, 4), 24)),
            (Other, vram(8), Some(32), (large, (8, 4), 24)),
            (Integrated, vram(16), Some(32), (medium, (8, 4), 10)),
            // No reading (macOS): the limits from before the budgets.
            (Discrete, None, None, (large, (8, 4), 24)),
            (Integrated, None, None, (large, (8, 4), 10)),
            (Discrete, vram(8), Some(8), (small, (6, 3), 24)),
            (Integrated, vram(4), Some(8), (small, (6, 3), 10)),
            (Integrated, vram(4), Some(9), (medium, (8, 4), 10)),
            (Software, vram(16), Some(32), (small, (4, 0), 6)),
            (Software, None, Some(4), (small, (4, 0), 6)),
        ] {
            assert_eq!(
                row(device, vram, ram),
                expected,
                "{device:?} {vram:?} {ram:?}"
            );
        }
    }

    #[test]
    fn without_a_reading_the_preview_keeps_its_old_limits() {
        let b = budgets(&BudgetInputs {
            device: DeviceKind::Discrete,
            vram: None,
            ram_total: None,
        });
        assert_eq!(b.caches(), CacheBudget::PREVIEW);
        let readers = crate::media::readers::ReaderOptions::default();
        assert_eq!(b.max_readers, readers.max_readers);
        assert_eq!(b.max_hw_readers, readers.max_hw_readers);
    }

    #[test]
    fn pressure_rises_at_once_and_falls_late() {
        use Pressure::{Critical, Normal, Tight};
        for (previous, percent, expected) in [
            (Normal, 0, Normal),
            (Normal, 84, Normal),
            (Normal, 85, Tight),
            (Normal, 94, Tight),
            (Normal, 95, Critical),
            (Normal, 140, Critical),
            (Tight, 95, Critical),
            (Tight, 84, Tight),
            (Tight, 75, Tight),
            (Tight, 74, Normal),
            (Critical, 94, Critical),
            (Critical, 88, Critical),
            (Critical, 87, Tight),
            // One level at a time.
            (Critical, 10, Tight),
        ] {
            let reading = MemoryReading {
                budget: 1000,
                used: percent * 10,
            };
            assert_eq!(
                pressure(previous, Some(reading)),
                expected,
                "{previous:?} at {percent} %"
            );
        }
        assert_eq!(pressure(Critical, None), Normal, "no reading");
        let empty = MemoryReading { budget: 0, used: 5 };
        assert_eq!(pressure(Critical, Some(empty)), Normal, "no budget");
    }

    #[test]
    fn a_usage_around_a_limit_does_not_flicker() {
        let mut level = Pressure::Normal;
        let mut changes = 0;
        for n in 0..100 {
            let used = if n % 2 == 0 { 86 } else { 80 };
            let next = pressure(level, Some(MemoryReading { budget: 100, used }));
            changes += u32::from(next != level);
            level = next;
        }
        assert_eq!((level, changes), (Pressure::Tight, 1));
    }

    #[test]
    fn degradation_steps() {
        let base = budgets(&BudgetInputs {
            device: DeviceKind::Discrete,
            vram: None,
            ram_total: None,
        });
        assert_eq!(degraded(base, Pressure::Normal), base);
        let tight = Budgets {
            source_cache: 128 * MIB,
            raster_cache: 128 * MIB,
            image_cache: 256 * MIB,
            ..base
        };
        assert_eq!(degraded(base, Pressure::Tight), tight);
        assert_eq!(
            degraded(base, Pressure::Critical),
            Budgets {
                max_hw_readers: 2,
                lookahead: Time::from_flicks(app_core::FLICKS_PER_SECOND / 2),
                half_quality: true,
                ..tight
            }
        );
        let software = Budgets {
            max_hw_readers: 0,
            ..base
        };
        assert_eq!(degraded(software, Pressure::Critical).max_hw_readers, 0);
        assert!(!Pressure::Normal.holds_derived_work());
        assert!(Pressure::Tight.holds_derived_work());
        assert!(Pressure::Critical.holds_derived_work());
    }

    #[test]
    fn forced_budgets() {
        assert_eq!(parse_budget_mb(" 512 "), Some(512 * MIB));
        for bad in ["", "0", "-1", "1.5", "lots", "18446744073709551615"] {
            assert_eq!(parse_budget_mb(bad), None, "{bad:?}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_reports_memory() {
        let gpu = GpuContext::for_tests().expect("WARP");
        let reading = read_vram(&gpu).expect("a reading");
        assert!(reading.budget > 0, "{reading:?}");
        assert!(ram_total().expect("RAM") > GIB);
    }
}
