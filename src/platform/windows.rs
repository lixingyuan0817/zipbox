use std::ffi::c_void;
use std::io;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use gpui_kit::{BackgroundExecutor, Window};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::Com::{
    CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows_sys::Win32::UI::Shell::{
    ASSOCF_NONE, ASSOCSTR, ASSOCSTR_EXECUTABLE, ASSOCSTR_FRIENDLYAPPNAME, AssocQueryStringW,
    SHCNE_ASSOCCHANGED, SHCNF_FLUSH, SHCNF_IDLIST, SHChangeNotify,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
use windows_sys::core::GUID;
use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_CREATED_NEW_KEY};

use super::{EXTENSIONS, FormatAssociation, ShellExtraction, ShellMenuLocation};

const PROG_ID: &str = "ZipBox.Archive";
const CAPABILITIES: &str = "Software\\ZipBox\\Capabilities";
const OPEN_COMMAND: &str = "Software\\Classes\\ZipBox.Archive\\shell\\open\\command";
const MENU_OWNER: &str = "com.zipbox.app";

fn menu_key(action: ShellExtraction) -> String {
    format!(
        r"Software\Classes\*\shell\{MENU_OWNER}.{}",
        &action.flag()[2..]
    )
}

fn menu_owned(key: &RegKey) -> bool {
    key.get_value::<String, _>("ZipBoxOwner")
        .is_ok_and(|owner| owner == MENU_OWNER)
}

pub(super) fn context_menu_present(_location: ShellMenuLocation, action: ShellExtraction) -> bool {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(menu_key(action))
        .is_ok_and(|key| menu_owned(&key))
}

fn update_context_menu(
    root: &RegKey,
    action: ShellExtraction,
    executable: Option<&str>,
) -> io::Result<()> {
    let path = menu_key(action);
    let Some(executable) = executable else {
        return match root.open_subkey(&path) {
            Ok(key) if menu_owned(&key) => {
                drop(key);
                root.delete_subkey_all(&path)
            }
            Ok(_) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        };
    };

    let (key, disposition) = root.create_subkey(&path)?;
    let created = disposition == REG_CREATED_NEW_KEY;
    if !created && !menu_owned(&key) {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "菜单名称已被占用",
        ));
    }
    let result = (|| {
        let applies_to = EXTENSIONS
            .iter()
            .map(|extension| format!(r#"System.FileExtension:=".{extension}""#))
            .collect::<Vec<_>>()
            .join(" OR ");
        key.set_value("ZipBoxOwner", &MENU_OWNER)?;
        key.set_value("MultiSelectModel", &"Single")?;
        key.set_value("AppliesTo", &applies_to)?;
        key.set_value("NeverDefault", &"")?;
        let (command, _) = key.create_subkey("command")?;
        command.set_value("", &format!("\"{executable}\" {} \"%1\"", action.flag()))?;
        key.set_value("MUIVerb", &format!("ZipBox {}", action.label()))
    })();
    if result.is_err() && created {
        drop(key);
        let _ = root.delete_subkey_all(path);
    }
    result
}

pub(super) async fn set_context_menu(
    _location: ShellMenuLocation,
    action: ShellExtraction,
    enabled: bool,
    _executor: &BackgroundExecutor,
) -> Result<(), String> {
    let executable = if enabled {
        Some(std::env::current_exe().map_err(|error| error.to_string())?)
    } else {
        None
    };
    let executable = executable
        .as_deref()
        .map(|path| {
            path.to_str()
                .ok_or_else(|| "应用路径无法表示为文本".to_string())
        })
        .transpose()?;
    let result = update_context_menu(&RegKey::predef(HKEY_CURRENT_USER), action, executable);
    notify_association_changed();
    result.map_err(|error| format!("更新右键菜单失败：{error}"))
}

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

pub(super) fn is_registered() -> bool {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(OPEN_COMMAND)
        .is_ok()
}

pub(super) fn register() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    let exe = exe
        .to_str()
        .ok_or_else(|| "应用路径无法表示为文本".to_string())?;
    let command = format!("\"{exe}\" \"%1\"");
    register_values(&RegKey::predef(HKEY_CURRENT_USER), exe, &command)
        .map_err(|error| format!("文件关联登记失败：{error}"))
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
    let is_default = executable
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
    let file_ext =
        format!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\FileExts\\.{extension}");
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

pub(super) fn request_default(
    extension: &'static str,
    window: &Window,
) -> Result<impl std::future::Future<Output = Result<bool, String>> + use<>, String> {
    let updated = set_default(extension)?;
    let result = if updated.is_default {
        Ok(true)
    } else {
        let parent = HasWindowHandle::window_handle(window)
            .ok()
            .and_then(|handle| match handle.as_raw() {
                RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
                _ => None,
            })
            .unwrap_or(0);
        open_with_dialog(extension, parent).map(|()| format_status(extension).is_default)
    };
    Ok(std::future::ready(result))
}

fn set_default(extension: &'static str) -> Result<FormatAssociation, String> {
    let root = RegKey::predef(HKEY_CURRENT_USER);
    let change = set_class_default(&root, extension)
        .map_err(|error| format!("设置 .{extension} 的默认打开方式失败：{error}"))?;
    if change == ClassDefaultChange::Changed {
        notify_association_changed();
    }
    Ok(format_status(extension))
}

pub(super) fn open_default_apps() -> Result<(), String> {
    open::that("ms-settings:defaultapps?registeredAppUser=ZipBox")
        .or_else(|_| open::that("ms-settings:defaultapps"))
        .map_err(|error| format!("无法打开 Windows 默认应用设置：{error}"))
}

fn open_with_dialog(extension: &'static str, parent: isize) -> Result<(), String> {
    match launch_open_with(extension, parent) {
        Ok(()) => Ok(()),
        Err(_) => open_default_apps(),
    }
}

// Undocumented COM class also used by Chromium/Edge to show the per-type default-app dialog.
const IID_OPEN_WITH_LAUNCHER: GUID = GUID::from_u128(0x6A28_3FE2_ECFA_4599_91C4_E809_5713_7B26);

#[repr(C)]
struct OpenWithLauncher {
    vtbl: *const OpenWithLauncherVtbl,
}

#[repr(C)]
struct OpenWithLauncherVtbl {
    query_interface: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32,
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
    let extension: Vec<u16> = format!(".{extension}")
        .encode_utf16()
        .chain(Some(0))
        .collect();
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
        let hr =
            unsafe { (vtbl.launch)(launcher.cast(), parent as HWND, extension.as_ptr(), 0x2004) };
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
fn context_menu_toggle_preserves_unowned_keys() {
    let user = RegKey::predef(HKEY_CURRENT_USER);
    let scratch = format!("Software\\ZipBoxContextMenuTest-{}", std::process::id());
    let (root, _) = user.create_subkey(&scratch).unwrap();
    let result = (|| -> io::Result<()> {
        let here = menu_key(ShellExtraction::Here);
        let folder = menu_key(ShellExtraction::InFolder);
        let (unowned, _) = root.create_subkey(&folder)?;
        unowned.set_value("", &"Existing command")?;
        let executable = r"C:\Program Files\ZipBox\zipbox.exe";
        update_context_menu(&root, ShellExtraction::Here, Some(executable))?;
        assert_eq!(
            update_context_menu(&root, ShellExtraction::InFolder, Some(executable))
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists
        );
        update_context_menu(&root, ShellExtraction::InFolder, None)?;
        assert_eq!(unowned.get_value::<String, _>("")?, "Existing command");
        drop(unowned);
        root.delete_subkey_all(&folder)?;

        update_context_menu(&root, ShellExtraction::InFolder, Some(executable))?;
        for action in ShellExtraction::ALL {
            let key = root.open_subkey(menu_key(action))?;
            assert!(menu_owned(&key));
            let command = key.open_subkey("command")?.get_value::<String, _>("")?;
            assert_eq!(
                command,
                format!("\"{executable}\" {} \"%1\"", action.flag())
            );
        }
        update_context_menu(&root, ShellExtraction::Here, None)?;
        update_context_menu(&root, ShellExtraction::Here, None)?;
        assert!(root.open_subkey(&here).is_err());
        assert!(menu_owned(&root.open_subkey(&folder)?));
        update_context_menu(&root, ShellExtraction::InFolder, None)?;
        assert!(root.open_subkey(&folder).is_err());
        Ok(())
    })();
    drop(root);
    user.delete_subkey_all(&scratch).unwrap();
    result.unwrap();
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

pub(super) fn reveal_in_file_manager(path: &Path) {
    let _ = std::process::Command::new("explorer")
        .arg(format!("/select,{}", path.display()))
        .spawn();
}
