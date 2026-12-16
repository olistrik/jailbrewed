//! Read-only access to the NVS data of the stock firmware.
//!
//! The NVS partition also holds the stock Wi-Fi credentials, certificates and the battery
//! calibration. This firmware never erases it: `esp-idf-svc` (`EspDefaultNvsPartition::take`)
//! and `esp32-nimble` (`BLEDevice::init`) erase the whole partition when `nvs_flash_init`
//! returns `ESP_ERR_NVS_NO_FREE_PAGES` or `ESP_ERR_NVS_NEW_VERSION_FOUND`. So call [`init`]
//! first, and start those only if it succeeds.

use esp_idf_svc::sys;

/// Initializes the default NVS partition without erasing it on errors.
pub fn init() -> anyhow::Result<()> {
    sys::esp!(unsafe { sys::nvs_flash_init() })?;
    Ok(())
}

/// The stock battery calibration (`adc_cal`, a float stored as u32 in namespace `nvs`), if it
/// is present and the stock firmware also accepts it.
pub fn adc_cal() -> Option<f32> {
    let mut handle: sys::nvs_handle_t = 0;
    let mut bits = 0u32;
    unsafe {
        if sys::nvs_open(c"nvs".as_ptr(), sys::nvs_open_mode_t_NVS_READONLY, &mut handle) != sys::ESP_OK {
            return None;
        }
        let r = sys::nvs_get_u32(handle, c"adc_cal".as_ptr(), &mut bits);
        sys::nvs_close(handle);
        if r != sys::ESP_OK {
            return None;
        }
    }
    let v = f32::from_bits(bits);
    crate::battery::adc_cal_valid(v).then_some(v)
}

/// The stock gravity formula (`expr`, a string in namespace `nvs`), if present.
pub fn gravity_expr() -> Option<String> {
    let mut handle: sys::nvs_handle_t = 0;
    let mut buf = [0u8; 512];
    let mut len = buf.len();
    unsafe {
        if sys::nvs_open(c"nvs".as_ptr(), sys::nvs_open_mode_t_NVS_READONLY, &mut handle) != sys::ESP_OK {
            return None;
        }
        let r = sys::nvs_get_str(handle, c"expr".as_ptr(), buf.as_mut_ptr().cast(), &mut len);
        sys::nvs_close(handle);
        if r != sys::ESP_OK || len == 0 {
            return None;
        }
    }
    std::ffi::CStr::from_bytes_until_nul(&buf).ok()?.to_str().ok().map(str::to_owned)
}
