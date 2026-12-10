use super::*;
#[cfg(any(target_os = "macos", target_os = "windows"))]
use crate::associations::{ShellExtraction, ShellMenuLocation, ShellMenuState};

impl ZipBoxApp {
    pub(super) fn render_configuration_workspace(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let palette = self.palette;
        let page = self
            .configuration
            .as_ref()
            .expect("configuration window state");
        let (title, scroll_id, content) = match page {
            ConfigurationPage::General => (
                "通用",
                "configuration-general-scroll",
                self.render_settings_content(window, cx),
            ),
            ConfigurationPage::Associations(state) => (
                "文件关联",
                "configuration-associations-scroll",
                self.render_associations_content(state, cx),
            ),
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            ConfigurationPage::ShellMenu(state) => (
                "右键菜单",
                "configuration-shell-menu-scroll",
                self.render_shell_menu_content(state, cx),
            ),
        };
        let general = matches!(page, ConfigurationPage::General);
        let associations = matches!(page, ConfigurationPage::Associations(_));
        let navigation = v_flex()
            .w(px(144.0))
            .h_full()
            .flex_shrink_0()
            .px(px(12.0))
            .py(px(16.0))
            .gap(px(4.0))
            .bg(palette.sidebar)
            .border_r_1()
            .border_color(palette.separator)
            .child(
                kit_button("configuration-general")
                    .ghost()
                    .w_full()
                    .h(px(36.0))
                    .justify_start()
                    .label("通用")
                    .icon(Icon::new(AppIcon::Settings).size(px(16.0)))
                    .selected(general)
                    .toggled(general)
                    .on_click(cx.listener(|this, _, window, cx| this.open_settings(window, cx))),
            )
            .child(
                kit_button("configuration-associations")
                    .ghost()
                    .w_full()
                    .h(px(36.0))
                    .justify_start()
                    .label("文件关联")
                    .icon(Icon::new(AppIcon::FileArchive).size(px(16.0)))
                    .selected(associations)
                    .toggled(associations)
                    .on_click(
                        cx.listener(|this, _, window, cx| this.open_associations(window, cx)),
                    ),
            );
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        let navigation = navigation.child(
            kit_button("configuration-shell-menu")
                .ghost()
                .w_full()
                .h(px(36.0))
                .justify_start()
                .label("右键菜单")
                .icon(Icon::new(AppIcon::Ellipsis).size(px(16.0)))
                .selected(matches!(page, ConfigurationPage::ShellMenu(_)))
                .toggled(matches!(page, ConfigurationPage::ShellMenu(_)))
                .on_click(cx.listener(|this, _, _, cx| this.open_shell_menu(cx))),
        );
        h_flex()
            .flex_1()
            .min_h_0()
            .items_stretch()
            .child(navigation)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .bg(palette.background)
                    .child(
                        div()
                            .flex_shrink_0()
                            .px(px(24.0))
                            .pt(px(20.0))
                            .pb(px(16.0))
                            .text_size(px(TEXT_TITLE))
                            .font_medium()
                            .child(title),
                    )
                    .child(
                        div()
                            .id(scroll_id)
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .px(px(24.0))
                            .pb(px(24.0))
                            .child(content),
                    ),
            )
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn render_shell_menu_content(
        &self,
        state: &ShellMenuState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = self.palette;
        let mut content = v_flex()
            .gap(px(20.0))
            .pt(px(4.0))
            .when_some(state.error.as_deref(), |this, error| {
                this.child(field_error("shell-menu-error", error, palette))
            });
        for &location in ShellMenuLocation::ALL {
            let (id, title) = match location {
                #[cfg(target_os = "macos")]
                ShellMenuLocation::QuickActions => {
                    ("shell-menu-finder-quick-actions", "Finder 快速操作")
                }
                #[cfg(target_os = "macos")]
                ShellMenuLocation::Services => ("shell-menu-finder-services", "Finder 服务"),
                #[cfg(target_os = "windows")]
                ShellMenuLocation::Explorer => ("shell-menu-explorer", "资源管理器"),
            };
            let mut rows = v_flex().id(id);
            for action in ShellExtraction::ALL {
                let (id, description) = match action {
                    ShellExtraction::Here => ("extract-here", "将内容解压到压缩包所在的目录。"),
                    ShellExtraction::InFolder => {
                        ("extract-to-folder", "在压缩包旁创建同名文件夹。")
                    }
                };
                rows = rows.child(toggle_row(
                    id,
                    action.label(),
                    description,
                    state.enabled(location, action),
                    self.shell_menu_busy,
                    palette,
                    cx.listener(move |this, enabled, _, cx| {
                        this.set_shell_extraction(location, action, *enabled, cx)
                    }),
                ));
            }
            #[cfg(target_os = "windows")]
            let rows = rows.child(form_message(
                "Windows 11 可在「显示更多选项」中查看。",
                palette.secondary,
            ));
            content = content.child(settings_section(title, rows, palette));
        }
        content.into_any_element()
    }
}
