//! The sidebar: a glass panel off the window's edge with Favoritos, Contas and the account's own Pastas.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, ClickEvent, Context, Div, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div, px, rgb,
};

use super::{MailWindow, SIDEBAR};
use crate::icons::icon;
use crate::look;
use crate::source::{Folder, Place};

impl MailWindow {
    pub(super) fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let home = &self.home;
        let unread = |account: Option<&str>| {
            home.iter()
                .filter(|m| m.unread && account.is_none_or(|a| m.account == a))
                .count()
        };
        let favourites: Vec<AnyElement> = vec![
            self.item(
                "inbox",
                &Place::Inbox,
                "Entrada unificada",
                Mark::Icon("inbox", look::BLUE),
                unread(None),
                cx,
            ),
            self.item(
                "vip",
                &Place::Vip,
                "VIPs",
                Mark::Icon("star", look::GOLD),
                home.iter().filter(|m| m.vip).count(),
                cx,
            ),
            self.item(
                "flagged",
                &Place::Flagged,
                "Sinalizados",
                Mark::Icon("flag", look::ORANGE),
                home.iter().filter(|m| m.flagged).count(),
                cx,
            ),
            self.item("sent", &Place::Sent, "Enviados", Mark::Icon("send", 0x64748b), 0, cx),
            self.item(
                "archive",
                &Place::Archive,
                "Arquivo",
                Mark::Icon("archive", 0x64748b),
                0,
                cx,
            ),
            self.item("trash", &Place::Trash, "Lixeira", Mark::Icon("trash", 0x64748b), 0, cx),
        ];
        let accounts: Vec<AnyElement> = self
            .accounts
            .iter()
            .map(|name| {
                let place = Place::Account(name.clone());
                self.item(
                    &format!("account-{name}"),
                    &place,
                    name,
                    Mark::Dot(look::account_dot(name)),
                    unread(Some(name)),
                    cx,
                )
            })
            .collect();
        div()
            .id("sidebar")
            .flex()
            .flex_col()
            .flex_none()
            .w(px(SIDEBAR))
            .m(px(10.))
            .px(px(10.))
            .py(px(14.))
            .gap(px(2.))
            .rounded(px(18.))
            .bg(look::white(0.58))
            .border_1()
            .border_color(look::white(0.8))
            .shadow(vec![look::shadow(8., 24., -10., 0x1e3c8247)])
            .overflow_y_scroll()
            .child(look::heading("Favoritos").px(px(10.)).pt(px(10.)).pb(px(6.)))
            .children(favourites)
            .child(section("Calendário"))
            .child(self.item(
                "calendar",
                &Place::Calendar,
                "Calendário",
                Mark::Icon("calendar", look::BLUE),
                0,
                cx,
            ))
            .child(section("Contas"))
            .children(accounts)
            .when(!self.folders.is_empty(), |side| {
                side.child(section("Pastas")).children(self.folder_rows(cx))
            })
    }

    fn item(
        &self,
        key: &str,
        place: &Place,
        label: &str,
        mark: Mark,
        count: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = &self.inbox.place == place;
        let place = place.clone();
        side_row(SharedString::from(format!("box-{key}")), active)
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.go(place.clone(), cx)))
            .child(match mark {
                Mark::Icon(name, ink) => icon(name, ink, 17.).into_any_element(),
                Mark::Dot(color) => div()
                    .size(px(9.))
                    .mx(px(4.))
                    .rounded(px(3.))
                    .bg(rgb(color))
                    .into_any_element(),
            })
            .child(label_text(label, active))
            .when(count > 0, |row| row.child(count_text(count)))
            .into_any_element()
    }

    /// The account's folders, a subfolder only while every folder above it is open.
    fn folder_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        let mut path: Vec<&Folder> = Vec::new();
        for (i, folder) in self.folders.iter().enumerate() {
            path.truncate(folder.depth as usize);
            let shown = path.iter().all(|f| self.open_folders.contains(&f.id));
            let holds = self.folders.get(i + 1).is_some_and(|next| next.depth > folder.depth);
            if shown {
                // A closed folder counts its subfolders' unread mail too, as Thunderbird's folder pane does.
                let mut count = folder.unread;
                if holds && !self.open_folders.contains(&folder.id) {
                    count += self.folders[i + 1..]
                        .iter()
                        .take_while(|f| f.depth > folder.depth)
                        .map(|f| f.unread)
                        .sum::<u32>();
                }
                rows.push(self.folder_row(folder, holds, count, cx));
            }
            path.push(folder);
        }
        rows
    }

    fn folder_row(&self, folder: &Folder, holds: bool, unread: u32, cx: &mut Context<Self>) -> AnyElement {
        let place = Place::Folder(folder.id.clone());
        let active = self.inbox.place == place;
        let open = self.open_folders.contains(&folder.id);
        let id = folder.id.clone();
        let toggle = div()
            .id(SharedString::from(format!("folder-toggle-{}", folder.id)))
            .w(px(14.))
            .flex()
            .justify_center()
            .when(holds, |t| {
                t.cursor_pointer()
                    .child(
                        div()
                            .when(!open, |d| d.child(icon("right", look::MUTED, 11.)))
                            .when(open, |d| d.child(icon("chevron", look::MUTED, 12.))),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        if let Some(i) = this.open_folders.iter().position(|f| f == &id) {
                            this.open_folders.remove(i);
                        } else {
                            this.open_folders.push(id.clone());
                        }
                        cx.notify();
                    }))
            });
        #[expect(clippy::cast_precision_loss, reason = "folder depth is small")]
        let indent = folder.depth as f32 * 16.;
        side_row(SharedString::from(format!("folder-{}", folder.id)), active)
            .pl(px(indent))
            .gap(px(6.))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.go(place.clone(), cx)))
            .child(toggle)
            .child(icon("folder", 0x64748b, 17.))
            .child(label_text(&folder.name, active))
            .when(unread > 0, |row| row.child(count_text(unread as usize)))
            .into_any_element()
    }
}

/// What stands before a sidebar row's name.
#[derive(Clone, Copy)]
enum Mark {
    Icon(&'static str, u32),
    /// An account's colour.
    Dot(u32),
}

fn section(title: &'static str) -> Div {
    look::heading(title).px(px(10.)).pt(px(14.)).pb(px(6.))
}

fn side_row(id: SharedString, active: bool) -> gpui_kit::base::ObservedElement<gpui_kit::Stateful<Div>> {
    div()
        .id(id.clone())
        .test_support()
        .aria_label(id)
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(10.))
        .py(px(7.))
        .rounded(px(10.))
        .cursor_pointer()
        .when(active, |row| {
            row.bg(look::white(0.92)).shadow(vec![
                look::shadow(1., 2., 0., 0x0000000d),
                look::shadow(6., 16., -8., 0x1e46a059),
            ])
        })
        .when(!active, |row| row.hover(|row| row.bg(look::white(0.6))))
}

fn label_text(label: &str, active: bool) -> impl IntoElement {
    div()
        .flex_1()
        .min_w_0()
        .truncate()
        .text_size(px(13.5))
        .font_weight(if active { FontWeight::MEDIUM } else { FontWeight::NORMAL })
        .child(label.to_owned())
}

fn count_text(count: usize) -> impl IntoElement {
    div()
        .font_family(look::MONO)
        .text_size(px(11.5))
        .text_color(rgb(look::MUTED))
        .child(count.to_string())
}
