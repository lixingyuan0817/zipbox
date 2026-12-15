#![cfg(target_os = "windows")]

mod compression_command;
mod desktop;
mod island;

pub use desktop::{
    InstanceGuard, TrayHandle, autostart_status, claim_instance, launched_at_login, set_autostart,
    start_tray,
};
pub use island::{
    attach_island, hide_island, present_island, start_drag_monitor, stop_drag_monitor,
};

use std::ffi::c_void;
use std::io;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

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

use zipbox_platform::{EXTENSIONS, FormatAssociation, ShellMenuAction, ShellMenuLocation};

use compression_command::Server;

const PROG_ID: &str = "ZipBox.Archive";
const CAPABILITIES: &str = "Software\\ZipBox\\Capabilities";
const OPEN_COMMAND: &str = "Software\\Classes\\ZipBox.Archive\\shell\\open\\command";
const MENU_OWNER: &str = "com.zipbox.app";

const MENU_PARENT: &str = r"Software\Classes\AllFilesystemObjects\shell\com.zipbox.app";
const MENU_CHILDREN: &str = r"Software\Classes\AllFilesystemObjects\shell\com.zipbox.app\shell";

fn legacy_menu_key(action: ShellMenuAction) -> String {
    let class = if action.is_compression() {
        "AllFilesystemObjects"
    } else {
        "*"
    };
    format!(
        r"Software\Classes\{class}\shell\{MENU_OWNER}.{}",
        &action.flag()[2..]
    )
}

fn menu_key(action: ShellMenuAction) -> String {
    format!(r"{MENU_CHILDREN}\{}", &action.flag()[2..])
}

fn menu_owned(key: &RegKey) -> bool {
    key.get_value::<String, _>("ZipBoxOwner")
        .is_ok_and(|owner| owner == MENU_OWNER)
}

fn ownership_conflict() -> io::Error {
    io::Error::new(
        io::ErrorKind::AlreadyExists,
        zipbox_i18n::tr("菜单名称已被占用"),
    )
}

fn owned_key(root: &RegKey, path: &str) -> io::Result<RegKey> {
    let (key, disposition) = root.create_subkey(path)?;
    if disposition == REG_CREATED_NEW_KEY {
        key.set_value("ZipBoxOwner", &MENU_OWNER)?;
    } else if !menu_owned(&key) {
        return Err(ownership_conflict());
    }
    Ok(key)
}

fn owned_at(root: &RegKey, path: &str) -> bool {
    root.open_subkey(path).is_ok_and(|key| menu_owned(&key))
}

fn delete_owned(root: &RegKey, path: &str) -> io::Result<()> {
    match root.open_subkey(path) {
        Ok(key) if menu_owned(&key) => {
            drop(key);
            match root.delete_subkey_all(path) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                result => result,
            }
        }
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn archive_filter() -> String {
    EXTENSIONS
        .iter()
        .map(|extension| format!(r#"System.FileExtension:=".{extension}""#))
        .collect::<Vec<_>>()
        .join(" OR ")
}

pub fn context_menu_present(_location: ShellMenuLocation, action: ShellMenuAction) -> bool {
    let root = RegKey::predef(HKEY_CURRENT_USER);
    (owned_at(&root, MENU_PARENT) && owned_at(&root, &menu_key(action)))
        || owned_at(&root, &legacy_menu_key(action))
}

fn register_compression_server(root: &RegKey, server: Server, executable: &str) -> io::Result<()> {
    let class = owned_key(root, &server.registry_key())?;
    let (command, _) = class.create_subkey("LocalServer32")?;
    command.set_value("", &format!(r#""{executable}" {}"#, server.flag))
}

fn configure_child(root: &RegKey, action: ShellMenuAction, executable: &str) -> io::Result<()> {
    let child = owned_key(root, &menu_key(action))?;
    child.set_value("MUIVerb", &action.label())?;
    child.set_value("NeverDefault", &"")?;
    let (command, _) = child.create_subkey("command")?;
    if let Some(server) = Server::for_action(action) {
        child.set_value("MultiSelectModel", &"Player")?;
        command.set_value("", &"")?;
        command.set_value("DelegateExecute", &server.clsid_string())?;
    } else {
        child.set_value("MultiSelectModel", &"Single")?;
        child.set_value("AppliesTo", &archive_filter())?;
        command.set_value("", &format!(r#""{executable}" {} "%1""#, action.flag()))?;
    }
    Ok(())
}

fn prune_menu_parent(root: &RegKey) -> io::Result<()> {
    let parent = root.open_subkey(MENU_PARENT)?;
    if !menu_owned(&parent) {
        return Ok(());
    }
    // An unowned child may share the cascade. Remove only empty containers.
    match root.open_subkey(MENU_CHILDREN) {
        Ok(children) if children.query_info()?.sub_keys == 0 => {
            drop(children);
            root.delete_subkey(MENU_CHILDREN)?;
        }
        Ok(_) => return Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    if parent.query_info()?.sub_keys == 0 {
        drop(parent);
        root.delete_subkey(MENU_PARENT)?;
    }
    Ok(())
}

fn refresh_menu_parent(root: &RegKey) -> io::Result<()> {
    let mut compress = false;
    let mut extract = false;
    for action in ShellMenuAction::ALL {
        if owned_at(root, &menu_key(action)) {
            if action.is_compression() {
                compress = true;
            } else {
                extract = true;
            }
        }
    }
    if !(compress || extract) {
        return prune_menu_parent(root);
    }
    let parent = owned_key(root, MENU_PARENT)?;
    parent.set_value("MUIVerb", &"ZipBox")?;
    parent.set_value("SubCommands", &"")?;
    parent.set_value("NeverDefault", &"")?;
    parent.set_value(
        "MultiSelectModel",
        &if compress { "Player" } else { "Single" },
    )?;
    if compress {
        match parent.delete_value("AppliesTo") {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            result => result?,
        }
    } else {
        parent.set_value("AppliesTo", &archive_filter())?;
    }
    Ok(())
}

fn update_context_menu(
    root: &RegKey,
    action: ShellMenuAction,
    executable: Option<&str>,
) -> io::Result<()> {
    let child_path = menu_key(action);
    let legacy_path = legacy_menu_key(action);
    let server = Server::for_action(action);
    let server_path = server.map(Server::registry_key);
    let Some(executable) = executable else {
        if owned_at(root, MENU_PARENT) {
            delete_owned(root, &child_path)?;
            refresh_menu_parent(root)?;
        }
        delete_owned(root, &legacy_path)?;
        if let Some(path) = &server_path {
            delete_owned(root, path)?;
        }
        return Ok(());
    };

    owned_key(root, MENU_PARENT)?;
    let child_existed = owned_at(root, &child_path);
    let new_server = server_path.as_deref().filter(|path| !owned_at(root, path));
    let result = (|| {
        if let Some(server) = server {
            register_compression_server(root, server, executable)?;
        }
        configure_child(root, action, executable)?;
        refresh_menu_parent(root)
    })();
    if result.is_err() {
        if !child_existed {
            let _ = delete_owned(root, &child_path);
        }
        if let Some(path) = new_server {
            let _ = delete_owned(root, path);
        }
        let _ = refresh_menu_parent(root);
        return result;
    }
    delete_owned(root, &legacy_path)
}

fn needs_menu_migration(root: &RegKey, action: ShellMenuAction) -> bool {
    owned_at(root, &legacy_menu_key(action))
        || (owned_at(root, MENU_PARENT)
            && root.open_subkey(menu_key(action)).is_ok_and(|key| {
                if !menu_owned(&key) {
                    return false;
                }
                match action {
                    ShellMenuAction::Extract(_) => key
                        .get_value::<String, _>("AppliesTo")
                        .map_or(true, |filter| filter != archive_filter()),
                    ShellMenuAction::Compress => key
                        .get_value::<String, _>("MUIVerb")
                        .is_ok_and(|label| label == zipbox_i18n::tr("压缩为 ZIP…")),
                    _ => false,
                }
            }))
}

fn migrate_context_menus(root: &RegKey, executable: &str) -> io::Result<bool> {
    let mut changed = false;
    for action in ShellMenuAction::ALL {
        if needs_menu_migration(root, action) {
            update_context_menu(root, action, Some(executable))?;
            changed = true;
        }
    }
    Ok(changed)
}

pub fn upgrade_context_menu() -> Result<(), String> {
    let root = RegKey::predef(HKEY_CURRENT_USER);
    if !ShellMenuAction::ALL
        .into_iter()
        .any(|action| needs_menu_migration(&root, action))
    {
        return Ok(());
    }
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let executable = executable
        .to_str()
        .ok_or_else(|| zipbox_i18n::tr("应用路径无法表示为文本").to_string())?;
    let result = migrate_context_menus(&root, executable);
    notify_association_changed();
    result
        .map(|_| ())
        .map_err(|error| zipbox_i18n::tf("迁移右键菜单失败：{}", &[&(error).to_string()[..]]))
}

pub fn set_context_menu(
    _location: ShellMenuLocation,
    action: ShellMenuAction,
    enabled: bool,
) -> Result<(), String> {
    let executable = enabled
        .then(std::env::current_exe)
        .transpose()
        .map_err(|error| error.to_string())?;
    let executable = executable
        .as_deref()
        .map(|path| {
            path.to_str()
                .ok_or_else(|| zipbox_i18n::tr("应用路径无法表示为文本").to_string())
        })
        .transpose()?;
    let result = update_context_menu(&RegKey::predef(HKEY_CURRENT_USER), action, executable);
    notify_association_changed();
    result.map_err(|error| zipbox_i18n::tf("更新右键菜单失败：{}", &[&(error).to_string()[..]]))
}

pub fn compression_command_paths(
    flag: Option<&std::ffi::OsStr>,
) -> Option<Result<(ShellMenuAction, Vec<PathBuf>), String>> {
    let server = Server::for_flag(flag?)?;
    Some(
        compression_command::receive_paths(server)
            .map(|paths| (server.action, paths))
            .map_err(|error| error.to_string()),
    )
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

pub fn is_registered() -> bool {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(OPEN_COMMAND)
        .is_ok()
}

pub fn register() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    let exe = exe
        .to_str()
        .ok_or_else(|| zipbox_i18n::tr("应用路径无法表示为文本").to_string())?;
    let command = format!("\"{exe}\" \"%1\"");
    register_values(&RegKey::predef(HKEY_CURRENT_USER), exe, &command)
        .map_err(|error| zipbox_i18n::tf("文件关联登记失败：{}", &[&(error).to_string()[..]]))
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

pub fn format_status(extension: &'static str) -> FormatAssociation {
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

pub fn request_default(
    extension: &'static str,
    parent: isize,
) -> Result<std::future::Ready<Result<bool, String>>, String> {
    let result = if set_default(extension)?.is_default {
        Ok(true)
    } else {
        open_with_dialog(extension, parent).map(|()| format_status(extension).is_default)
    };
    Ok(std::future::ready(result))
}

fn set_default(extension: &'static str) -> Result<FormatAssociation, String> {
    let root = RegKey::predef(HKEY_CURRENT_USER);
    let change = set_class_default(&root, extension).map_err(|error| {
        zipbox_i18n::tf(
            "设置 .{} 的默认打开方式失败：{}",
            &[&(extension).to_string()[..], &(error).to_string()[..]],
        )
    })?;
    if change == ClassDefaultChange::Changed {
        notify_association_changed();
    }
    Ok(format_status(extension))
}

pub fn open_default_apps() -> Result<(), String> {
    open::that("ms-settings:defaultapps?registeredAppUser=ZipBox")
        .or_else(|_| open::that("ms-settings:defaultapps"))
        .map_err(|error| {
            zipbox_i18n::tf(
                "无法打开 Windows 默认应用设置：{}",
                &[&(error).to_string()[..]],
            )
        })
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
    let clsid =
        launcher_clsid().ok_or_else(|| zipbox_i18n::tr("系统未注册默认应用选择器").to_string())?;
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
            return Err(zipbox_i18n::tr("无法启动系统默认应用选择器").to_string());
        }
        let launcher = launcher.cast::<OpenWithLauncher>();
        let Some(vtbl) = (unsafe { (*launcher).vtbl.as_ref() }) else {
            return Err(zipbox_i18n::tr("默认应用选择器不可用").to_string());
        };
        let hr =
            unsafe { (vtbl.launch)(launcher.cast(), parent as HWND, extension.as_ptr(), 0x2004) };
        unsafe { (vtbl.release)(launcher.cast()) };
        if hr >= 0 || hr == 0x8007_04C7u32 as i32 {
            Ok(())
        } else {
            Err(zipbox_i18n::tf(
                "打开系统确认窗口失败（0x{}）",
                &[&format!("{:08X}", (hr))[..]],
            ))
        }
    })();
    if com {
        unsafe { CoUninitialize() };
    }
    result
}

#[test]
fn cascades_enabled_actions_and_preserves_unowned_keys() {
    use zipbox_platform::ShellExtraction;

    let here = ShellMenuAction::Extract(ShellExtraction::Here);
    let folder = ShellMenuAction::Extract(ShellExtraction::InFolder);
    let compress = ShellMenuAction::Compress;
    let user = RegKey::predef(HKEY_CURRENT_USER);
    let scratch = format!("Software\\ZipBoxContextMenuTest-{}", std::process::id());
    let (root, _) = user.create_subkey(&scratch).unwrap();
    let result = std::panic::catch_unwind(|| -> io::Result<()> {
        let executable = r"C:\Program Files\ZipBox\zipbox.exe";
        let legacy = legacy_menu_key(here);
        let (old, _) = root.create_subkey(&legacy)?;
        old.set_value("ZipBoxOwner", &MENU_OWNER)?;
        drop(old);
        let foreign = legacy_menu_key(folder);
        let (unowned, _) = root.create_subkey(&foreign)?;
        unowned.set_value("", &"Existing command")?;
        assert!(migrate_context_menus(&root, executable)?);
        assert!(!owned_at(&root, &legacy));
        assert!(owned_at(&root, &menu_key(here)));
        assert_eq!(unowned.get_value::<String, _>("")?, "Existing command");
        let parent = root.open_subkey(MENU_PARENT)?;
        assert_eq!(parent.get_value::<String, _>("MUIVerb")?, "ZipBox");
        assert!(parent.get_value::<String, _>("AppliesTo")?.contains(".zip"));
        assert!(!owned_at(&root, &menu_key(compress)));

        let zip = ShellMenuAction::CompressZip;
        let seven_zip = ShellMenuAction::Compress7z;
        let zip_server = Server::for_action(zip).unwrap();
        let (foreign_server, _) = root.create_subkey(zip_server.registry_key())?;
        foreign_server.set_value("", &"Unowned CLSID")?;
        assert_eq!(
            update_context_menu(&root, zip, Some(executable))
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(foreign_server.get_value::<String, _>("")?, "Unowned CLSID");
        drop(foreign_server);
        root.delete_subkey_all(zip_server.registry_key())?;

        let (legacy_compress, _) = root.create_subkey(legacy_menu_key(compress))?;
        legacy_compress.set_value("ZipBoxOwner", &MENU_OWNER)?;
        drop(legacy_compress);
        assert!(migrate_context_menus(&root, executable)?);
        assert!(!owned_at(&root, &legacy_menu_key(compress)));
        let old_child = owned_key(&root, &menu_key(compress))?;
        old_child.set_value("MUIVerb", &zipbox_i18n::tr("压缩为 ZIP…"))?;
        assert!(migrate_context_menus(&root, executable)?);
        assert!(!migrate_context_menus(&root, executable)?);
        assert_eq!(
            old_child.get_value::<String, _>("MUIVerb")?,
            compress.label()
        );
        drop(old_child);
        assert!(!owned_at(&root, &menu_key(zip)));
        assert!(!owned_at(&root, &menu_key(seven_zip)));
        update_context_menu(&root, zip, Some(executable))?;
        update_context_menu(&root, seven_zip, Some(executable))?;
        let mut clsids = std::collections::HashSet::new();
        for (action, flag) in [
            (zip, "--zipbox-compression-command-zip"),
            (seven_zip, "--zipbox-compression-command-7z"),
            (compress, "--zipbox-compression-command"),
        ] {
            let server = Server::for_action(action).unwrap();
            assert!(clsids.insert(server.clsid_string()));
            let launched = Server::for_flag(std::ffi::OsStr::new(flag)).unwrap();
            assert_eq!(launched.action, action);
            assert_eq!(launched.clsid_string(), server.clsid_string());
            let child = root.open_subkey(menu_key(action))?;
            assert_eq!(child.get_value::<String, _>("MultiSelectModel")?, "Player");
            let command = child.open_subkey("command")?;
            assert_eq!(
                command.get_value::<String, _>("DelegateExecute")?,
                server.clsid_string()
            );
            let path = server.registry_key();
            assert!(owned_at(&root, &path));
            let launch_command = root.open_subkey(format!(r"{path}\LocalServer32"))?;
            assert_eq!(
                launch_command.get_value::<String, _>("")?,
                format!(r#""{executable}" {flag}"#)
            );
        }
        assert_eq!(parent.get_value::<String, _>("MultiSelectModel")?, "Player");
        assert!(parent.get_value::<String, _>("AppliesTo").is_err());
        let class_key = root.open_subkey(r"Software\Classes\AllFilesystemObjects")?;
        compression_command::assert_visible_on_multi_selection(&class_key);
        drop(class_key);

        for action in [zip, seven_zip, compress] {
            assert!(owned_at(&root, &menu_key(action)));
            assert_eq!(parent.get_value::<String, _>("MultiSelectModel")?, "Player");
            update_context_menu(&root, action, None)?;
            assert!(
                root.open_subkey(Server::for_action(action).unwrap().registry_key())
                    .is_err()
            );
            assert!(root.open_subkey(menu_key(action)).is_err());
        }
        assert!(owned_at(&root, &menu_key(here)));
        assert_eq!(parent.get_value::<String, _>("MultiSelectModel")?, "Single");
        drop(parent);
        let foreign_child = menu_key(zip);
        let (unowned_child, _) = root.create_subkey(&foreign_child)?;
        unowned_child.set_value("MUIVerb", &"Existing submenu command")?;
        update_context_menu(&root, here, None)?;
        assert_eq!(
            unowned_child.get_value::<String, _>("MUIVerb")?,
            "Existing submenu command"
        );
        assert!(!owned_at(&root, &menu_key(here)));
        drop(unowned_child);
        root.delete_subkey_all(&foreign_child)?;
        update_context_menu(&root, here, None)?;
        assert!(root.open_subkey(MENU_PARENT).is_err());
        assert_eq!(unowned.get_value::<String, _>("")?, "Existing command");
        Ok(())
    });
    drop(root);
    user.delete_subkey_all(&scratch).unwrap();
    match result {
        Ok(result) => result.unwrap(),
        Err(panic) => std::panic::resume_unwind(panic),
    }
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

pub fn reveal_in_file_manager(path: &Path) {
    let _ = std::process::Command::new("explorer")
        .arg(format!("/select,{}", path.display()))
        .spawn();
}

pub fn system_language() -> zipbox_i18n::Language {
    let primary = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() & 0x3ff };
    if primary == 0x04 {
        zipbox_i18n::Language::ZhCn
    } else {
        zipbox_i18n::Language::En
    }
}
