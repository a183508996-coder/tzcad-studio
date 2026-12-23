use std::ffi::OsStr;
use std::io;
use std::os::windows::{
    ffi::OsStrExt,
    io::{AsRawHandle, FromRawHandle, OwnedHandle},
};
use std::path::Path;
use std::ptr;
use windows_sys::Win32::Foundation::{WAIT_FAILED, WAIT_OBJECT_0};
use windows_sys::Win32::System::{
    Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize},
    Threading::WaitForSingleObject,
};
use windows_sys::Win32::UI::{
    Shell::{SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW},
    WindowsAndMessaging::SW_SHOWNORMAL,
};

pub struct Process(Option<OwnedHandle>);
impl Process {
    pub fn exited(&self) -> io::Result<bool> {
        let Some(handle) = &self.0 else {
            return Ok(false);
        };
        match unsafe { WaitForSingleObject(handle.as_raw_handle(), 0) } {
            WAIT_OBJECT_0 => Ok(true),
            WAIT_FAILED => Err(io::Error::last_os_error()),
            _ => Ok(false),
        }
    }
}

struct Apartment(bool);
impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

fn quote(args: &[&OsStr]) -> Vec<u16> {
    let mut command = Vec::new();
    for (index, arg) in args.iter().enumerate() {
        if index > 0 {
            command.push(b' ' as u16);
        }
        let quoted = arg.is_empty() || arg.encode_wide().any(|ch| matches!(ch, 9 | 32 | 34));
        if !quoted {
            command.extend(arg.encode_wide());
            continue;
        }
        command.push(b'"' as u16);
        let mut backslashes = 0;
        for ch in arg.encode_wide() {
            if ch == b'\\' as u16 {
                backslashes += 1;
                continue;
            }
            if ch == b'"' as u16 {
                backslashes = backslashes * 2 + 1;
            }
            command.extend(std::iter::repeat_n(b'\\' as u16, backslashes));
            backslashes = 0;
            command.push(ch);
        }
        command.extend(std::iter::repeat_n(b'\\' as u16, backslashes * 2));
        command.push(b'"' as u16);
    }
    command.push(0);
    command
}

pub fn launch(exe: &Path, directory: &Path, args: &[&OsStr]) -> io::Result<Process> {
    let wide = |value: &Path| {
        value
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>()
    };
    let file = wide(exe);
    let directory = wide(directory);
    let parameters = quote(args);
    let _apartment = Apartment(unsafe {
        CoInitializeEx(
            ptr::null(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
        ) >= 0
    });
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_NOCLOSEPROCESS,
        lpFile: file.as_ptr(),
        lpDirectory: directory.as_ptr(),
        lpParameters: parameters.as_ptr(),
        nShow: SW_SHOWNORMAL,
        ..Default::default()
    };
    // Use the normal executable launch so Windows can present its own elevation prompt if required.
    if unsafe { ShellExecuteExW(&mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let handle =
        (!info.hProcess.is_null()).then(|| unsafe { OwnedHandle::from_raw_handle(info.hProcess) });
    Ok(Process(handle))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn arguments_keep_non_ascii_quotes_and_directory_backslashes() {
        let args = [
            OsStr::new(r"D:\测试 目录\"),
            OsStr::new(r#"TArch"30"#),
            OsStr::new(""),
        ];
        let encoded = quote(&args);
        assert_eq!(encoded.last(), Some(&0));
        assert_eq!(
            String::from_utf16(&encoded[..encoded.len() - 1]).unwrap(),
            r#""D:\测试 目录\\" "TArch\"30" """#
        );
    }
}
