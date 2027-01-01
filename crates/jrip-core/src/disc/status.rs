//! Platform checks for disc presence, and an eject fallback.

use super::DriveStatus;

#[cfg(target_os = "linux")]
pub fn query(drive: &str) -> DriveStatus {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;

    const CDROM_DRIVE_STATUS: u32 = 0x5326;
    const CDSL_CURRENT: libc::c_int = libc::c_int::MAX;

    let Ok(file) = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(drive)
    else {
        return DriveStatus::Unknown;
    };
    // SAFETY: CDROM_DRIVE_STATUS takes an integer argument and touches no memory.
    match unsafe { libc::ioctl(file.as_raw_fd(), CDROM_DRIVE_STATUS as _, CDSL_CURRENT) } {
        1 => DriveStatus::NoDisc,
        2 => DriveStatus::TrayOpen,
        3 => DriveStatus::NotReady,
        4 => DriveStatus::Ready,
        _ => DriveStatus::Unknown,
    }
}

#[cfg(target_os = "windows")]
mod win {
    use std::ffi::c_void;

    pub const GENERIC_READ: u32 = 0x8000_0000;
    pub const FILE_SHARE_READ: u32 = 1;
    pub const FILE_SHARE_WRITE: u32 = 2;
    pub const OPEN_EXISTING: u32 = 3;
    pub const IOCTL_STORAGE_CHECK_VERIFY2: u32 = 0x002D_0800;
    pub const INVALID_HANDLE_VALUE: isize = -1;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn CreateFileW(
            name: *const u16,
            access: u32,
            share: u32,
            security: *const c_void,
            disposition: u32,
            flags: u32,
            template: isize,
        ) -> isize;
        pub fn DeviceIoControl(
            device: isize,
            code: u32,
            input: *const c_void,
            input_size: u32,
            output: *mut c_void,
            output_size: u32,
            returned: *mut u32,
            overlapped: *mut c_void,
        ) -> i32;
        pub fn CloseHandle(handle: isize) -> i32;
    }
}

#[cfg(target_os = "windows")]
pub fn query(drive: &str) -> DriveStatus {
    use win::*;

    let letter = drive.trim_start_matches(r"\\.\").trim_end_matches('\\');
    let path: Vec<u16> = format!(r"\\.\{letter}")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `path` is NUL terminated; the handle is closed below.
    unsafe {
        let handle = CreateFileW(
            path.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            0,
        );
        if handle == INVALID_HANDLE_VALUE {
            return DriveStatus::Unknown;
        }
        let mut returned = 0;
        let ok = DeviceIoControl(
            handle,
            IOCTL_STORAGE_CHECK_VERIFY2,
            std::ptr::null(),
            0,
            std::ptr::null_mut(),
            0,
            &mut returned,
            std::ptr::null_mut(),
        );
        CloseHandle(handle);
        if ok != 0 {
            DriveStatus::Ready
        } else {
            DriveStatus::NoDisc
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
pub fn query(_drive: &str) -> DriveStatus {
    DriveStatus::Unknown
}

pub fn eject_fallback(drive: &str) -> Result<(), String> {
    let (program, args): (&str, Vec<&str>) = if cfg!(target_os = "macos") {
        ("diskutil", vec!["eject", drive])
    } else if cfg!(target_os = "linux") {
        ("eject", vec![drive])
    } else {
        return Err("the drive refused to eject".into());
    };
    let status = std::process::Command::new(program)
        .args(args)
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{program} exited with {status}"))
    }
}
