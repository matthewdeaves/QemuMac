//! The Quadra's PRAM file: 256 bytes, with the startup device at offset 120.

use std::io::{Seek, SeekFrom, Write};
use std::path::Path;

pub const SIZE: u64 = 256;
const BOOT_AT: u64 = 120;

/// The startup device of a SCSI disk: the driver reference number,
/// ~(id + 32), in the low half of four bytes.
pub fn boot_bytes(scsi_id: u8) -> [u8; 4] {
    let [high, low] = (!(u16::from(scsi_id) + 32)).to_be_bytes();
    [0xff, 0xff, high, low]
}

pub fn set_boot(path: &Path, scsi_id: u8) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new().write(true).open(path)?;
    file.seek(SeekFrom::Start(BOOT_AT))?;
    file.write_all(&boot_bytes(scsi_id))
}

#[cfg(test)]
mod tests {
    #[test]
    fn boot_device_bytes() {
        assert_eq!(super::boot_bytes(6), [0xff, 0xff, 0xff, 0xd9]);
        assert_eq!(super::boot_bytes(3), [0xff, 0xff, 0xff, 0xdc]);
    }
}
