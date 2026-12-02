//! OLE drag and drop for files (`CF_HDROP`): receive drops from Explorer or other Finder windows,
//! and drag files out of a Finder window into Explorer or the Desktop.

use std::{
    cell::Cell,
    ffi::OsString,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::PathBuf,
    rc::Rc,
};

use windows::{
    Win32::{
        Foundation::{DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, DV_E_FORMATETC, E_NOTIMPL, E_UNEXPECTED, HWND, POINT, POINTL, S_FALSE, S_OK},
        Graphics::Gdi::ScreenToClient,
        System::{
            Com::{DVASPECT_CONTENT, FORMATETC, IAdviseSink, IDataObject, IDataObject_Impl, IEnumFORMATETC, IEnumSTATDATA, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL},
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
            Ole::{CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE, DROPEFFECT_NONE, DoDragDrop, IDropSource, IDropSource_Impl, IDropTarget, IDropTarget_Impl, RegisterDragDrop, ReleaseStgMedium, RevokeDragDrop},
            SystemServices::{MK_CONTROL, MK_LBUTTON, MODIFIERKEYS_FLAGS},
        },
        UI::Shell::{DROPFILES, DragQueryFileW, HDROP, SHCreateStdEnumFmtEtc},
    },
    core::{BOOL, Error, HRESULT, Ref, Result, implement},
};

#[derive(Clone, Debug)]
pub enum DropEvent {
    Enter { x: i32, y: i32, copy: bool },
    Over { x: i32, y: i32, copy: bool },
    Leave,
    Drop { paths: Vec<PathBuf>, x: i32, y: i32, copy: bool },
}

pub fn register(hwnd: HWND, handler: impl Fn(DropEvent) + 'static) -> Result<()> {
    let target: IDropTarget = DropTarget {
        hwnd: hwnd.0 as isize,
        has_files: Cell::new(false),
        handler: Rc::new(handler),
    }
    .into();
    unsafe { RegisterDragDrop(hwnd, &target) }
}

pub fn unregister(hwnd: HWND) {
    unsafe {
        let _ = RevokeDragDrop(hwnd);
    }
}

pub fn start_file_drag(paths: &[PathBuf]) {
    let Some(hdrop_bytes) = encode_drop(paths) else { return };
    let data: IDataObject = FileDataObject { bytes: hdrop_bytes }.into();
    let source: IDropSource = FileDropSource.into();
    let mut effect = DROPEFFECT_NONE;
    unsafe {
        let _ = DoDragDrop(&data, &source, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK, &mut effect);
    }
}

#[implement(IDropTarget)]
struct DropTarget {
    hwnd: isize,
    has_files: Cell<bool>,
    handler: Rc<dyn Fn(DropEvent)>,
}

impl DropTarget {
    fn client(&self, pt: &POINTL) -> (i32, i32) {
        let mut p = POINT { x: pt.x, y: pt.y };
        unsafe {
            let _ = ScreenToClient(HWND(self.hwnd as *mut _), &mut p);
        }
        (p.x, p.y)
    }
}

fn hdrop_format() -> FORMATETC {
    FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    }
}

/// What a drop would do, within what the source allows: a move, or a copy when Ctrl is held or the source does
/// not let its files be moved. `None` when neither is allowed.
fn effect_for(has_files: bool, keys: MODIFIERKEYS_FLAGS, allowed: DROPEFFECT) -> (DROPEFFECT, bool) {
    let can_copy = allowed.0 & DROPEFFECT_COPY.0 != 0;
    let can_move = allowed.0 & DROPEFFECT_MOVE.0 != 0;
    let copy = (keys.0 & MK_CONTROL.0) != 0 || !can_move;
    match (has_files, copy) {
        (true, true) if can_copy => (DROPEFFECT_COPY, true),
        (true, false) => (DROPEFFECT_MOVE, false),
        _ => (DROPEFFECT_NONE, false),
    }
}

/// What the source is told once its files were taken. The app moves them itself, so a move reports "nothing":
/// "moved" would invite the source to delete originals that are still being moved.
fn reported(effect: DROPEFFECT) -> DROPEFFECT {
    if effect == DROPEFFECT_MOVE { DROPEFFECT_NONE } else { effect }
}

/// Read the effects the source allows (in) and answer with the one chosen (out).
///
/// # Safety
/// `effect` is null or the pointer OLE passed to a drop target method.
unsafe fn answer(effect: *mut DROPEFFECT, has_files: bool, keys: MODIFIERKEYS_FLAGS) -> (DROPEFFECT, bool) {
    let Some(effect) = (unsafe { effect.as_mut() }) else { return (DROPEFFECT_NONE, false) };
    let (chosen, copy) = effect_for(has_files, keys, *effect);
    *effect = chosen;
    (chosen, copy)
}

fn obj_has_files(obj: &Ref<'_, IDataObject>) -> bool {
    let Ok(obj) = obj.ok() else { return false };
    let fmt = hdrop_format();
    unsafe { obj.QueryGetData(&fmt).is_ok() }
}

fn read_drop_paths(obj: &Ref<'_, IDataObject>) -> Vec<PathBuf> {
    let Ok(obj) = obj.ok() else { return Vec::new() };
    let fmt = hdrop_format();
    let Ok(mut medium) = (unsafe { obj.GetData(&fmt) }) else {
        return Vec::new();
    };
    let hdrop = HDROP(unsafe { medium.u.hGlobal.0 });
    let count = unsafe { DragQueryFileW(hdrop, u32::MAX, None) };
    let mut paths = Vec::with_capacity(count as usize);
    for index in 0..count {
        let needed = unsafe { DragQueryFileW(hdrop, index, None) };
        if needed > 0 {
            let mut buf = vec![0u16; needed as usize + 1];
            let written = unsafe { DragQueryFileW(hdrop, index, Some(&mut buf)) };
            if written > 0 {
                paths.push(PathBuf::from(OsString::from_wide(&buf[..written as usize])));
            }
        }
    }
    unsafe { ReleaseStgMedium(&mut medium) };
    paths
}

impl IDropTarget_Impl for DropTarget_Impl {
    fn DragEnter(&self, pdataobj: Ref<'_, IDataObject>, grfkeystate: MODIFIERKEYS_FLAGS, pt: &POINTL, pdweffect: *mut DROPEFFECT) -> Result<()> {
        let has = obj_has_files(&pdataobj);
        self.has_files.set(has);
        let (_, copy) = unsafe { answer(pdweffect, has, grfkeystate) };
        if has {
            let (x, y) = self.client(pt);
            (self.handler)(DropEvent::Enter { x, y, copy });
        }
        Ok(())
    }

    fn DragOver(&self, grfkeystate: MODIFIERKEYS_FLAGS, pt: &POINTL, pdweffect: *mut DROPEFFECT) -> Result<()> {
        let has = self.has_files.get();
        let (_, copy) = unsafe { answer(pdweffect, has, grfkeystate) };
        if has {
            let (x, y) = self.client(pt);
            (self.handler)(DropEvent::Over { x, y, copy });
        }
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        if self.has_files.replace(false) {
            (self.handler)(DropEvent::Leave);
        }
        Ok(())
    }

    fn Drop(&self, pdataobj: Ref<'_, IDataObject>, grfkeystate: MODIFIERKEYS_FLAGS, pt: &POINTL, pdweffect: *mut DROPEFFECT) -> Result<()> {
        let has = self.has_files.replace(false) || obj_has_files(&pdataobj);
        let (chosen, copy) = unsafe { answer(pdweffect, has, grfkeystate) };
        if let Some(effect) = unsafe { pdweffect.as_mut() } {
            *effect = reported(chosen);
        }
        if has {
            let paths = if chosen == DROPEFFECT_NONE { Vec::new() } else { read_drop_paths(&pdataobj) };
            let (x, y) = self.client(pt);
            if !paths.is_empty() {
                (self.handler)(DropEvent::Drop { paths, x, y, copy });
            } else {
                (self.handler)(DropEvent::Leave);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drop_stays_within_what_the_source_allows_and_never_asks_it_to_delete() {
        let none = MODIFIERKEYS_FLAGS(0);
        let both = DROPEFFECT(DROPEFFECT_COPY.0 | DROPEFFECT_MOVE.0);
        assert_eq!(effect_for(true, none, both), (DROPEFFECT_MOVE, false));
        assert_eq!(effect_for(true, MK_CONTROL, both), (DROPEFFECT_COPY, true));
        assert_eq!(effect_for(true, none, DROPEFFECT_COPY), (DROPEFFECT_COPY, true), "a copy-only source is never moved from");
        assert_eq!(effect_for(true, none, DROPEFFECT_LINK), (DROPEFFECT_NONE, false));
        assert_eq!(effect_for(true, MK_CONTROL, DROPEFFECT_MOVE), (DROPEFFECT_NONE, false));
        assert_eq!(effect_for(false, none, both), (DROPEFFECT_NONE, false));
        assert_eq!(reported(DROPEFFECT_MOVE), DROPEFFECT_NONE);
        assert_eq!(reported(DROPEFFECT_COPY), DROPEFFECT_COPY);
    }
}

#[implement(IDropSource)]
struct FileDropSource;

impl IDropSource_Impl for FileDropSource_Impl {
    fn QueryContinueDrag(&self, fescapepressed: BOOL, grfkeystate: MODIFIERKEYS_FLAGS) -> HRESULT {
        if fescapepressed.as_bool() {
            DRAGDROP_S_CANCEL
        } else if (grfkeystate.0 & MK_LBUTTON.0) == 0 {
            DRAGDROP_S_DROP
        } else {
            S_OK
        }
    }

    fn GiveFeedback(&self, _dweffect: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

#[implement(IDataObject)]
struct FileDataObject {
    bytes: Vec<u8>,
}

impl IDataObject_Impl for FileDataObject_Impl {
    fn GetData(&self, pformatetcin: *const FORMATETC) -> Result<STGMEDIUM> {
        let req = unsafe { pformatetcin.as_ref() }.ok_or_else(|| Error::from(E_UNEXPECTED))?;
        if req.cfFormat != CF_HDROP.0 || (req.tymed & TYMED_HGLOBAL.0 as u32) == 0 {
            return Err(Error::from(DV_E_FORMATETC));
        }
        let hglobal = unsafe { GlobalAlloc(GMEM_MOVEABLE, self.bytes.len()) }?;
        let locked = unsafe { GlobalLock(hglobal) };
        if locked.is_null() {
            return Err(Error::from(E_UNEXPECTED));
        }
        unsafe {
            std::ptr::copy_nonoverlapping(self.bytes.as_ptr(), locked.cast(), self.bytes.len());
            let _ = GlobalUnlock(hglobal);
        }
        Ok(STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: hglobal },
            pUnkForRelease: std::mem::ManuallyDrop::new(None),
        })
    }

    fn GetDataHere(&self, _pformatetc: *const FORMATETC, _pmedium: *mut STGMEDIUM) -> Result<()> {
        Err(Error::from(E_NOTIMPL))
    }

    fn QueryGetData(&self, pformatetc: *const FORMATETC) -> HRESULT {
        let Some(req) = (unsafe { pformatetc.as_ref() }) else { return E_UNEXPECTED };
        if req.cfFormat == CF_HDROP.0 && (req.tymed & TYMED_HGLOBAL.0 as u32) != 0 {
            S_OK
        } else {
            DV_E_FORMATETC
        }
    }

    fn GetCanonicalFormatEtc(&self, _pformatectin: *const FORMATETC, pformatetcout: *mut FORMATETC) -> HRESULT {
        if let Some(out) = unsafe { pformatetcout.as_mut() } {
            out.ptd = std::ptr::null_mut();
        }
        S_FALSE
    }

    fn SetData(&self, _pformatetc: *const FORMATETC, _pmedium: *const STGMEDIUM, _frelease: BOOL) -> Result<()> {
        Err(Error::from(E_NOTIMPL))
    }

    fn EnumFormatEtc(&self, dwdirection: u32) -> Result<IEnumFORMATETC> {
        if dwdirection != 1 {
            return Err(Error::from(E_NOTIMPL));
        }
        let fmt = [hdrop_format()];
        unsafe { SHCreateStdEnumFmtEtc(&fmt) }
    }

    fn DAdvise(&self, _pformatetc: *const FORMATETC, _advf: u32, _padvsink: Ref<'_, IAdviseSink>) -> Result<u32> {
        Err(Error::from(E_NOTIMPL))
    }

    fn DUnadvise(&self, _dwconnection: u32) -> Result<()> {
        Err(Error::from(E_NOTIMPL))
    }

    fn EnumDAdvise(&self) -> Result<IEnumSTATDATA> {
        Err(Error::from(E_NOTIMPL))
    }
}

fn encode_drop(paths: &[PathBuf]) -> Option<Vec<u8>> {
    if paths.is_empty() {
        return None;
    }
    let header_len = std::mem::size_of::<DROPFILES>();
    let mut wide: Vec<u16> = Vec::new();
    for path in paths {
        wide.extend(path.as_os_str().encode_wide());
        wide.push(0);
    }
    wide.push(0);
    let mut bytes = vec![0u8; header_len + wide.len() * 2];
    let header = DROPFILES {
        pFiles: header_len as u32,
        pt: POINT { x: 0, y: 0 },
        fNC: BOOL(0),
        fWide: BOOL(1),
    };
    unsafe {
        std::ptr::copy_nonoverlapping((&raw const header).cast::<u8>(), bytes.as_mut_ptr(), header_len);
        std::ptr::copy_nonoverlapping(wide.as_ptr().cast::<u8>(), bytes.as_mut_ptr().add(header_len), wide.len() * 2);
    }
    Some(bytes)
}
