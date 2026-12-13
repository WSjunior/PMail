use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext, TestAppContext, base::Root, px, size};
use pmail_app::{MailWindow, sample};

#[gpui_kit::test]
fn clicking_a_message_should_open_it_in_the_reader(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let messages = sample::inbox();
    let target = messages[1].clone();
    let handle = cx.open_window(size(px(1200.), px(800.)), |window, cx| {
        let view = cx.new(|cx| MailWindow::new(messages, window, cx));
        Root::new(view, window, cx)
    });

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(format!("message-{}", target.id), cx);

        assert_eq!(window.find("reader-subject").label(), Some(target.subject.as_str()));
    })
    .unwrap();
}
