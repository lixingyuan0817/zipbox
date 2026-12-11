use std::path::Path;

pub(crate) const EXTENSIONS: &[&str] =
    &["zip", "7z", "rar", "tar", "tgz", "gz", "bz2", "xz", "zst"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ShellExtraction {
    Here,
    InFolder,
}

impl ShellExtraction {
    const HERE_FLAG: &str = "--extract-here";
    const FOLDER_FLAG: &str = "--extract-to-folder";

    pub(crate) fn from_flag(flag: &str) -> Option<Self> {
        match flag {
            Self::HERE_FLAG => Some(Self::Here),
            Self::FOLDER_FLAG => Some(Self::InFolder),
            _ => None,
        }
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    pub(crate) const ALL: [Self; 2] = [Self::Here, Self::InFolder];

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Here => "解压到此处",
            Self::InFolder => "解压到同名文件夹",
        }
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn flag(self) -> &'static str {
        match self {
            Self::Here => Self::HERE_FLAG,
            Self::InFolder => Self::FOLDER_FLAG,
        }
    }

    pub(crate) fn supports(path: &Path) -> bool {
        path.is_file()
            && path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| {
                    EXTENSIONS
                        .iter()
                        .any(|supported| supported.eq_ignore_ascii_case(ext))
                })
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShellMenuLocation {
    #[cfg(target_os = "macos")]
    QuickActions,
    #[cfg(target_os = "macos")]
    Services,
    #[cfg(target_os = "windows")]
    Explorer,
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
impl ShellMenuLocation {
    pub(crate) const ALL: &'static [Self] = &[
        #[cfg(target_os = "macos")]
        Self::QuickActions,
        #[cfg(target_os = "macos")]
        Self::Services,
        #[cfg(target_os = "windows")]
        Self::Explorer,
    ];
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
pub(crate) struct ShellMenuState {
    enabled: Vec<(ShellMenuLocation, ShellExtraction)>,
    pub error: Option<String>,
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
impl ShellMenuState {
    pub(crate) fn load() -> Self {
        let mut enabled = Vec::new();
        for &location in ShellMenuLocation::ALL {
            for action in ShellExtraction::ALL {
                if platform::context_menu_present(location, action) {
                    enabled.push((location, action));
                }
            }
        }
        Self {
            enabled,
            error: None,
        }
    }

    pub(crate) fn enabled(&self, location: ShellMenuLocation, action: ShellExtraction) -> bool {
        self.enabled.contains(&(location, action))
    }
}

/// ZipBox 在 Info.plist 中自行声明的类型。系统按后缀解析时可能给出动态类型或其他应用的声明，
/// 此时回退到这里声明的标识符。
#[cfg(target_os = "macos")]
const DECLARED_TYPES: &[(&str, &str)] = &[("zst", "com.zipbox.archive.zstd")];

pub(crate) struct FormatAssociation {
    pub extension: &'static str,
    pub application: Option<String>,
    pub is_default: bool,
}

pub(crate) struct AssociationState {
    pub registered: bool,
    pub formats: Vec<FormatAssociation>,
    pub error: Option<String>,
    #[cfg(target_os = "macos")]
    pub pending: Option<&'static str>,
}

impl AssociationState {
    pub fn load() -> Self {
        Self {
            registered: platform::is_registered(),
            formats: EXTENSIONS
                .iter()
                .map(|extension| platform::format_status(extension))
                .collect(),
            error: None,
            #[cfg(target_os = "macos")]
            pending: None,
        }
    }

    pub(crate) fn refresh_formats(&mut self) {
        for format in &mut self.formats {
            *format = platform::format_status(format.extension);
        }
    }
}

pub(crate) fn register() -> Result<(), String> {
    platform::register()
}

#[cfg(target_os = "macos")]
pub(crate) use platform::request_default;
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub(crate) use platform::set_context_menu;
#[cfg(target_os = "windows")]
pub(crate) use platform::{open_default_apps, open_with_dialog, set_default};

#[cfg(target_os = "macos")]
mod platform {
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    use std::{fs, io};

    use block2::RcBlock;
    use core_foundation::base::TCFType;
    use core_foundation::bundle::CFBundle;
    use core_foundation::string::CFString;
    use core_foundation::url::{CFURL, CFURLRef};
    use futures_channel::oneshot;
    use gpui_kit::BackgroundExecutor;
    use objc2::{msg_send, rc::Retained, runtime::AnyObject, sel};
    use objc2_app_kit::{NSUpdateDynamicServices, NSWorkspace};
    use objc2_foundation::{NSArray, NSError, NSSet, NSString, NSURL};
    use objc2_uniform_type_identifiers::UTType;

    use super::{
        DECLARED_TYPES, EXTENSIONS, FormatAssociation, ShellExtraction, ShellMenuLocation,
    };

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

    fn workflow_name(location: ShellMenuLocation, action: ShellExtraction) -> String {
        let prefix = match location {
            ShellMenuLocation::QuickActions => "ZipBox 快速操作",
            ShellMenuLocation::Services => "ZipBox",
        };
        format!("{prefix} {}", action.label())
    }

    fn workflow_path(
        services: &Path,
        location: ShellMenuLocation,
        action: ShellExtraction,
    ) -> PathBuf {
        services.join(format!("{}.workflow", workflow_name(location, action)))
    }

    fn workflow_owner(location: ShellMenuLocation, action: ShellExtraction) -> String {
        match location {
            ShellMenuLocation::QuickActions => {
                format!("com.zipbox.app:quick-action:{}", action.flag())
            }
            ShellMenuLocation::Services => format!("com.zipbox.app:{}", action.flag()),
        }
    }

    fn owns_workflow(path: &Path, location: ShellMenuLocation, action: ShellExtraction) -> bool {
        path.symlink_metadata()
            .is_ok_and(|metadata| metadata.is_dir())
            && fs::read_to_string(path.join("Contents/ZipBoxOwner"))
                .is_ok_and(|owner| owner == workflow_owner(location, action))
    }

    pub(super) fn context_menu_present(
        location: ShellMenuLocation,
        action: ShellExtraction,
    ) -> bool {
        dirs::home_dir().is_some_and(|home| {
            let services = home.join("Library/Services");
            owns_workflow(
                &workflow_path(&services, location, action),
                location,
                action,
            )
        })
    }

    fn workflow_info(location: ShellMenuLocation, action: ShellExtraction) -> String {
        let icon = match location {
            ShellMenuLocation::QuickActions => {
                "<key>NSIconName</key><string>NSActionTemplate</string>"
            }
            ShellMenuLocation::Services => "",
        };
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>NSServices</key>
    <array><dict>
        <key>NSMenuItem</key><dict><key>default</key><string>{name}</string></dict>
        {icon}
        <key>NSMessage</key><string>runWorkflowAsService</string>
        <key>NSRequiredContext</key>
        <dict><key>NSApplicationIdentifier</key><string>com.apple.finder</string></dict>
        <key>NSSendFileTypes</key><array>
            <string>public.zip-archive</string>
            <string>org.7-zip.7-zip-archive</string>
            <string>com.rarlab.rar-archive</string>
            <string>public.tar-archive</string>
            <string>org.gnu.gnu-zip-tar-archive</string>
            <string>org.gnu.gnu-zip-archive</string>
            <string>public.bzip2-archive</string>
            <string>org.tukaani.xz-archive</string>
            <string>com.zipbox.archive.zstd</string>
        </array>
    </dict></array>
</dict>
</plist>
"#,
            name = workflow_name(location, action),
        )
    }

    fn write_workflow(
        path: &Path,
        bundle: &str,
        location: ShellMenuLocation,
        action: ShellExtraction,
    ) -> io::Result<()> {
        let command = format!(
            "[ \"$#\" -gt 0 ] || exit 0\nexec /usr/bin/open -n -a '{}' --args {} \"$@\"",
            bundle.replace('\'', "'\"'\"'"),
            action.flag(),
        );
        let command = command
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        let template = include_str!("../packaging/QuickAction.wflow");
        let document = match location {
            ShellMenuLocation::QuickActions => template.to_owned(),
            ShellMenuLocation::Services => template.replace(
                "<key>presentationMode</key><integer>4</integer>",
                "<key>presentationMode</key><integer>9</integer>",
            ),
        }
        .replace("ZIPBOX_COMMAND", &command);
        let contents = path.join("Contents");
        fs::create_dir_all(&contents)?;
        fs::write(contents.join("Info.plist"), workflow_info(location, action))?;
        fs::write(contents.join("document.wflow"), document)?;
        fs::write(
            contents.join("ZipBoxOwner"),
            workflow_owner(location, action),
        )
    }

    fn update_workflow(
        services: &Path,
        location: ShellMenuLocation,
        action: ShellExtraction,
        bundle: Option<&str>,
    ) -> io::Result<()> {
        let path = workflow_path(services, location, action);
        let Some(bundle) = bundle else {
            if owns_workflow(&path, location, action) {
                fs::remove_dir_all(path)?;
            }
            return Ok(());
        };
        match path.symlink_metadata() {
            Ok(_) if owns_workflow(&path, location, action) => return Ok(()),
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("{} 已被占用", workflow_name(location, action)),
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        fs::create_dir_all(services)?;
        let staging = tempfile::tempdir_in(services)?;
        write_workflow(staging.path(), bundle, location, action)?;
        fs::create_dir(&path)?;
        if let Err(error) = fs::rename(staging.path().join("Contents"), path.join("Contents")) {
            let _ = fs::remove_dir(&path);
            return Err(error);
        }
        Ok(())
    }

    type CopyServiceActions = unsafe extern "C" fn() -> *mut NSArray<AnyObject>;
    type UpdateServiceActions = unsafe extern "C" fn(&NSArray<AnyObject>);

    struct FinderPresentation {
        copy: CopyServiceActions,
        save: UpdateServiceActions,
        reset: UpdateServiceActions,
    }

    impl FinderPresentation {
        fn load() -> Result<Self, String> {
            let unavailable = || "此 macOS 版本无法在 ZipBox 中设置 Finder 快速操作。".to_string();
            let appkit =
                CFBundle::bundle_with_identifier(CFString::from_static_string("com.apple.AppKit"))
                    .ok_or_else(unavailable)?;
            let copy = appkit
                .function_pointer_for_name(CFString::from_static_string("_NSCopyServiceActions"));
            let save = appkit
                .function_pointer_for_name(CFString::from_static_string("_NSSaveServiceActions"));
            let reset = appkit
                .function_pointer_for_name(CFString::from_static_string("_NSResetServiceActions"));
            if copy.is_null() || save.is_null() || reset.is_null() {
                return Err(unavailable());
            }
            Ok(unsafe {
                Self {
                    copy: std::mem::transmute::<_, CopyServiceActions>(copy),
                    save: std::mem::transmute::<_, UpdateServiceActions>(save),
                    reset: std::mem::transmute::<_, UpdateServiceActions>(reset),
                }
            })
        }

        fn entry(&self, path: &Path) -> Option<Retained<AnyObject>> {
            let path = canonical(path.to_path_buf());
            let entries = unsafe { Retained::from_raw((self.copy)()) }?;
            entries.to_vec().into_iter().find(|entry| {
                let supported: bool =
                    unsafe { msg_send![&**entry, respondsToSelector: sel!(bundlePath)] };
                if !supported {
                    return false;
                }
                let registered: Option<Retained<NSString>> =
                    unsafe { msg_send![&**entry, bundlePath] };
                registered.is_some_and(|registered| {
                    canonical(PathBuf::from(registered.to_string())) == path
                })
            })
        }

        fn enable(&self, entry: &AnyObject) -> Result<(), String> {
            let supported: bool =
                unsafe { msg_send![entry, respondsToSelector: sel!(setPresentationModes:)] };
            if !supported {
                return Err("此 macOS 版本无法设置快速操作的显示位置。".to_string());
            }
            // Automator's file metadata alone does not enable FinderPreview in the user's menu.
            let modes = NSSet::from_slice(&[&*NSString::from_str("FinderPreview")]);
            let entries = NSArray::from_slice(&[entry]);
            unsafe {
                let _: () = msg_send![entry, setPresentationModes: &*modes];
                (self.save)(&entries);
            }
            Ok(())
        }
    }

    pub(crate) async fn set_context_menu(
        location: ShellMenuLocation,
        action: ShellExtraction,
        enabled: bool,
        executor: &BackgroundExecutor,
    ) -> Result<(), String> {
        let home = dirs::home_dir().ok_or_else(|| "无法读取用户主目录。".to_string())?;
        let bundle = if enabled {
            Some(
                bundle_path()
                    .map_err(|_| "请运行已打包的 ZipBox.app 后开启 Finder 菜单。".to_string())?,
            )
        } else {
            None
        };
        let bundle = bundle
            .as_deref()
            .map(|path| {
                path.to_str()
                    .ok_or_else(|| "应用路径无法表示为文本。".to_string())
            })
            .transpose()?;
        let services = home.join("Library/Services");
        let workflow = workflow_path(&services, location, action);
        let owned = owns_workflow(&workflow, location, action);
        let presentation = match location {
            ShellMenuLocation::QuickActions if enabled => Some(FinderPresentation::load()?),
            ShellMenuLocation::QuickActions if owned => FinderPresentation::load().ok(),
            _ => None,
        };
        let entry_to_reset = if !enabled {
            presentation
                .as_ref()
                .and_then(|presentation| presentation.entry(&workflow))
        } else {
            None
        };

        update_workflow(&services, location, action, bundle)
            .map_err(|error| format!("更新 Finder 菜单失败：{error}"))?;
        if let (Some(presentation), Some(entry)) = (&presentation, entry_to_reset) {
            let entries = NSArray::from_slice(&[&*entry]);
            unsafe { (presentation.reset)(&entries) };
        }
        NSUpdateDynamicServices();
        if enabled && let Some(presentation) = presentation {
            let deadline = Instant::now() + Duration::from_secs(3);
            let result = loop {
                if let Some(entry) = presentation.entry(&workflow) {
                    break presentation.enable(&entry);
                }
                if Instant::now() >= deadline {
                    break Err("Finder 尚未识别新安装的快速操作。".to_string());
                }
                executor.timer(Duration::from_millis(100)).await;
            };
            if let Err(error) = result {
                if !owned {
                    update_workflow(&services, location, action, None)
                        .map_err(|cleanup| format!("{error} 移除快速操作失败：{cleanup}"))?;
                    NSUpdateDynamicServices();
                }
                return Err(error);
            }
        }
        Ok(())
    }

    #[test]
    fn finder_menu_toggles_are_independent_and_preserve_existing_workflows() {
        use ShellExtraction::{Here, InFolder};
        use ShellMenuLocation::{QuickActions, Services};

        let temporary = tempfile::tempdir().unwrap();
        let services = temporary.path().join("Services");
        update_workflow(&services, QuickActions, Here, None).unwrap();
        assert!(!services.exists());
        let unowned = workflow_path(&services, QuickActions, InFolder);
        fs::create_dir_all(&unowned).unwrap();
        fs::write(unowned.join("sentinel"), b"existing workflow").unwrap();
        let bundle = "/Applications/ZipBox's & Tests.app";
        assert_eq!(
            update_workflow(&services, QuickActions, InFolder, Some(bundle))
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists
        );
        update_workflow(&services, QuickActions, InFolder, None).unwrap();
        assert_eq!(
            fs::read(unowned.join("sentinel")).unwrap(),
            b"existing workflow"
        );

        let legacy = services.join("ZipBox 解压到此处.workflow");
        fs::create_dir_all(legacy.join("Contents")).unwrap();
        fs::write(
            legacy.join("Contents/ZipBoxOwner"),
            "com.zipbox.app:--extract-here",
        )
        .unwrap();
        let quick = workflow_path(&services, QuickActions, Here);
        update_workflow(&services, QuickActions, Here, Some(bundle)).unwrap();
        assert!(owns_workflow(&quick, QuickActions, Here));
        assert!(owns_workflow(&legacy, Services, Here));
        let info = fs::read_to_string(quick.join("Contents/Info.plist")).unwrap();
        assert!(info.contains("NSActionTemplate"));
        let document = fs::read_to_string(quick.join("Contents/document.wflow")).unwrap();
        assert!(document.contains("<key>presentationMode</key><integer>4</integer>"));
        assert!(document.contains(Here.flag()));
        assert!(document.contains("'\"'\"'s &amp; Tests.app'"));
        update_workflow(&services, Services, Here, None).unwrap();
        assert!(!legacy.exists());
        assert!(quick.exists());
        update_workflow(&services, Services, InFolder, Some(bundle)).unwrap();
        let folder_service = workflow_path(&services, Services, InFolder);
        let info = fs::read_to_string(folder_service.join("Contents/Info.plist")).unwrap();
        assert!(!info.contains("NSIconName"));
        update_workflow(&services, QuickActions, Here, None).unwrap();
        assert!(!quick.exists());
        assert!(folder_service.exists());
        assert_eq!(
            fs::read(unowned.join("sentinel")).unwrap(),
            b"existing workflow"
        );
    }

    fn canonical(path: PathBuf) -> PathBuf {
        path.canonicalize().unwrap_or(path)
    }

    fn bundle_handles(content_type: &UTType) -> bool {
        let Ok(bundle) = bundle_path() else {
            return false;
        };
        let bundle = canonical(bundle);
        NSWorkspace::sharedWorkspace()
            .URLsForApplicationsToOpenContentType(content_type)
            .to_vec()
            .iter()
            .filter_map(|url| url.path())
            .any(|path| canonical(PathBuf::from(path.to_string())) == bundle)
    }

    // 系统按后缀解析出的类型未必是 ZipBox 声明的类型（可能是动态类型或其他应用的声明），
    // 因此优先采用 ZipBox 已登记能打开的类型，否则回退到自身声明的标识符。
    fn with_content_type<T>(extension: &str, f: impl FnOnce(&UTType) -> T) -> Option<T> {
        let resolved = UTType::typeWithFilenameExtension(&NSString::from_str(extension));
        if let Some(resolved) = resolved.as_ref()
            && bundle_handles(resolved)
        {
            return Some(f(resolved));
        }
        let declared = DECLARED_TYPES
            .iter()
            .find(|(candidate, _)| *candidate == extension)
            .and_then(|(_, identifier)| {
                UTType::typeWithIdentifier(&NSString::from_str(identifier))
            });
        declared.as_deref().or(resolved.as_deref()).map(f)
    }

    pub(super) fn is_registered() -> bool {
        bundle_path().is_ok()
            && EXTENSIONS
                .iter()
                .any(|extension| with_content_type(extension, bundle_handles).unwrap_or(false))
    }

    pub(super) fn register() -> Result<(), String> {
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
        let handler = with_content_type(extension, |content_type| {
            NSWorkspace::sharedWorkspace()
                .URLForApplicationToOpenContentType(content_type)
                .and_then(|url| url.path())
                .map(|path| PathBuf::from(path.to_string()))
        })
        .flatten();
        let is_default = handler
            .as_ref()
            .zip(bundle_path().ok().as_ref())
            .is_some_and(|(handler, bundle)| {
                canonical(handler.clone()) == canonical(bundle.clone())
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
        with_content_type(extension, |content_type| {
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
                    content_type,
                    Some(&completion),
                );
            receiver
        })
        .ok_or_else(|| format!("系统无法识别 .{extension} 文件类型"))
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

    pub(super) fn context_menu_present(
        _location: ShellMenuLocation,
        action: ShellExtraction,
    ) -> bool {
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

    pub(crate) fn set_context_menu(
        _location: ShellMenuLocation,
        action: ShellExtraction,
        enabled: bool,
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
    const IID_OPEN_WITH_LAUNCHER: GUID = GUID::from_u128(0x6A28_3FE2_ECFA_4599_91C4_E809_5713_7B26);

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
                    .open_subkey(
                        "SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\OpenWith",
                    )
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
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod platform {
    use super::FormatAssociation;

    pub(super) fn is_registered() -> bool {
        false
    }

    pub(super) fn register() -> Result<(), String> {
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
    use zipbox_engine::ArchiveFormat;

    use super::EXTENSIONS;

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

    #[cfg(target_os = "macos")]
    #[test]
    fn declared_types_are_present_in_the_macos_bundle() {
        let plist = include_str!("../packaging/Info.plist");
        for (extension, identifier) in super::DECLARED_TYPES {
            assert!(EXTENSIONS.contains(extension), "{extension}");
            assert!(
                plist.contains(&format!("<string>{extension}</string>")),
                "{extension}"
            );
            assert!(
                plist.contains(&format!("<string>{identifier}</string>")),
                "{identifier}"
            );
        }
    }
}
