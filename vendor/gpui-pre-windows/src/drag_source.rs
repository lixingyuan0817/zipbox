//! Outbound file drags for the Windows platform.
//!
//! macOS hands a drag to AppKit once the pointer leaves the window; the Windows
//! backend had no equivalent, so `start_external_drag` was never reached and a
//! drag could not leave the app. This module runs an OLE drag session with a
//! CF_HDROP data object built from the already-staged files.

use std::{
    cell::Cell,
    mem::{ManuallyDrop, size_of},
    os::windows::ffi::OsStrExt,
    path::PathBuf,
};

use windows::{
    Win32::{
        Foundation::*,
        System::{
            Com::*,
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
            Ole::*,
            SystemServices::MODIFIERKEYS_FLAGS,
        },
        UI::{Input::KeyboardAndMouse::*, Shell::*},
    },
    core::*,
};

/// Runs a blocking OLE drag session for `paths`. Returns whether the session
/// ran to completion (dropped or cancelled); `false` lets GPUI keep its own
/// in-window drag alive.
pub(crate) fn start_file_drag(paths: Vec<PathBuf>) -> bool {
    if paths.is_empty() {
        return false;
    }
    // OLE owns mouse capture for the duration of the drag.
    unsafe {
        let _ = ReleaseCapture();
    }
    let data_object: IDataObject = FileDragSource {
        paths: paths.clone(),
    }
    .into();
    let drop_source: IDropSource = FileDragSource { paths }.into();
    let mut effect = DROPEFFECT_NONE;
    let result = unsafe {
        DoDragDrop(
            &data_object,
            &drop_source,
            DROPEFFECT_COPY,
            &mut effect,
        )
    };
    if result.is_err() {
        log::warn!("file drag was rejected by OLE: {result:?}");
        return false;
    }
    true
}

fn supports_hdrop(format: &FORMATETC) -> bool {
    format.cfFormat == CF_HDROP.0 && (format.tymed & TYMED_HGLOBAL.0 as u32) != 0
}

fn hdrop_medium(paths: &[PathBuf]) -> Result<STGMEDIUM> {
    let mut utf16: Vec<u16> = Vec::new();
    for path in paths {
        utf16.extend(path.as_os_str().encode_wide());
        utf16.push(0);
    }
    utf16.push(0);

    let header_size = size_of::<DROPFILES>();
    let total = header_size + utf16.len() * 2;
    unsafe {
        let hglobal = match GlobalAlloc(GMEM_MOVEABLE, total) {
            Ok(hglobal) => hglobal,
            Err(_) => return Err(E_OUTOFMEMORY.into()),
        };
        let pointer = GlobalLock(hglobal);
        if pointer.is_null() {
            let _ = GlobalFree(Some(hglobal));
            return Err(E_OUTOFMEMORY.into());
        }
        let header = DROPFILES {
            pFiles: header_size as u32,
            pt: POINT::default(),
            fNC: BOOL(0),
            fWide: BOOL(1),
        };
        std::ptr::copy_nonoverlapping(
            &header as *const DROPFILES as *const u8,
            pointer as *mut u8,
            header_size,
        );
        std::ptr::copy_nonoverlapping(
            utf16.as_ptr() as *const u8,
            (pointer as *mut u8).add(header_size),
            utf16.len() * 2,
        );
        let _ = GlobalUnlock(hglobal);
        Ok(STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: hglobal },
            pUnkForRelease: ManuallyDrop::new(None),
        })
    }
}

#[implement(IDataObject, IDropSource)]
struct FileDragSource {
    paths: Vec<PathBuf>,
}

#[allow(non_snake_case)]
impl IDataObject_Impl for FileDragSource_Impl {
    fn GetData(&self, pformatetcin: *const FORMATETC) -> Result<STGMEDIUM> {
        let format = unsafe { &*pformatetcin };
        if !supports_hdrop(format) {
            return Err(DV_E_FORMATETC.into());
        }
        hdrop_medium(&self.paths)
    }

    fn GetDataHere(&self, _pformatetc: *const FORMATETC, _pmedium: *mut STGMEDIUM) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn QueryGetData(&self, pformatetc: *const FORMATETC) -> HRESULT {
        let format = unsafe { &*pformatetc };
        if supports_hdrop(format) {
            S_OK
        } else {
            DV_E_FORMATETC
        }
    }

    fn GetCanonicalFormatEtc(
        &self,
        _pformatetcin: *const FORMATETC,
        _pformatetcout: *mut FORMATETC,
    ) -> HRESULT {
        E_NOTIMPL
    }

    fn SetData(
        &self,
        _pformatetc: *const FORMATETC,
        _pmedium: *const STGMEDIUM,
        _frelease: BOOL,
    ) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn EnumFormatEtc(&self, dwdirection: u32) -> Result<IEnumFORMATETC> {
        if dwdirection != DATADIR_GET.0 as u32 {
            return Err(E_NOTIMPL.into());
        }
        let format = FORMATETC {
            cfFormat: CF_HDROP.0,
            ptd: std::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
        };
        Ok(FormatEtcEnumerator {
            formats: vec![format],
            index: Cell::new(0),
        }
        .into())
    }

    fn DAdvise(
        &self,
        _pformatetc: *const FORMATETC,
        _advf: u32,
        _padvsink: Ref<IAdviseSink>,
    ) -> Result<u32> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }

    fn DUnadvise(&self, _dwconnection: u32) -> Result<()> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }

    fn EnumDAdvise(&self) -> Result<IEnumSTATDATA> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
}

#[allow(non_snake_case)]
impl IDropSource_Impl for FileDragSource_Impl {
    fn QueryContinueDrag(&self, fescapepressed: BOOL, _grfkeystate: MODIFIERKEYS_FLAGS) -> HRESULT {
        if fescapepressed.as_bool() {
            DRAGDROP_S_CANCEL
        } else if (unsafe { GetKeyState(VK_LBUTTON.0 as i32) } as u16 & 0x8000) != 0 {
            S_OK
        } else {
            DRAGDROP_S_DROP
        }
    }

    fn GiveFeedback(&self, _dweffect: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

#[implement(IEnumFORMATETC)]
struct FormatEtcEnumerator {
    formats: Vec<FORMATETC>,
    index: Cell<usize>,
}

#[allow(non_snake_case)]
impl IEnumFORMATETC_Impl for FormatEtcEnumerator_Impl {
    fn Next(&self, celt: u32, rgelt: *mut FORMATETC, pceltfetched: *mut u32) -> HRESULT {
        let mut fetched = 0u32;
        unsafe {
            while fetched < celt && self.index.get() < self.formats.len() {
                rgelt
                    .add(fetched as usize)
                    .write(self.formats[self.index.get()].clone());
                self.index.set(self.index.get() + 1);
                fetched += 1;
            }
            if !pceltfetched.is_null() {
                *pceltfetched = fetched;
            }
        }
        if fetched == celt { S_OK } else { S_FALSE }
    }

    fn Skip(&self, celt: u32) -> Result<()> {
        let index = self.index.get() + celt as usize;
        if index > self.formats.len() {
            self.index.set(self.formats.len());
            return Err(S_FALSE.into());
        }
        self.index.set(index);
        Ok(())
    }

    fn Reset(&self) -> Result<()> {
        self.index.set(0);
        Ok(())
    }

    fn Clone(&self) -> Result<IEnumFORMATETC> {
        Ok(FormatEtcEnumerator {
            formats: self.formats.clone(),
            index: Cell::new(self.index.get()),
        }
        .into())
    }
}