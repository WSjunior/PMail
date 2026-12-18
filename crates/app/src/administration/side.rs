//! The side panel: the organization administered (a list to pick another when there are several), the sections,
//! and Atualizar.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, anchored, deferred, div, px, rgb,
};

use super::{AdminView, Section};
use crate::icons::icon;
use crate::look;

/// The side panel's width: the mail sidebar's.
const WIDTH: f32 = 232.;

impl AdminView {
    pub(super) fn side_pane(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sections: Vec<AnyElement> = Section::ALL
            .iter()
            .map(|&section| {
                let active = self.section == section;
                look::side_row(SharedString::from(format!("admin-section-{}", section.key())), active)
                    .aria_label(section.title())
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.pick_section(section, window, cx);
                    }))
                    .child(icon(section.icon(), if active { look::BLUE } else { 0x64748b }, 17.))
                    .child(look::row_label(section.title(), active))
                    .into_any_element()
            })
            .collect();
        look::glass_panel(WIDTH)
            .id("admin-side")
            .m(px(10.))
            .child(self.organization_row(cx))
            .child(look::panel_heading("Exchange"))
            .children(sections.into_iter().enumerate().flat_map(|(n, row)| {
                // The directory's accounts stand under their own heading.
                let heading = (n == 3).then(|| look::panel_heading("Active Directory").into_any_element());
                heading.into_iter().chain(std::iter::once(row))
            }))
            .child(div().flex_1())
            .child(
                div().flex().px(px(4.)).pt(px(12.)).child(
                    look::plain_button("admin-refresh", "Atualizar")
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.refresh(cx))),
                ),
            )
    }

    /// The organization administered: its account's name, a button that lists the others when there are several.
    fn organization_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let name = self.account_name();
        let several = self.administered.len() > 1;
        let picker = (several && self.picking_account).then(|| {
            let items = self.administered.iter().map(|(id, name)| {
                let id = *id;
                look::menu_item(SharedString::from(format!("admin-account-{id}")), name.clone())
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.pick_account(id, cx)))
            });
            div().relative().h_0().child(
                deferred(
                    anchored().snap_to_window_with_margin(px(8.)).child(
                        look::menu("admin-account-menu")
                            .children(items)
                            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                                this.picking_account = false;
                                cx.notify();
                            })),
                    ),
                )
                .with_priority(1),
            )
        });
        div()
            .flex()
            .flex_col()
            .px(px(6.))
            .pb(px(4.))
            .child(
                div()
                    .id("admin-account")
                    .test_support()
                    .aria_label(name.clone())
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(6.))
                    .py(px(6.))
                    .rounded(px(10.))
                    .when(several, |row| {
                        row.cursor_pointer()
                            .hover(|row| row.bg(look::white(0.6)))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.picking_account = !this.picking_account;
                                cx.notify();
                            }))
                    })
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(px(30.))
                            .rounded(px(9.))
                            .bg(rgb(0x1e293b))
                            .child(icon("shield", 0xffffff, 17.)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(13.5))
                                    .child(name),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(rgb(look::MUTED))
                                    .child("Administração"),
                            ),
                    )
                    .when(several, |row| row.child(icon("chevron", look::MUTED, 12.))),
            )
            .children(picker)
            .into_any_element()
    }
}
