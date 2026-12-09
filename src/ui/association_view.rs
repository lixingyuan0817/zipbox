use super::*;
use crate::associations::AssociationState;

impl ZipBoxApp {
    pub(super) fn render_associations_content(
        &self,
        state: &AssociationState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = self.palette;
        let registered = state.registration.is_ok();
        #[cfg(target_os = "macos")]
        let pending = state.pending.is_some();
        #[cfg(not(target_os = "macos"))]
        let pending = false;
        let body = v_flex()
            .gap(px(14.0))
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(palette.secondary)
                    .child("ZipBox 启动时登记支持的压缩格式。将 ZipBox 设为默认应用后，双击对应文件即可打开压缩包查看窗口。"),
            )
            .child(
                h_flex()
                    .gap(px(10.0))
                    .items_center()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(4.0))
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(Icon::new(if registered { AppIcon::Check } else { AppIcon::CircleAlert })
                                        .size(px(15.0))
                                        .text_color(if registered { palette.success } else { palette.warning }))
                                    .child(div().font_medium().child(if registered { "文件格式已登记" } else { "文件格式尚未登记" })),
                            )
                            .when_some(state.registration.as_ref().err(), |this, error| {
                                this.child(div().text_size(px(12.0)).text_color(palette.secondary).child(error.clone()))
                            }),
                    )
                    .child(
                        Button::new("association-register")
                            .outline()
                            .small()
                            .label(if registered { "重新登记 / 刷新" } else { "登记格式" })
                            .disabled(pending)
                            .on_click(cx.listener(|this, _, _, cx| this.repair_associations(cx))),
                    ),
            );
        #[cfg(target_os = "windows")]
        let body = body.child(
            h_flex()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .flex_1()
                        .text_size(px(12.0))
                        .text_color(palette.secondary)
                        .child("在 Windows 默认应用中选择 ZipBox，并设置需要关联的后缀。"),
                )
                .child(
                    Button::new("association-system-settings")
                        .primary()
                        .small()
                        .label("打开系统默认应用")
                        .disabled(!registered)
                        .on_click(cx.listener(|this, _, _, cx| this.open_default_apps(cx))),
                ),
        );
        let body = body
            .when_some(state.error.as_ref(), |this, error| {
                this.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(palette.danger)
                        .child(error.clone()),
                )
            })
            .child(
                v_flex()
                    .gap(px(2.0))
                    .child(
                        h_flex()
                            .items_center()
                            .h(px(26.0))
                            .px(px(4.0))
                            .text_size(px(11.0))
                            .text_color(palette.tertiary)
                            .child(div().w(px(82.0)).child("后缀"))
                            .child(div().flex_1().child("当前默认应用")),
                    )
                    .children(state.formats.iter().map(|format| {
                        let extension = format.extension;
                        let row = h_flex()
                            .h(px(36.0))
                            .items_center()
                            .px(px(4.0))
                            .gap(px(8.0))
                            .border_t_1()
                            .border_color(palette.separator)
                            .child(
                                div()
                                    .w(px(74.0))
                                    .flex_shrink_0()
                                    .font_medium()
                                    .child(format!(".{extension}")),
                            )
                            .child(
                                h_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_center()
                                    .gap(px(5.0))
                                    .when(format.is_default, |this| {
                                        this.child(
                                            Icon::new(AppIcon::Check)
                                                .size(px(12.0))
                                                .text_color(palette.success),
                                        )
                                    })
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(12.0))
                                            .text_color(palette.secondary)
                                            .child(
                                                format
                                                    .application
                                                    .clone()
                                                    .unwrap_or_else(|| "未设置".to_string()),
                                            ),
                                    ),
                            );
                        #[cfg(target_os = "macos")]
                        let row = row.child(
                            Button::new(ElementId::Name(SharedString::from(format!(
                                "association-{extension}"
                            ))))
                            .outline()
                            .small()
                            .h(px(26.0))
                            .label(if state.pending == Some(extension) {
                                "设置中…"
                            } else if format.is_default {
                                "已设为默认"
                            } else {
                                "设为默认"
                            })
                            .disabled(!registered || pending || format.is_default)
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.set_default_association(extension, window, cx)
                                },
                            )),
                        );
                        row
                    })),
            );
        body.into_any_element()
    }

    pub(super) fn render_associations_modal(
        &self,
        state: &AssociationState,
        viewport_h: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = self.palette;
        let body = self.render_associations_content(state, cx);
        let footer = h_flex()
            .w_full()
            .justify_between()
            .child(
                Button::new("association-back")
                    .ghost()
                    .label("返回设置")
                    .on_click(cx.listener(|this, _, window, cx| this.open_settings(window, cx))),
            )
            .child(
                Button::new("association-done")
                    .primary()
                    .label("完成")
                    .on_click(cx.listener(|this, _, window, cx| this.close_modal(window, cx))),
            );
        modal_shell(
            palette,
            !cx.reduce_motion(),
            viewport_h,
            DialogSpec {
                width: 620.0,
                title: "文件关联",
                subtitle: None,
            },
            body,
            footer,
            cx.listener(|this, _, window, cx| this.close_modal(window, cx)),
        )
        .into_any_element()
    }
}
