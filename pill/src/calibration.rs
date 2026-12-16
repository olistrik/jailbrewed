//! Calibration data, and the migration away from the stock NVS data.
//!
//! The stock firmware keeps its calibration in NVS namespace `nvs`, next to its secrets: the
//! KegLand cloud identity (`aws_*`, `refresh_tok`), account data (`legacy_*`), the Wi-Fi
//! credentials (namespace `espwifimgr`) and the bonds of the stock BLE service
//! (`nimble_bond`). At each start, [`migrate`] copies the calibration to our own namespace
//! `jb_cal` (once). [`erase_stock_secrets`] then removes the secrets: only on request, because
//! a user can want them for a return to the stock firmware without a flash backup.
//!
//! `esp-idf-svc` (`EspDefaultNvsPartition::take`) and `esp32-nimble` (`BLEDevice::init`)
//! erase the whole partition when `nvs_flash_init` returns `ESP_ERR_NVS_NO_FREE_PAGES` or
//! `ESP_ERR_NVS_NEW_VERSION_FOUND`. So call [`init`] first, and start those only if it
//! succeeds.

use std::ffi::CStr;

use esp_idf_svc::sys;

const OURS: &CStr = c"jb_cal";
const STOCK: &CStr = c"nvs";

/// Stock calibration values (u32; most are floats stored as bits).
/// `cal_a1`/`cal_d1` and `cal_a2`/`cal_d2`: two calibration points (angle, SG*1000).
const STOCK_U32: [&CStr; 7] = [c"adc_cal", c"temp_offset", c"cal_a1", c"cal_d1", c"cal_a2", c"cal_d2", c"cal_state"];
const STOCK_STR: [&CStr; 1] = [c"expr"];

/// Stock secrets in namespace `nvs`. Namespaces `espwifimgr` and `nimble_bond` are erased whole.
const STOCK_SECRETS: [&CStr; 7] =
    [c"aws_cert", c"aws_key", c"aws_thing", c"shadow_thing", c"refresh_tok", c"legacy_sub", c"legacy_email"];

/// Initializes the default NVS partition without erasing it on errors.
pub fn init() -> anyhow::Result<()> {
    sys::esp!(unsafe { sys::nvs_flash_init() })?;
    Ok(())
}

struct Handle(sys::nvs_handle_t);

impl Handle {
    fn open(ns: &CStr, write: bool) -> Option<Handle> {
        let mode = if write { sys::nvs_open_mode_t_NVS_READWRITE } else { sys::nvs_open_mode_t_NVS_READONLY };
        let mut h = 0;
        (unsafe { sys::nvs_open(ns.as_ptr(), mode, &mut h) } == sys::ESP_OK).then_some(Handle(h))
    }

    fn get_u32(&self, key: &CStr) -> Option<u32> {
        let mut v = 0;
        (unsafe { sys::nvs_get_u32(self.0, key.as_ptr(), &mut v) } == sys::ESP_OK).then_some(v)
    }

    fn get_str(&self, key: &CStr) -> Option<String> {
        let mut buf = [0u8; 512];
        let mut len = buf.len();
        if unsafe { sys::nvs_get_str(self.0, key.as_ptr(), buf.as_mut_ptr().cast(), &mut len) } != sys::ESP_OK {
            return None;
        }
        CStr::from_bytes_until_nul(&buf).ok()?.to_str().ok().map(str::to_owned)
    }

    fn set_u32(&self, key: &CStr, v: u32) -> anyhow::Result<()> {
        sys::esp!(unsafe { sys::nvs_set_u32(self.0, key.as_ptr(), v) })?;
        Ok(())
    }

    fn set_str(&self, key: &CStr, v: &str) -> anyhow::Result<()> {
        let v = std::ffi::CString::new(v)?;
        sys::esp!(unsafe { sys::nvs_set_str(self.0, key.as_ptr(), v.as_ptr()) })?;
        Ok(())
    }

    fn commit(&self) -> anyhow::Result<()> {
        sys::esp!(unsafe { sys::nvs_commit(self.0) })?;
        Ok(())
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { sys::nvs_close(self.0) };
    }
}

/// Copies the stock calibration to our namespace, once. Our copy is complete when key
/// `migrated` is set: it is written last, after a read-back check.
pub fn migrate() -> anyhow::Result<()> {
    let ours = Handle::open(OURS, true).ok_or_else(|| anyhow::anyhow!("cannot open {OURS:?}"))?;
    if ours.get_u32(c"migrated").is_some() {
        return Ok(());
    }
    let Some(stock) = Handle::open(STOCK, false) else {
        log::info!("calibration: no stock data to copy");
        ours.set_u32(c"migrated", 0)?;
        return ours.commit();
    };
    let mut copied = 0;
    for key in STOCK_U32 {
        if let Some(v) = stock.get_u32(key) {
            ours.set_u32(key, v)?;
            copied += 1;
        }
    }
    for key in STOCK_STR {
        if let Some(v) = stock.get_str(key) {
            ours.set_str(key, &v)?;
            copied += 1;
        }
    }
    ours.commit()?;
    for key in STOCK_U32 {
        anyhow::ensure!(stock.get_u32(key) == ours.get_u32(key), "read-back of {key:?} differs");
    }
    for key in STOCK_STR {
        anyhow::ensure!(stock.get_str(key) == ours.get_str(key), "read-back of {key:?} differs");
    }
    ours.set_u32(c"migrated", 1)?;
    ours.commit()?;
    log::info!("calibration: copied {copied} stock values to {OURS:?}");
    Ok(())
}

/// True when our copy of the calibration is complete.
pub fn migrated() -> bool {
    Handle::open(OURS, false).and_then(|h| h.get_u32(c"migrated")).is_some()
}

/// Erases the stock secrets (see the module text). Refuses before the calibration is
/// copied, and after an earlier run: our own BLE bonds will also live in `nimble_bond`
/// (ADR 0004). Returns the number of keys and namespaces erased.
pub fn erase_stock_secrets() -> anyhow::Result<usize> {
    anyhow::ensure!(migrated(), "the calibration is not copied yet");
    let ours = Handle::open(OURS, true).ok_or_else(|| anyhow::anyhow!("cannot open {OURS:?}"))?;
    anyhow::ensure!(ours.get_u32(c"stock_erased").is_none(), "the stock secrets are already erased");
    let mut erased = 0;
    if let Some(stock) = Handle::open(STOCK, true) {
        for key in STOCK_SECRETS {
            if unsafe { sys::nvs_erase_key(stock.0, key.as_ptr()) } == sys::ESP_OK {
                erased += 1;
            }
        }
        stock.commit()?;
    }
    for ns in [c"espwifimgr", c"nimble_bond"] {
        if let Some(h) = Handle::open(ns, true) {
            sys::esp!(unsafe { sys::nvs_erase_all(h.0) })?;
            h.commit()?;
            erased += 1;
        }
    }
    ours.set_u32(c"stock_erased", 1)?;
    ours.commit()?;
    log::warn!("calibration: erased {erased} stock secret entries");
    Ok(erased)
}

/// Reads from our copy; before the migration, from the stock data.
fn source() -> Option<Handle> {
    if migrated() { Handle::open(OURS, false) } else { Handle::open(STOCK, false) }
}

/// The battery calibration (`adc_cal`), if present and accepted (see `battery`).
pub fn adc_cal() -> Option<f32> {
    let v = f32::from_bits(source()?.get_u32(c"adc_cal")?);
    crate::battery::adc_cal_valid(v).then_some(v)
}

/// The gravity formula (`expr`), if present.
pub fn gravity_expr() -> Option<String> {
    source()?.get_str(c"expr").filter(|s| !s.is_empty())
}
