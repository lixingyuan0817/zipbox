use super::*;
use crate::platform::{AssociationState, SUPPORTS_FILE_ASSOCIATIONS, default_apps_hint};

impl ZipBoxApp {
    pub(super) fn render_associations_content(
        &self,
        state: &AssociationState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = self.palette;
        let registered = state.registered;
        let pending = state.pending.is_some();
        let registration = v_flex().gap(px(12.0)).child(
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
                                palette.warning_text
                            }),
                        )
                        .child(div().font_medium().child(if registered {
                            zipbox_i18n::tr("文件格式已登记")
                        } else {
                            zipbox_i18n::tr("文件格式尚未登记")
                        })),
                )
                .when(SUPPORTS_FILE_ASSOCIATIONS, |this| {
                    this.child(
                        kit_button("association-register")
                            .ghost()
                            .small()
                            .label(if registered {
                                zipbox_i18n::tr("刷新")
                            } else {
                                zipbox_i18n::tr("登记格式")
                            })
                            .disabled(pending)
                            .on_click(cx.listener(|this, _, _, cx| this.repair_associations(cx))),
                    )
                }),
        );
        let registration =
            registration.when_some(default_apps_hint().filter(|_| registered), |this, hint| {
                this.child(
                    div()
                        .text_size(px(TEXT_CAPTION))
                        .text_color(palette.secondary)
                        .child(hint),
                )
                .child(
                    h_flex().gap(px(8.0)).items_center().justify_end().child(
                        kit_button("association-system-settings")
                            .primary()
                            .small()
                            .label(zipbox_i18n::tr("打开系统默认应用"))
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
                    .text_size(px(TEXT_CAPTION))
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
                    .text_size(px(TEXT_CAPTION))
                    .text_color(palette.secondary)
                    .child(div().w(px(72.0)).child(zipbox_i18n::tr("后缀")))
                    .child(div().flex_1().child(zipbox_i18n::tr("当前默认应用"))),
            )
            .children(state.formats.iter().map(|format| {
                let extension = format.extension;
                let application = format
                    .application
                    .clone()
                    .unwrap_or_else(|| zipbox_i18n::tr("未设置").to_string());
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
                            .text_size(px(TEXT_CAPTION))
                            .text_color(palette.secondary)
                            .tooltip({
                                let application = application.clone();
                                move |window, cx| {
                                    Tooltip::new(application.clone()).build(window, cx)
                                }
                            })
                            .child(application),
                    );
                let setting = state.pending == Some(extension);
                row.when(SUPPORTS_FILE_ASSOCIATIONS, |row| {
                    row.child(
                        h_flex()
                            .w(px(104.0))
                            .flex_shrink_0()
                            .justify_end()
                            .items_center()
                            .when(format.is_default, |this| {
                                this.gap(px(4.0))
                                    .text_size(px(TEXT_CAPTION))
                                    .text_color(palette.secondary)
                                    .child(
                                        Icon::new(AppIcon::Check)
                                            .size(px(12.0))
                                            .text_color(palette.success),
                                    )
                                    .child(zipbox_i18n::tr("已设为默认"))
                            })
                            .when(!format.is_default, |this| {
                                this.child(
                                    kit_button(ElementId::Name(SharedString::from(format!(
                                        "association-set-default-{extension}"
                                    ))))
                                    .ghost()
                                    .small()
                                    .h(px(28.0))
                                    .label(if setting {
                                        zipbox_i18n::tr("等待系统确认…")
                                    } else {
                                        zipbox_i18n::tr("设为默认")
                                    })
                                    .accessibility_label(if setting {
                                        zipbox_i18n::tf(
                                            "等待系统确认 .{} 的默认应用",
                                            &[&(extension).to_string()[..]],
                                        )
                                    } else {
                                        zipbox_i18n::tf(
                                            "将 ZipBox 设为 .{} 的默认应用",
                                            &[&(extension).to_string()[..]],
                                        )
                                    })
                                    .disabled(pending)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.set_default_association(extension, window, cx)
                                    })),
                                )
                            }),
                    )
                })
            }));
        v_flex()
            .gap(px(20.0))
            .pt(px(4.0))
            .child(settings_section(
                zipbox_i18n::tr("默认打开方式"),
                registration,
                palette,
            ))
            .child(settings_section(
                zipbox_i18n::tr("支持的压缩格式"),
                formats,
                palette,
            ))
            .into_any_element()
    }
}
