use super::*;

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
        let general = matches!(page, ConfigurationPage::General);
        let content = match page {
            ConfigurationPage::General => self.render_settings_content(window, cx),
            ConfigurationPage::Associations(state) => self.render_associations_content(state, cx),
        };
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
                Button::new("configuration-general")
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
                Button::new("configuration-associations")
                    .ghost()
                    .w_full()
                    .h(px(36.0))
                    .justify_start()
                    .label("文件关联")
                    .icon(Icon::new(AppIcon::FileArchive).size(px(16.0)))
                    .selected(!general)
                    .toggled(!general)
                    .on_click(
                        cx.listener(|this, _, window, cx| this.open_associations(window, cx)),
                    ),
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
                            .child(if general { "通用" } else { "文件关联" }),
                    )
                    .child(
                        div()
                            .id(if general {
                                "configuration-general-scroll"
                            } else {
                                "configuration-associations-scroll"
                            })
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .px(px(24.0))
                            .pb(px(24.0))
                            .child(content),
                    ),
            )
    }
}
