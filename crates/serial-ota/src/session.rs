//! A firmware update session that does not depend on the transport (BLE, or others later).
//!
//! `Session::begin` erases the other app slot, `write` appends data in order, `finish` checks
//! the CRC32 of the whole image, lets ESP-IDF check the image and sets the new boot slot.
//! Dropping an unfinished session aborts it. Only one update can run at a time: `begin` fails
//! while [`crate::UPDATE_ACTIVE`] is set (also by the serial update).

use std::sync::atomic::Ordering;

use esp_idf_svc::sys;

use crate::UPDATE_ACTIVE;

pub struct Session {
    handle: sys::esp_ota_handle_t,
    partition: *const sys::esp_partition_t,
    size: usize,
    written: usize,
    crc: crc32fast::Hasher,
    expected_crc: u32,
    done: bool,
}

// The handle and the partition pointer are plain values that ESP-IDF owns; the session is
// used from one thread at a time.
unsafe impl Send for Session {}

impl Session {
    /// Erases `size` bytes of the other app slot. This can take several seconds.
    pub fn begin(size: usize, expected_crc: u32) -> anyhow::Result<Self> {
        anyhow::ensure!(size > 0, "bad size {size}");
        anyhow::ensure!(
            UPDATE_ACTIVE.compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed).is_ok(),
            "another update runs"
        );
        let partition = unsafe { sys::esp_ota_get_next_update_partition(std::ptr::null()) };
        if partition.is_null() {
            UPDATE_ACTIVE.store(false, Ordering::Release);
            anyhow::bail!("no update slot");
        }
        let mut handle: sys::esp_ota_handle_t = 0;
        // esp_ota_begin rejects an image that is larger than the slot.
        if let Err(e) = sys::esp!(unsafe { sys::esp_ota_begin(partition, size, &mut handle) }) {
            UPDATE_ACTIVE.store(false, Ordering::Release);
            return Err(e.into());
        }
        Ok(Session {
            handle,
            partition,
            size,
            written: 0,
            crc: crc32fast::Hasher::new(),
            expected_crc,
            done: false,
        })
    }

    /// Bytes written so far: the offset of the next write.
    pub fn offset(&self) -> usize {
        self.written
    }

    pub fn size(&self) -> usize {
        self.size
    }

    pub fn write(&mut self, data: &[u8]) -> anyhow::Result<()> {
        anyhow::ensure!(self.written + data.len() <= self.size, "data beyond the image size");
        sys::esp!(unsafe { sys::esp_ota_write(self.handle, data.as_ptr().cast(), data.len()) })?;
        self.crc.update(data);
        self.written += data.len();
        Ok(())
    }

    /// Checks the image and makes it the boot app. The bootloader starts it as
    /// PENDING_VERIFY: it must mark itself valid, or the next reset starts this app again.
    pub fn finish(mut self) -> anyhow::Result<()> {
        anyhow::ensure!(self.written == self.size, "image incomplete: {} of {} bytes", self.written, self.size);
        let crc = std::mem::take(&mut self.crc).finalize();
        anyhow::ensure!(crc == self.expected_crc, "image CRC {crc:08x}, expected {:08x}", self.expected_crc);
        self.done = true; // esp_ota_end frees the handle, also on error
        sys::esp!(unsafe { sys::esp_ota_end(self.handle) })?;
        sys::esp!(unsafe { sys::esp_ota_set_boot_partition(self.partition) })?;
        Ok(())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if !self.done {
            unsafe { sys::esp_ota_abort(self.handle) };
        }
        UPDATE_ACTIVE.store(false, Ordering::Release);
    }
}
