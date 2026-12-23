use std::ffi::{OsString, c_void};
use std::fs;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;

use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    GetModuleFileNameW, GetModuleHandleExW,
};
use windows::core::PCWSTR;

use crate::{Error, Result};

const LONGEST_PATH: usize = 32_768;
const HEADERS: usize = 4096;
const EXECUTABLE: u32 = 0x2000_0000;

pub struct Image {
    base: usize,
    file: Vec<u8>,
    header: Header,
}

#[derive(Debug, PartialEq, Eq)]
struct Header {
    built_at: u32,
    preferred_base: u64,
    size: u32,
    checksum: u32,
    sections: Vec<Section>,
}

#[derive(Debug, PartialEq, Eq)]
struct Section {
    address: u32,
    stored: u32,
    offset: u32,
    flags: u32,
}

impl Image {
    pub fn around(address: *const c_void) -> Result<Self> {
        let flags =
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
        let mut module = HMODULE::default();
        // SAFETY: any address may be passed, and the pointer refers to a live local.
        unsafe { GetModuleHandleExW(flags, PCWSTR(address.cast()), &mut module) }
            .map_err(|_| Error::NotInFile)?;
        let file = fs::read(path_of(module)?).map_err(|_| Error::NotInFile)?;
        let header = Header::read(&file).ok_or(Error::NotInFile)?;
        let base = module.0 as usize;
        // SAFETY: the headers of a loaded module are its first page, which stays readable.
        let loaded = unsafe { std::slice::from_raw_parts(module.0 as *const u8, HEADERS) };
        let loaded = Header::read(loaded).ok_or(Error::OtherFile)?;
        let is_same = (loaded.built_at, loaded.size, loaded.checksum, &loaded.sections)
            == (header.built_at, header.size, header.checksum, &header.sections);
        if is_same { Ok(Self { base, file, header }) } else { Err(Error::OtherFile) }
    }

    pub fn function_at(&self, place: *const c_void) -> Result<*mut c_void> {
        let bytes = self.stored(place as usize, size_of::<u64>()).ok_or(Error::NotInFile)?;
        let stored = u64::from_le_bytes(bytes.try_into().map_err(|_| Error::NotInFile)?);
        let offset = stored.checked_sub(self.header.preferred_base).ok_or(Error::NotInFile)?;
        let offset = u32::try_from(offset).map_err(|_| Error::NotInFile)?;
        match self.header.section_of(offset) {
            Some(section) if section.flags & EXECUTABLE != 0 => {
                Ok((self.base + offset as usize) as *mut c_void)
            }
            _ => Err(Error::NotInFile),
        }
    }

    pub fn stored(&self, address: usize, length: usize) -> Option<&[u8]> {
        let offset = u32::try_from(address.checked_sub(self.base)?).ok()?;
        let section = self.header.section_of(offset)?;
        let within = (offset - section.address) as usize;
        let end = within.checked_add(length)?;
        if end > section.stored as usize {
            return None;
        }
        let start = section.offset as usize;
        self.file.get(start + within..start + end)
    }
}

impl Header {
    fn read(file: &[u8]) -> Option<Self> {
        let short = |at: usize| Some(u16::from_le_bytes(file.get(at..at + 2)?.try_into().ok()?));
        let long = |at: usize| Some(u32::from_le_bytes(file.get(at..at + 4)?.try_into().ok()?));
        let start = long(0x3C)? as usize;
        if file.get(start..start + 4)? != b"PE\0\0" || short(start + 24)? != 0x20B {
            return None;
        }
        let optional = start + 24;
        let table = optional + usize::from(short(start + 20)?);
        let sections = (0..usize::from(short(start + 6)?))
            .map(|number| {
                let at = table + 40 * number;
                Some(Section {
                    address: long(at + 12)?,
                    stored: long(at + 16)?.min(long(at + 8)?),
                    offset: long(at + 20)?,
                    flags: long(at + 36)?,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            built_at: long(start + 8)?,
            preferred_base: u64::from(long(optional + 24)?) | u64::from(long(optional + 28)?) << 32,
            size: long(optional + 56)?,
            checksum: long(optional + 64)?,
            sections,
        })
    }

    fn section_of(&self, offset: u32) -> Option<&Section> {
        self.sections.iter().find(|section| {
            offset.checked_sub(section.address).is_some_and(|within| within < section.stored)
        })
    }
}

fn path_of(module: HMODULE) -> Result<PathBuf> {
    let mut path = vec![0; LONGEST_PATH];
    // SAFETY: the module is loaded, and the buffer is live for the call.
    let length = unsafe { GetModuleFileNameW(Some(module), &mut path) } as usize;
    if length == 0 || length == path.len() {
        return Err(Error::NotInFile);
    }
    Ok(OsString::from_wide(&path[..length]).into())
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows::core::{s, w};

    use super::*;

    #[test]
    fn the_file_holds_the_code_of_a_loaded_function() {
        // SAFETY: both names are live strings, and the function's first bytes are readable.
        let (address, loaded) = unsafe {
            let module = LoadLibraryW(w!("dxgi.dll")).unwrap();
            let function = GetProcAddress(module, s!("CreateDXGIFactory1")).unwrap();
            (function as usize, std::slice::from_raw_parts(function as *const u8, 16))
        };
        let image = Image::around(address as *const c_void).unwrap();
        assert_eq!(image.stored(address, 16), Some(loaded));
        assert_eq!(image.stored(address, usize::MAX), None);
    }

    #[test]
    fn memory_that_belongs_to_no_file_is_refused() {
        let own = Box::new(0_u64);
        let error = Image::around((&raw const *own).cast()).err();
        assert_eq!(error, Some(Error::NotInFile));
    }
}
