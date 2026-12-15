use super::*;
use crate::platform::{ShellExtraction, ShellMenuAction, ShellMenuLocation, ShellMenuState};

fn configuration_nav_item(
    id: &'static str,
    label: &str,
    icon: AppIcon,
    selected: bool,
    palette: Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    h_flex()
        .id(id)
        .role(Role::Button)
        .aria_label(label.to_owned())
        .aria_selected(selected)
        .h(px(30.0))
        .w_full()
        .flex_shrink_0()
        .px(px(8.0))
        .gap(px(8.0))
        .items_center()
        .rounded_full()
        .text_size(px(TEXT_BODY))
        .text_color(if selected {
            palette.control_foreground
        } else {
            palette.text
        })
        .when(!selected, |this| {
            this.hover(move |style| style.bg(palette.hover))
                .active(move |style| style.bg(palette.selected))
        })
        .focusable()
        .tab_stop(true)
        .focus_visible(move |style| style.bg(palette.selected))
        .cursor_pointer()
        .on_click(on_click)
        .child(Icon::new(icon).size(px(16.0)).text_color(if selected {
            palette.control_foreground
        } else {
            palette.secondary
        }))
        .child(label.to_string())
}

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
                zipbox_i18n::tr("通用"),
                "configuration-general-scroll",
                self.render_settings_content(window, cx),
            ),
            ConfigurationPage::Associations(state) => (
                zipbox_i18n::tr("文件关联"),
                "configuration-associations-scroll",
                self.render_associations_content(state, cx),
            ),
            ConfigurationPage::ShellMenu(state) => (
                zipbox_i18n::tr("右键菜单"),
                "configuration-shell-menu-scroll",
                self.render_shell_menu_content(state, cx),
            ),
        };
        let general = matches!(page, ConfigurationPage::General);
        let associations = matches!(page, ConfigurationPage::Associations(_));
        let selected_index = match page {
            ConfigurationPage::General => 0.0,
            ConfigurationPage::Associations(_) => 1.0,
            ConfigurationPage::ShellMenu(_) => 2.0,
        };
        let selected_offset = if cx.reduce_motion() {
            selected_index
        } else {
            spring(
                "configuration-nav-highlight",
                selected_index,
                morph_spring(),
                window,
                cx,
            )
            .clamp(0.0, 2.0)
        };
        let navigation = v_flex()
            .relative()
            .w(px(148.0))
            .h_full()
            .flex_shrink_0()
            .px(px(8.0))
            .py(px(12.0))
            .gap(px(2.0))
            .bg(palette.sidebar)
            .border_r_1()
            .border_color(palette.separator)
            .child(
                div()
                    .absolute()
                    .left(px(8.0))
                    .right(px(8.0))
                    .top(px(12.0 + 32.0 * selected_offset))
                    .h(px(30.0))
                    .rounded_full()
                    .bg(palette.control),
            )
            .child(configuration_nav_item(
                "configuration-general",
                zipbox_i18n::tr("通用"),
                AppIcon::Settings,
                general,
                palette,
                cx.listener(|this, _, window, cx| this.open_settings(window, cx)),
            ))
            .child(configuration_nav_item(
                "configuration-associations",
                zipbox_i18n::tr("文件关联"),
                AppIcon::FileArchive,
                associations,
                palette,
                cx.listener(|this, _, window, cx| this.open_associations(window, cx)),
            ));
        let navigation = navigation.when(!ShellMenuLocation::ALL.is_empty(), |navigation| {
            navigation.child(configuration_nav_item(
                "configuration-shell-menu",
                zipbox_i18n::tr("右键菜单"),
                AppIcon::Ellipsis,
                matches!(page, ConfigurationPage::ShellMenu(_)),
                palette,
                cx.listener(|this, _, _, cx| this.open_shell_menu(cx)),
            ))
        });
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
                    .bg(if palette.dark {
                        palette.background
                    } else {
                        palette.toolbar
                    })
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
            let (id, title, help) = location.section();
            let mut rows = v_flex().id(id);
            for action in ShellMenuAction::ALL {
                let (id, description) = match action {
                    ShellMenuAction::Extract(ShellExtraction::Here) => (
                        "extract-here",
                        zipbox_i18n::tr("将内容解压到压缩包所在的目录。"),
                    ),
                    ShellMenuAction::Extract(ShellExtraction::InFolder) => (
                        "extract-to-folder",
                        zipbox_i18n::tr("在压缩包旁创建同名文件夹。"),
                    ),
                    ShellMenuAction::CompressZip => (
                        "compress-zip",
                        zipbox_i18n::tr("在首个选中项目所在的目录创建 ZIP 压缩包。"),
                    ),
                    ShellMenuAction::Compress7z => (
                        "compress-7z",
                        zipbox_i18n::tr("在首个选中项目所在的目录创建 7z 压缩包。"),
                    ),
                    ShellMenuAction::Compress => (
                        "compress",
                        zipbox_i18n::tr("选择压缩格式、保存位置和其他选项。"),
                    ),
                };
                rows = rows.child(toggle_row(
                    id,
                    action.label(),
                    description,
                    state.enabled(location, action),
                    self.shell_menu_busy,
                    palette,
                    cx.listener(move |this, enabled, _, cx| {
                        this.set_shell_menu_action(location, action, *enabled, cx)
                    }),
                ));
            }
            let rows = rows.when_some(help, |rows, message| {
                rows.child(form_message(message, palette.secondary))
            });
            content = content.child(settings_section(title, rows, palette));
        }
        content.into_any_element()
    }
}
