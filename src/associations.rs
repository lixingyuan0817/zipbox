pub(crate) const EXTENSIONS: &[&str] = &[
    "zip", "zipx", "7z", "rar", "tar", "tgz", "gz", "bz2", "tbz", "tbz2", "xz", "txz", "zst",
    "tzst", "cab", "iso", "xar",
];

pub(crate) struct FormatAssociation {
    pub extension: &'static str,
    pub application: Option<String>,
    pub is_default: bool,
}

pub(crate) struct AssociationState {
    pub registration: Result<(), String>,
    pub formats: Vec<FormatAssociation>,
    pub error: Option<String>,
    #[cfg(target_os = "macos")]
    pub pending: Option<&'static str>,
}

impl AssociationState {
    pub fn load(manual: bool) -> Self {
        Self {
            registration: platform::register(manual),
            formats: EXTENSIONS
                .iter()
                .map(|extension| platform::format_status(extension))
                .collect(),
            error: None,
            #[cfg(target_os = "macos")]
            pending: None,
        }
    }

    #[cfg(target_os = "windows")]
    pub(crate) fn refresh_formats(&mut self) {
        for format in &mut self.formats {
            *format = platform::format_status(format.extension);
        }
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn initialize() {
    if platform::register(false).is_ok() && !cfg!(debug_assertions) {
        let _ = platform::auto_associate_once();
    }
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn initialize() {
    let _ = platform::register(false);
}

#[cfg(target_os = "windows")]
pub(crate) use platform::{open_default_apps, open_with_dialog, set_default};
#[cfg(target_os = "macos")]
pub(crate) use platform::request_default;

#[cfg(target_os = "macos")]
mod platform {
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    use block2::RcBlock;
    use core_foundation::base::TCFType;
    use core_foundation::url::{CFURL, CFURLRef};
    use futures_channel::oneshot;
    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::{NSError, NSString, NSURL};
    use objc2_uniform_type_identifiers::UTType;

    use super::FormatAssociation;

    #[link(name = "CoreServices", kind = "framework")]
    unsafe extern "C" {
        fn LSRegisterURL(url: CFURLRef, update: u8) -> i32;
    }

    fn bundle_path() -> Result<PathBuf, String> {
        let exe = std::env::current_exe().map_err(|error| error.to_string())?;
        exe.ancestors()
            .find(|path| {
                path.extension().is_some_and(|extension| extension == "app")
                    && path.join("Contents/Info.plist").is_file()
            })
            .map(Path::to_path_buf)
            .ok_or_else(|| "请运行已打包的 ZipBox.app 后登记文件关联。".to_string())
    }

    pub(super) fn register(_manual: bool) -> Result<(), String> {
        let bundle = bundle_path()?;
        let url =
            CFURL::from_path(bundle, true).ok_or_else(|| "无法读取应用程序路径".to_string())?;
        let status = unsafe { LSRegisterURL(url.as_concrete_TypeRef(), 1) };
        if status == 0 {
            Ok(())
        } else {
            Err(format!("文件关联登记失败（系统错误 {status}）"))
        }
    }

    pub(super) fn format_status(extension: &'static str) -> FormatAssociation {
        let handler = UTType::typeWithFilenameExtension(&NSString::from_str(extension))
            .and_then(|content_type| {
                NSWorkspace::sharedWorkspace().URLForApplicationToOpenContentType(&content_type)
            })
            .and_then(|url| url.path())
            .map(|path| PathBuf::from(path.to_string()));
        let is_default = handler
            .as_ref()
            .zip(bundle_path().ok().as_ref())
            .is_some_and(|(handler, bundle)| {
                let handler = handler.canonicalize().unwrap_or_else(|_| handler.clone());
                let bundle = bundle.canonicalize().unwrap_or_else(|_| bundle.clone());
                handler == bundle
            });
        FormatAssociation {
            extension,
            application: handler
                .as_ref()
                .and_then(|path| path.file_stem())
                .map(|name| name.to_string_lossy().into_owned()),
            is_default,
        }
    }

    pub(crate) fn request_default(
        extension: &'static str,
    ) -> Result<oneshot::Receiver<Result<(), String>>, String> {
        let bundle = bundle_path()?;
        let path = bundle
            .to_str()
            .ok_or_else(|| "应用路径无法表示为文本".to_string())?;
        let application_url = NSURL::fileURLWithPath_isDirectory(&NSString::from_str(path), true);
        let content_type = UTType::typeWithFilenameExtension(&NSString::from_str(extension))
            .ok_or_else(|| format!("系统无法识别 .{extension} 文件类型"))?;
        let (sender, receiver) = oneshot::channel();
        let sender = Mutex::new(Some(sender));
        let completion = RcBlock::new(move |error: *mut NSError| {
            let result = match unsafe { error.as_ref() } {
                Some(error) => Err(error.localizedDescription().to_string()),
                None => Ok(()),
            };
            if let Some(sender) = sender.lock().expect("association completion").take() {
                let _ = sender.send(result);
            }
        });
        NSWorkspace::sharedWorkspace()
            .setDefaultApplicationAtURL_toOpenContentType_completionHandler(
                &application_url,
                &content_type,
                Some(&completion),
            );
        Ok(receiver)
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use std::ffi::c_void;
    use std::io;
    use std::path::{Path, PathBuf};
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::System::Com::{
        CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize,
    };
    use windows_sys::Win32::UI::Shell::{
        ASSOCF_NONE, ASSOCSTR, ASSOCSTR_EXECUTABLE, ASSOCSTR_FRIENDLYAPPNAME, AssocQueryStringW,
        SHCNE_ASSOCCHANGED, SHCNF_FLUSH, SHCNF_IDLIST, SHChangeNotify,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
    use windows_sys::core::GUID;
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

    use super::{EXTENSIONS, FormatAssociation};

    const PROG_ID: &str = "ZipBox.Archive";
    const APP_KEY: &str = "Software\\ZipBox";
    const CAPABILITIES: &str = "Software\\ZipBox\\Capabilities";
    const OPEN_COMMAND: &str = "Software\\Classes\\ZipBox.Archive\\shell\\open\\command";
    const AUTO_ASSOCIATION_MARKER: &str = "AutoAssociationDone";

    fn notify_association_changed() {
        unsafe {
            SHChangeNotify(
                SHCNE_ASSOCCHANGED as i32,
                SHCNF_IDLIST | SHCNF_FLUSH,
                null(),
                null(),
            )
        };
    }

    fn ensure_value(root: &RegKey, path: &str, name: &str, value: &str) -> io::Result<bool> {
        let (key, _) = root.create_subkey(path)?;
        if key.get_value::<String, _>(name).ok().as_deref() == Some(value) {
            return Ok(false);
        }
        key.set_value(name, &value.to_owned())?;
        Ok(true)
    }

    fn register_values(root: &RegKey, exe: &str, command: &str) -> io::Result<()> {
        let mut changed = ensure_value(
            root,
            "Software\\Classes\\ZipBox.Archive",
            "",
            "ZipBox Archive",
        )?;
        changed |= ensure_value(root, OPEN_COMMAND, "", command)?;
        changed |= ensure_value(
            root,
            "Software\\Classes\\ZipBox.Archive\\DefaultIcon",
            "",
            &format!("\"{exe}\",0"),
        )?;
        changed |= ensure_value(root, CAPABILITIES, "ApplicationName", "ZipBox")?;
        changed |= ensure_value(
            root,
            CAPABILITIES,
            "ApplicationDescription",
            "ZipBox archive manager",
        )?;
        for extension in EXTENSIONS {
            let suffix = format!(".{extension}");
            changed |= ensure_value(
                root,
                &format!("{CAPABILITIES}\\FileAssociations"),
                &suffix,
                PROG_ID,
            )?;
            changed |= ensure_value(
                root,
                &format!("Software\\Classes\\{suffix}\\OpenWithProgids"),
                PROG_ID,
                "",
            )?;
        }
        changed |= ensure_value(
            root,
            "Software\\RegisteredApplications",
            "ZipBox",
            CAPABILITIES,
        )?;
        if changed {
            notify_association_changed();
        }
        Ok(())
    }

    pub(super) fn register(manual: bool) -> Result<(), String> {
        let exe = std::env::current_exe().map_err(|error| error.to_string())?;
        let exe = exe
            .to_str()
            .ok_or_else(|| "应用路径无法表示为文本".to_string())?;
        let command = format!("\"{exe}\" \"%1\"");
        let root = RegKey::predef(HKEY_CURRENT_USER);
        if cfg!(debug_assertions) && !manual {
            let existing = root
                .open_subkey(OPEN_COMMAND)
                .ok()
                .and_then(|key| key.get_value::<String, _>("").ok());
            if existing.as_deref().is_some_and(|value| value != command) {
                return Err("当前已登记其他 ZipBox 程序路径，可点击“登记格式”更新。".to_string());
            }
        }
        register_values(&root, exe, &command).map_err(|error| format!("文件关联登记失败：{error}"))
    }

    fn query(extension: &str, kind: ASSOCSTR) -> Option<String> {
        let suffix: Vec<u16> = format!(".{extension}")
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let mut length = 0u32;
        unsafe {
            AssocQueryStringW(
                ASSOCF_NONE,
                kind,
                suffix.as_ptr(),
                null(),
                null_mut(),
                &mut length,
            )
        };
        if length == 0 {
            return None;
        }
        let mut buffer = vec![0u16; length as usize];
        let status = unsafe {
            AssocQueryStringW(
                ASSOCF_NONE,
                kind,
                suffix.as_ptr(),
                null(),
                buffer.as_mut_ptr(),
                &mut length,
            )
        };
        if status < 0 {
            return None;
        }
        let end = buffer
            .iter()
            .position(|value| *value == 0)
            .unwrap_or(buffer.len());
        Some(String::from_utf16_lossy(&buffer[..end]))
    }

    pub(super) fn format_status(extension: &'static str) -> FormatAssociation {
        let executable = query(extension, ASSOCSTR_EXECUTABLE).map(PathBuf::from);
        let current = std::env::current_exe().ok();
        let is_default =
            executable
                .as_ref()
                .zip(current.as_ref())
                .is_some_and(|(handler, current)| {
                    let handler = handler.canonicalize().unwrap_or_else(|_| handler.clone());
                    let current = current.canonicalize().unwrap_or_else(|_| current.clone());
                    handler
                        .to_string_lossy()
                        .eq_ignore_ascii_case(&current.to_string_lossy())
                });
        let application = query(extension, ASSOCSTR_FRIENDLYAPPNAME).or_else(|| {
            executable
                .as_deref()
                .and_then(Path::file_stem)
                .map(|name| name.to_string_lossy().into_owned())
        });
        FormatAssociation {
            extension,
            application,
            is_default,
        }
    }

    fn user_choice_exists(root: &RegKey, extension: &str) -> io::Result<bool> {
        let file_ext = format!(
            "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\FileExts\\.{extension}"
        );
        for choice in ["UserChoice", "UserChoiceLatest"] {
            match root.open_subkey(format!("{file_ext}\\{choice}")) {
                Ok(_) => return Ok(true),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(false)
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum ClassDefaultChange {
        Changed,
        Unchanged,
        BlockedByUserChoice,
    }

    fn set_class_default(root: &RegKey, extension: &str) -> io::Result<ClassDefaultChange> {
        if user_choice_exists(root, extension)? {
            return Ok(ClassDefaultChange::BlockedByUserChoice);
        }
        let changed = ensure_value(
            root,
            &format!("Software\\Classes\\.{extension}"),
            "",
            PROG_ID,
        )?;
        Ok(if changed {
            ClassDefaultChange::Changed
        } else {
            ClassDefaultChange::Unchanged
        })
    }

    fn set_all_default_in(root: &RegKey) -> io::Result<()> {
        let mut changed = false;
        for extension in EXTENSIONS {
            if set_class_default(root, extension)? == ClassDefaultChange::Changed {
                changed = true;
            }
        }
        if changed {
            notify_association_changed();
        }
        Ok(())
    }

    fn auto_associate_in(root: &RegKey) -> io::Result<()> {
        let (key, _) = root.create_subkey(APP_KEY)?;
        if key.get_value::<u32, _>(AUTO_ASSOCIATION_MARKER).unwrap_or(0) == 1 {
            return Ok(());
        }
        set_all_default_in(root)?;
        key.set_value(AUTO_ASSOCIATION_MARKER, &1u32)?;
        Ok(())
    }

    pub(crate) fn auto_associate_once() -> io::Result<()> {
        auto_associate_in(&RegKey::predef(HKEY_CURRENT_USER))
    }

    pub(crate) fn set_default(extension: &'static str) -> Result<FormatAssociation, String> {
        let root = RegKey::predef(HKEY_CURRENT_USER);
        let change = set_class_default(&root, extension)
            .map_err(|error| format!("设置 .{extension} 的默认打开方式失败：{error}"))?;
        if change == ClassDefaultChange::Changed {
            notify_association_changed();
        }
        Ok(format_status(extension))
    }

    pub(crate) fn open_default_apps() -> Result<(), String> {
        open::that("ms-settings:defaultapps?registeredAppUser=ZipBox")
            .or_else(|_| open::that("ms-settings:defaultapps"))
            .map_err(|error| format!("无法打开 Windows 默认应用设置：{error}"))
    }

    pub(crate) fn open_with_dialog(extension: &'static str, parent: isize) -> Result<(), String> {
        match launch_open_with(extension, parent) {
            Ok(()) => Ok(()),
            Err(_) => open_default_apps(),
        }
    }

    // Undocumented COM class also used by Chromium/Edge to show the per-type default-app dialog.
    const IID_OPEN_WITH_LAUNCHER: GUID =
        GUID::from_u128(0x6A28_3FE2_ECFA_4599_91C4_E809_5713_7B26);

    #[repr(C)]
    struct OpenWithLauncher {
        vtbl: *const OpenWithLauncherVtbl,
    }

    #[repr(C)]
    struct OpenWithLauncherVtbl {
        query_interface:
            unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32,
        add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
        launch: unsafe extern "system" fn(*mut c_void, HWND, *const u16, i32) -> i32,
    }

    fn launcher_clsid() -> Option<GUID> {
        let machine = RegKey::predef(HKEY_LOCAL_MACHINE);
        machine
            .open_subkey("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\OpenWith")
            .and_then(|key| key.get_value::<String, _>("OpenWithLauncher"))
            .or_else(|_| {
                machine
                    .open_subkey("SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\OpenWith")
                    .and_then(|key| key.get_value::<String, _>("OpenWithLauncher"))
            })
            .ok()
            .and_then(|value| parse_guid(&value))
    }

    fn parse_guid(value: &str) -> Option<GUID> {
        let hex: String = value
            .chars()
            .filter(|character| character.is_ascii_hexdigit())
            .collect();
        if hex.len() != 32 {
            return None;
        }
        Some(GUID::from_u128(u128::from_str_radix(&hex, 16).ok()?))
    }

    fn launch_open_with(extension: &'static str, parent: isize) -> Result<(), String> {
        let clsid = launcher_clsid().ok_or_else(|| "系统未注册默认应用选择器".to_string())?;
        let extension: Vec<u16> = format!(".{extension}").encode_utf16().chain(Some(0)).collect();
        // Blocks until the user closes the dialog; call from the UI thread so the
        // shell host gets the foreground window's activation context.
        let com = unsafe { CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) } >= 0;
        unsafe { AllowSetForegroundWindow(ASFW_ANY) };
        let mut launcher: *mut c_void = null_mut();
        let created = unsafe {
            CoCreateInstance(
                &clsid,
                null_mut(),
                CLSCTX_LOCAL_SERVER,
                &IID_OPEN_WITH_LAUNCHER,
                &mut launcher,
            )
        };
        let result = (|| -> Result<(), String> {
            if created < 0 || launcher.is_null() {
                return Err("无法启动系统默认应用选择器".to_string());
            }
            let launcher = launcher.cast::<OpenWithLauncher>();
            let Some(vtbl) = (unsafe { (*launcher).vtbl.as_ref() }) else {
                return Err("默认应用选择器不可用".to_string());
            };
            let hr = unsafe {
                (vtbl.launch)(launcher.cast(), parent as HWND, extension.as_ptr(), 0x2004)
            };
            unsafe { (vtbl.release)(launcher.cast()) };
            if hr >= 0 || hr == 0x8007_04C7u32 as i32 {
                Ok(())
            } else {
                Err(format!("打开系统确认窗口失败（0x{hr:08X}）"))
            }
        })();
        if com {
            unsafe { CoUninitialize() };
        }
        result
    }

    #[test]
    fn class_default_respects_windows_user_choices() {
        let user = RegKey::predef(HKEY_CURRENT_USER);
        let scratch = format!("Software\\ZipBoxAssociationTest-{}", std::process::id());
        let (root, _) = user.create_subkey(&scratch).unwrap();
        let result = (|| -> io::Result<_> {
            let set = set_class_default(&root, "7z")?;
            let prog_id: String = root.open_subkey("Software\\Classes\\.7z")?.get_value("")?;
            root.create_subkey(
                "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\FileExts\\.zip\\UserChoice",
            )?;
            root.create_subkey(
                "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\FileExts\\.rar\\UserChoiceLatest",
            )?;
            let zip_changed = set_class_default(&root, "zip")?;
            let rar_changed = set_class_default(&root, "rar")?;
            Ok((set, prog_id, zip_changed, rar_changed))
        })();
        drop(root);
        user.delete_subkey_all(&scratch).unwrap();

        let (set, prog_id, zip_changed, rar_changed) = result.unwrap();
        assert_eq!(set, ClassDefaultChange::Changed);
        assert_eq!(prog_id, PROG_ID);
        assert_eq!(zip_changed, ClassDefaultChange::BlockedByUserChoice);
        assert_eq!(rar_changed, ClassDefaultChange::BlockedByUserChoice);
    }

    #[test]
    fn bulk_association_skips_user_choices() {
        let user = RegKey::predef(HKEY_CURRENT_USER);
        let scratch = format!("Software\\ZipBoxBulkTest-{}", std::process::id());
        let (root, _) = user.create_subkey(&scratch).unwrap();
        let result = (|| -> io::Result<_> {
            root.create_subkey(
                "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\FileExts\\.zip\\UserChoice",
            )?;
            set_all_default_in(&root)?;
            set_all_default_in(&root)?;
            let prog_id: String = root.open_subkey("Software\\Classes\\.7z")?.get_value("")?;
            let zip_blocked = root.open_subkey("Software\\Classes\\.zip").is_err();
            Ok((prog_id, zip_blocked))
        })();
        drop(root);
        user.delete_subkey_all(&scratch).unwrap();

        let (prog_id, zip_blocked) = result.unwrap();
        assert_eq!(prog_id, PROG_ID);
        assert!(zip_blocked);
    }

    #[test]
    fn automatic_association_runs_once() {
        let user = RegKey::predef(HKEY_CURRENT_USER);
        let scratch = format!("Software\\ZipBoxAutoTest-{}", std::process::id());
        let (root, _) = user.create_subkey(&scratch).unwrap();
        let result = (|| -> io::Result<_> {
            auto_associate_in(&root)?;
            auto_associate_in(&root)?;
            let marker: u32 = root
                .open_subkey(APP_KEY)?
                .get_value(AUTO_ASSOCIATION_MARKER)?;
            let prog_id: String = root.open_subkey("Software\\Classes\\.7z")?.get_value("")?;
            Ok((marker, prog_id))
        })();
        drop(root);
        user.delete_subkey_all(&scratch).unwrap();

        let (marker, prog_id) = result.unwrap();
        assert_eq!(marker, 1);
        assert_eq!(prog_id, PROG_ID);
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod platform {
    use super::FormatAssociation;

    pub(super) fn register(_manual: bool) -> Result<(), String> {
        Err("当前平台请通过系统文件管理器设置默认打开方式。".to_string())
    }

    pub(super) fn format_status(extension: &'static str) -> FormatAssociation {
        FormatAssociation {
            extension,
            application: None,
            is_default: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::EXTENSIONS;
    use crate::engine::ArchiveFormat;

    #[test]
    fn registered_extensions_are_supported_by_the_engine_and_macos_bundle() {
        let plist = include_str!("../packaging/Info.plist");
        for extension in EXTENSIONS {
            assert!(
                ArchiveFormat::from_name(&format!("archive.{extension}")).is_some(),
                "{extension}"
            );
            assert!(
                plist.contains(&format!("<string>{extension}</string>")),
                "{extension}"
            );
        }
    }
}
