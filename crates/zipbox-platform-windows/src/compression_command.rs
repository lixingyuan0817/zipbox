use std::cell::RefCell;
use std::ffi::{OsString, c_void};
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CLASS_E_NOAGGREGATION, E_FAIL, E_INVALIDARG, POINT};
use windows::Win32::System::Com::{
    CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, CoInitializeEx, CoRegisterClassObject,
    CoRevokeClassObject, CoTaskMemFree, CoUninitialize, IClassFactory, IClassFactory_Impl,
    REGCLS_SINGLEUSE,
};
use windows::Win32::UI::Shell::{
    IExecuteCommand, IExecuteCommand_Impl, IObjectWithSelection, IObjectWithSelection_Impl,
    IShellItemArray, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MSG, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, QS_ALLINPUT, WM_QUIT,
};
use windows::core::{BOOL, GUID, IUnknown, Interface, PCWSTR, Ref, Result, implement};

use zipbox_platform::ShellMenuAction;

#[derive(Clone, Copy)]
pub(super) struct Server {
    pub action: ShellMenuAction,
    pub clsid: GUID,
    pub flag: &'static str,
}

impl Server {
    const ALL: [Self; 3] = [
        Self {
            action: ShellMenuAction::CompressZip,
            clsid: GUID::from_u128(0x1d3f49c4_b44c_4628_a020_059080c30b41),
            flag: "--zipbox-compression-command-zip",
        },
        Self {
            action: ShellMenuAction::Compress7z,
            clsid: GUID::from_u128(0xee034623_067a_42cb_b419_5219b47d2c46),
            flag: "--zipbox-compression-command-7z",
        },
        // Existing Explorer registrations launch this class and server flag.
        Self {
            action: ShellMenuAction::Compress,
            clsid: GUID::from_u128(0x1eebda5f_9b50_4b79_a34e_eac8aa6a7a39),
            flag: "--zipbox-compression-command",
        },
    ];

    pub fn for_action(action: ShellMenuAction) -> Option<Self> {
        Self::ALL.into_iter().find(|server| server.action == action)
    }

    pub fn for_flag(flag: &std::ffi::OsStr) -> Option<Self> {
        Self::ALL.into_iter().find(|server| flag == server.flag)
    }

    pub fn clsid_string(self) -> String {
        format!("{{{:?}}}", self.clsid)
    }

    pub fn registry_key(self) -> String {
        format!(r"Software\Classes\CLSID\{}", self.clsid_string())
    }
}

#[implement(IExecuteCommand, IObjectWithSelection)]
struct CompressionCommand {
    selection: RefCell<Option<IShellItemArray>>,
    paths: Rc<RefCell<Vec<PathBuf>>>,
}

impl IObjectWithSelection_Impl for CompressionCommand_Impl {
    fn SetSelection(&self, selection: Ref<'_, IShellItemArray>) -> Result<()> {
        *self.selection.borrow_mut() = Some(selection.as_ref().ok_or(E_INVALIDARG)?.clone());
        Ok(())
    }

    fn GetSelection(&self, iid: *const GUID, output: *mut *mut c_void) -> Result<()> {
        let selection = self.selection.borrow();
        unsafe { selection.as_ref().ok_or(E_FAIL)?.query(iid, output).ok() }
    }
}

impl IExecuteCommand_Impl for CompressionCommand_Impl {
    fn SetKeyState(&self, _: u32) -> Result<()> {
        Ok(())
    }

    fn SetParameters(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }

    fn SetPosition(&self, _: &POINT) -> Result<()> {
        Ok(())
    }

    fn SetShowWindow(&self, _: i32) -> Result<()> {
        Ok(())
    }

    fn SetNoShowUI(&self, _: BOOL) -> Result<()> {
        Ok(())
    }

    fn SetDirectory(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }

    fn Execute(&self) -> Result<()> {
        let selection = self.selection.borrow();
        let selection = selection.as_ref().ok_or(E_FAIL)?;
        let count = unsafe { selection.GetCount()? };
        if count == 0 {
            return Err(E_INVALIDARG.into());
        }
        let mut paths = Vec::with_capacity(count as usize);
        for index in 0..count {
            let item = unsafe { selection.GetItemAt(index)? };
            let name = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH)? };
            let path = OsString::from_wide(unsafe { name.as_wide() });
            unsafe { CoTaskMemFree(Some(name.0.cast())) };
            paths.push(path.into());
        }
        *self.paths.borrow_mut() = paths;
        Ok(())
    }
}

#[implement(IClassFactory)]
struct Factory(Rc<RefCell<Vec<PathBuf>>>);

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<'_, IUnknown>,
        iid: *const GUID,
        output: *mut *mut c_void,
    ) -> Result<()> {
        if outer.as_ref().is_some() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let command: IExecuteCommand = CompressionCommand {
            selection: RefCell::new(None),
            paths: self.0.clone(),
        }
        .into();
        unsafe { command.query(iid, output).ok() }
    }

    fn LockServer(&self, _: BOOL) -> Result<()> {
        Ok(())
    }
}

struct Apartment;

impl Apartment {
    fn initialize() -> Result<Self> {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
        Ok(Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

pub(super) fn receive_paths(server: Server) -> Result<Vec<PathBuf>> {
    let _apartment = Apartment::initialize()?;
    let paths = Rc::new(RefCell::new(Vec::new()));
    let factory: IClassFactory = Factory(paths.clone()).into();
    let cookie = unsafe {
        CoRegisterClassObject(
            &server.clsid,
            &factory,
            CLSCTX_LOCAL_SERVER,
            REGCLS_SINGLEUSE,
        )?
    };
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut message = MSG::default();
    while paths.borrow().is_empty() && Instant::now() < deadline {
        if unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
            if message.message == WM_QUIT {
                break;
            }
            unsafe { DispatchMessageW(&message) };
        } else {
            unsafe { MsgWaitForMultipleObjects(None, false, 100, QS_ALLINPUT) };
        }
    }
    unsafe { CoRevokeClassObject(cookie)? };
    Ok(paths.take())
}

#[cfg(test)]
pub(super) fn assert_visible_on_multi_selection(key: &winreg::RegKey) {
    tests::assert_visible_on_multi_selection(key);
}

#[cfg(test)]
mod tests {
    use std::mem::ManuallyDrop;
    use std::os::windows::ffi::OsStrExt;

    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::System::Registry::HKEY;
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::{
        CMF_NORMAL, DEFCONTEXTMENU, IContextMenu, IContextMenu2, ILFindLastID, IShellFolder,
        SHBindToParent, SHCreateDefaultContextMenu, SHCreateShellItemArrayFromIDLists,
        SHParseDisplayName,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreatePopupMenu, DestroyMenu, GetMenuItemCount, GetMenuStringW, GetSubMenu, MF_BYPOSITION,
        WM_INITMENUPOPUP,
    };
    use winreg::RegKey;

    use super::*;

    struct Pidl(*mut ITEMIDLIST);

    impl Pidl {
        fn parse(path: &std::path::Path) -> Self {
            let path: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
            let mut pidl = std::ptr::null_mut();
            unsafe { SHParseDisplayName(PCWSTR(path.as_ptr()), None, &mut pidl, 0, None).unwrap() };
            Self(pidl)
        }
    }

    impl Drop for Pidl {
        fn drop(&mut self) {
            unsafe { CoTaskMemFree(Some(self.0.cast())) };
        }
    }

    pub(in crate::compression_command) fn assert_visible_on_multi_selection(key: &RegKey) {
        let _apartment = Apartment::initialize().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("普通 file.txt");
        let dir = folder.path().join("资料 directory");
        std::fs::write(&file, b"hello").unwrap();
        std::fs::create_dir(&dir).unwrap();
        let file_pidl = Pidl::parse(&file);
        let dir_pidl = Pidl::parse(&dir);
        let mut children = unsafe { [ILFindLastID(file_pidl.0), ILFindLastID(dir_pidl.0)] };
        let shell_folder: IShellFolder = unsafe { SHBindToParent(file_pidl.0, None).unwrap() };
        let key = HKEY(key.raw_handle());
        let mut source = DEFCONTEXTMENU {
            psf: ManuallyDrop::new(Some(shell_folder)),
            cidl: children.len() as u32,
            apidl: children.as_mut_ptr(),
            cKeys: 1,
            aKeys: &key,
            ..Default::default()
        };
        let native_menu = unsafe { SHCreateDefaultContextMenu::<IContextMenu>(&source) };
        unsafe { ManuallyDrop::drop(&mut source.psf) };
        let native_menu = native_menu.unwrap();
        let popup = unsafe { CreatePopupMenu().unwrap() };
        let (parent_found, children_found) = unsafe {
            native_menu
                .QueryContextMenu(popup, 0, 1, 30000, CMF_NORMAL)
                .ok()
                .unwrap();
            let find = |menu, text: &str| {
                (0..GetMenuItemCount(Some(menu))).find(|index| {
                    let mut buffer = [0; 128];
                    let length =
                        GetMenuStringW(menu, *index as u32, Some(&mut buffer), MF_BYPOSITION);
                    String::from_utf16_lossy(&buffer[..length as usize]).replace('&', "") == text
                })
            };
            let parent = find(popup, "ZipBox");
            let children = parent.is_some_and(|index| {
                let menu = GetSubMenu(popup, index);
                if menu.is_invalid() {
                    return false;
                }
                native_menu
                    .cast::<IContextMenu2>()
                    .unwrap()
                    .HandleMenuMsg(
                        WM_INITMENUPOPUP,
                        WPARAM(menu.0 as usize),
                        LPARAM(index as isize),
                    )
                    .unwrap();
                Server::ALL
                    .iter()
                    .all(|server| find(menu, server.action.label()).is_some())
            });
            DestroyMenu(popup).unwrap();
            (parent.is_some(), children)
        };
        assert!(
            parent_found,
            "Windows Shell did not show the ZipBox cascade"
        );
        assert!(
            children_found,
            "Windows Shell did not show all three compression verbs in the cascade"
        );

        let paths = Rc::new(RefCell::new(Vec::new()));
        let factory: IClassFactory = Factory(paths.clone()).into();
        let command: IExecuteCommand = unsafe { factory.CreateInstance(None).unwrap() };
        let input =
            unsafe { SHCreateShellItemArrayFromIDLists(&[file_pidl.0, dir_pidl.0]).unwrap() };
        let selection: IObjectWithSelection = command.cast().unwrap();
        unsafe {
            selection.SetSelection(&input).unwrap();
            command.Execute().unwrap();
        }
        let actual: Vec<_> = paths
            .borrow()
            .iter()
            .map(|path| std::fs::canonicalize(path).unwrap())
            .collect();
        let expected: Vec<_> = [file, dir]
            .iter()
            .map(|path| std::fs::canonicalize(path).unwrap())
            .collect();
        assert_eq!(actual, expected);
    }
}
