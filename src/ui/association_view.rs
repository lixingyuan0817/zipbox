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
        let registration = v_flex()
            .gap(px(12.0))
            .child(
                h_flex()
                    .gap(px(12.0))
                    .items_center()
                    .child(
                        h_flex()
                            .id("association-registration-status")
                            .role(Role::Status)
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                Icon::new(if registered {
                                    AppIcon::Check
                                } else {
                                    AppIcon::CircleAlert
                                })
                                .size(px(16.0))
                                .text_color(if registered {
                                    palette.success
                                } else {
                                    palette.warning
                                }),
                            )
                            .child(div().font_medium().child(if registered {
                                "文件格式已登记"
                            } else {
                                "文件格式尚未登记"
                            })),
                    )
                    .when(
                        cfg!(any(target_os = "macos", target_os = "windows")),
                        |this| {
                            this.child(
                                Button::new("association-register")
                                    .ghost()
                                    .small()
                                    .label(if registered {
                                        "刷新"
                                    } else {
                                        "登记格式"
                                    })
                                    .disabled(pending)
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.repair_associations(cx)),
                                    ),
                            )
                        },
                    ),
            )
            .when_some(state.registration.as_ref().err(), |this, error| {
                this.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(palette.secondary)
                        .child(error.clone()),
                )
            });
        #[cfg(target_os = "windows")]
        let registration = registration.when(registered, |this| {
            this.child(
                div()
                    .text_size(px(12.0))
                    .text_color(palette.secondary)
                    .child("首次启动会自动尝试关联。需要 Windows 确认时，请选择 ZipBox 并点击「始终」。"),
            )
            .child(
                h_flex()
                    .gap(px(8.0))
                    .items_center()
                    .justify_end()
                    .child(
                        Button::new("association-system-settings")
                            .primary()
                            .small()
                            .label("打开系统默认应用")
                            .on_click(cx.listener(|this, _, _, cx| this.open_default_apps(cx))),
                    ),
            )
        });
        let registration = registration.when_some(state.error.as_ref(), |this, message| {
            this.child(
                h_flex()
                    .id("association-action-status")
                    .role(Role::Status)
                    .gap(px(8.0))
                    .items_start()
                    .text_size(px(12.0))
                    .text_color(palette.secondary)
                    .child(
                        Icon::new(AppIcon::CircleAlert)
                            .size(px(14.0))
                            .text_color(palette.warning),
                    )
                    .child(div().min_w_0().child(message.clone())),
            )
        });
        let formats = v_flex()
            .child(
                h_flex()
                    .items_center()
                    .h(px(24.0))
                    .gap(px(8.0))
                    .text_size(px(12.0))
                    .text_color(palette.secondary)
                    .child(div().w(px(72.0)).child("后缀"))
                    .child(div().flex_1().child("当前默认应用")),
            )
            .children(state.formats.iter().map(|format| {
                let extension = format.extension;
                let application = format
                    .application
                    .clone()
                    .unwrap_or_else(|| "未设置".to_string());
                let row = h_flex()
                    .h(px(36.0))
                    .items_center()
                    .gap(px(8.0))
                    .border_t_1()
                    .border_color(palette.separator)
                    .child(
                        div()
                            .w(px(72.0))
                            .flex_shrink_0()
                            .font_medium()
                            .child(format!(".{extension}")),
                    )
                    .child(
                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "association-application-{extension}"
                            ))))
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.0))
                            .text_color(palette.secondary)
                            .tooltip({
                                let application = application.clone();
                                move |window, cx| {
                                    Tooltip::new(application.clone()).build(window, cx)
                                }
                            })
                            .child(application),
                    );
                #[cfg(any(target_os = "macos", target_os = "windows"))]
                let row = row.when(registered, |this| {
                    #[cfg(target_os = "macos")]
                    let setting = state.pending == Some(extension);
                    #[cfg(target_os = "windows")]
                    let setting = false;
                    this.child(
                        h_flex()
                            .w(px(104.0))
                            .flex_shrink_0()
                            .justify_end()
                            .items_center()
                            .when(format.is_default, |this| {
                                this.gap(px(4.0))
                                    .text_size(px(12.0))
                                    .text_color(palette.secondary)
                                    .child(
                                        Icon::new(AppIcon::Check)
                                            .size(px(12.0))
                                            .text_color(palette.success),
                                    )
                                    .child("已设为默认")
                            })
                            .when(!format.is_default, |this| {
                                this.child(
                                    Button::new(ElementId::Name(SharedString::from(format!(
                                        "association-set-default-{extension}"
                                    ))))
                                    .ghost()
                                    .small()
                                    .h(px(28.0))
                                    .label(if setting {
                                        "等待系统确认…"
                                    } else {
                                        "设为默认"
                                    })
                                    .accessibility_label(if setting {
                                        format!("等待系统确认 .{extension} 的默认应用")
                                    } else {
                                        format!("将 ZipBox 设为 .{extension} 的默认应用")
                                    })
                                    .disabled(pending)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.set_default_association(extension, window, cx)
                                    })),
                                )
                            }),
                    )
                });
                row
            }));
        v_flex()
            .gap(px(20.0))
            .pt(px(4.0))
            .child(settings_section("默认打开方式", registration, palette))
            .child(settings_section("支持的压缩格式", formats, palette))
            .into_any_element()
    }
}
