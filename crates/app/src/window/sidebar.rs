//! The sidebar: a glass panel off the window's edge with Favoritos, Contas and the account's own Pastas.

use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, ClickEvent, Context, Div, FontWeight, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, anchored,
    deferred, div, px, rgb,
};

use super::{FolderEdit, MailWindow, SIDEBAR};
use crate::icons::icon;
use crate::look;
use crate::settings::Pane;
use crate::source::{Folder, Place};

impl MailWindow {
    #[expect(clippy::too_many_lines, reason = "the sidebar reads top to bottom as it is drawn")]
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
                    &self.account_label(name),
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
            .child(section_with(
                "Contas",
                header_button("account-edit", "gear", "Configurações de contas").on_click(
                    cx.listener(|this, _: &ClickEvent, window, cx| this.open_settings(Pane::Account, window, cx)),
                ),
            ))
            .children(accounts)
            .child(section_with(
                "Pastas",
                header_button("folder-new", "plus", "Nova pasta").on_click(
                    cx.listener(|this, _: &ClickEvent, window, cx| this.edit_folder(FolderEdit::New(None), window, cx)),
                ),
            ))
            .children(self.folder_rows(cx))
            .when(self.folder_edit == Some(FolderEdit::New(None)), |side| {
                side.child(self.name_row(0))
            })
    }

    /// The field where a folder's name is typed: Enter saves, Esc gives up.
    fn name_row(&self, depth: u32) -> AnyElement {
        #[expect(clippy::cast_precision_loss, reason = "folder depth is small")]
        let indent = depth as f32 * 16. + 34.;
        div()
            .key_context("FolderName")
            .flex()
            .items_center()
            .pl(px(indent))
            .pr(px(8.))
            .py(px(3.))
            .child(
                div()
                    .flex_1()
                    .px(px(8.))
                    .rounded(px(8.))
                    .bg(rgb(0xffffff))
                    .border_1()
                    .border_color(rgb(look::BLUE))
                    .child(Input::new(&self.folder_name).id("folder-name").appearance(false)),
            )
            .into_any_element()
    }

    /// A folder's menu, as Thunderbird's folder pane offers it, and the question before deleting.
    fn folder_menu_view(&self, folder: &Folder, cx: &mut Context<Self>) -> AnyElement {
        let (new_id, rename_id, delete_id, gone) = (
            folder.id.clone(),
            folder.id.clone(),
            folder.id.clone(),
            folder.id.clone(),
        );
        let menu = if self.folder_asking {
            look::menu("folder-menu")
                .w(px(240.))
                .p(px(12.))
                .gap(px(10.))
                .child(div().text_size(px(13.)).child(format!(
                    "Tem certeza que quer excluir a pasta \u{201c}{}\u{201d}?",
                    folder.name
                )))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(6.))
                        .child(
                            look::plain_button("folder-delete-cancel", "Cancelar").on_click(cx.listener(
                                |this, _: &ClickEvent, _, cx| {
                                    this.folder_asking = false;
                                    this.folder_menu = None;
                                    cx.notify();
                                },
                            )),
                        )
                        .child(look::accent_button("folder-delete-confirm", "Excluir").on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| this.delete_folder(gone.clone(), cx)),
                        )),
                )
        } else {
            look::menu("folder-menu")
                .child(
                    look::menu_item("folder-new-sub", "Nova subpasta…").on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| {
                            this.edit_folder(FolderEdit::New(Some(new_id.clone())), window, cx);
                        },
                    )),
                )
                .child(look::menu_item("folder-rename", "Renomear").on_click(cx.listener(
                    move |this, _: &ClickEvent, window, cx| {
                        this.edit_folder(FolderEdit::Rename(rename_id.clone()), window, cx);
                    },
                )))
                .child(look::menu_item("folder-delete", "Excluir pasta").on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        let _ = &delete_id;
                        this.folder_asking = true;
                        cx.notify();
                    },
                )))
        };
        let menu = menu.on_mouse_down_out(cx.listener(|this, _, _, cx| {
            this.folder_menu = None;
            this.folder_asking = false;
            cx.notify();
        }));
        // The anchor is a line of no height right under the folder's row, so the menu opens below it.
        div()
            .relative()
            .h_0()
            .child(
                deferred(
                    anchored()
                        .snap_to_window_with_margin(px(8.))
                        .child(div().pl(px(40.)).child(menu)),
                )
                .with_priority(1),
            )
            .into_any_element()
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
            .test_support()
            .aria_label(label.to_owned())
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
        let new_under = match &self.folder_edit {
            Some(FolderEdit::New(Some(parent))) => self.folders.iter().position(|f| &f.id == parent).map(|at| {
                let depth = self.folders[at].depth;
                let end = at + self.folders[at + 1..].iter().take_while(|f| f.depth > depth).count();
                (end, depth)
            }),
            _ => None,
        };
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
                if self.folder_edit == Some(FolderEdit::Rename(folder.id.clone())) {
                    rows.push(self.name_row(folder.depth));
                } else {
                    rows.push(self.folder_row(folder, holds, count, cx));
                }
                if self.folder_menu.as_deref() == Some(folder.id.as_str()) {
                    rows.push(self.folder_menu_view(folder, cx));
                }
            }
            // A new subfolder's name is typed where it will stand: after the parent's last subfolder.
            if let Some((end, depth)) = new_under
                && end == i
            {
                rows.push(self.name_row(depth + 1));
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
        let (menu_id, more_id) = (folder.id.clone(), folder.id.clone());
        side_row(SharedString::from(format!("folder-{}", folder.id)), active)
            .group("folder-row")
            .pl(px(indent))
            .gap(px(6.))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.go(place.clone(), cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, _, cx| this.toggle_folder_menu(menu_id.clone(), cx)),
            )
            .child(toggle)
            .child(icon("folder", 0x64748b, 17.))
            .child(label_text(&folder.name, active))
            .when(unread > 0, |row| row.child(count_text(unread as usize)))
            .child(
                div()
                    .id(SharedString::from(format!("folder-more-{}", folder.id)))
                    .test_support()
                    .aria_label("Ações da pasta")
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(20.))
                    .rounded(px(6.))
                    .opacity(0.)
                    .group_hover("folder-row", |b| b.opacity(1.))
                    .hover(|b| b.bg(look::white(0.9)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.toggle_folder_menu(more_id.clone(), cx);
                    }))
                    .child(icon("more", look::MUTED, 14.)),
            )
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

/// A section's heading with a small button at its end: the gear of Contas, the "+" of Pastas.
fn section_with(title: &'static str, button: impl IntoElement) -> Div {
    div()
        .flex()
        .items_center()
        .pr(px(4.))
        .child(section(title).flex_1())
        .child(button)
}

fn header_button(
    id: &'static str,
    name: &'static str,
    tip: &'static str,
) -> gpui_kit::base::ObservedElement<gpui_kit::Stateful<Div>> {
    div()
        .id(id)
        .test_support()
        .aria_label(tip)
        .flex()
        .items_center()
        .justify_center()
        .mt(px(8.))
        .size(px(22.))
        .rounded(px(6.))
        .cursor_pointer()
        .hover(|b| b.bg(look::white(0.8)))
        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx))
        .child(icon(name, look::MUTED, 14.))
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
