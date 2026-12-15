use super::*;
use crate::desktop::targets::{Candidate, Context, View};

fn editor() -> (View, Context, Vec<Candidate>) {
    let context = Context {
        session: "worker".into(),
        window: "editor".into(),
        ..Context::default()
    };
    let controls: Vec<_> = (1..=7)
        .map(|n| Candidate {
            object: format!("object-{n}"),
            modal: None,
            name: if n == 2 || n == 4 {
                "Save".into()
            } else {
                format!("Item {n}")
            },
            role: if n == 1 { "entry" } else { "button" }.into(),
            verbs: ["click".into()].into(),
            visible: true,
            enabled: true,
            label_for: None,
        })
        .collect();
    let mut view = View::new(context.clone());
    view.refresh(context.clone(), controls.clone());
    (view, context, controls)
}

#[tokio::test]
async fn spoken_pages_and_descriptions_use_view_aliases_without_shell() {
    let (mut view, context, mut controls) = editor();
    let mut overlay = Overlay::default();
    for (command, numbers, more) in [
        (Command::Show, vec![1, 2, 3, 4, 5], true),
        (Command::Buttons, vec![2, 3, 4, 5, 6], true),
        (Command::Describe(4), vec![4], true),
        (Command::Highlight(4), vec![4], true),
        (Command::Next, vec![7], false),
    ] {
        let page = overlay
            .present(view.choices(), command, None)
            .await
            .unwrap();
        assert_eq!(
            page.items.iter().map(|i| i.number).collect::<Vec<_>>(),
            numbers,
            "{command:?}"
        );
        assert_eq!(page.more, more, "{command:?}");
        assert!(page.drawn.is_empty());
        for item in page
            .items
            .iter()
            .filter(|item| matches!(item.number, 2 | 4))
        {
            assert_eq!(item.name, "Save");
            assert!(view.ticket(item.number, "click").is_ok());
        }
    }
    assert_eq!(
        overlay
            .present(view.choices(), Command::Next, None)
            .await
            .unwrap_err(),
        Failure::LastGroup
    );
    controls.swap(1, 3);
    view.refresh(context.clone(), controls.clone());
    let page = overlay
        .present(view.choices(), Command::Buttons, None)
        .await
        .unwrap();
    assert_eq!((page.items[0].number, page.items[2].number), (4, 2));
    controls.remove(1);
    view.refresh(context, controls);
    assert_eq!(
        overlay
            .present(view.choices(), Command::Highlight(4), None)
            .await
            .unwrap_err(),
        Failure::Changed
    );
}

#[tokio::test]
async fn a_pin_lasts_across_pages_until_undo_or_stop() {
    let (view, _, _) = editor();
    let mut overlay = Overlay::default();
    let page = overlay
        .present(view.choices(), Command::Size(255), None)
        .await
        .unwrap();
    assert_eq!(page.size, 40);
    overlay
        .present(view.choices(), Command::Pin(2), None)
        .await
        .unwrap();
    let page = overlay
        .present(view.choices(), Command::Next, None)
        .await
        .unwrap();
    assert_eq!(page.pin.unwrap().number, 2);
    assert_eq!(page.items[0].number, 6);
    let page = overlay
        .present(view.choices(), Command::Undo, None)
        .await
        .unwrap();
    assert!(page.pin.is_none());
    assert_eq!(page.items[0].number, 6);
    overlay
        .present(view.choices(), Command::Pin(4), None)
        .await
        .unwrap();
    overlay.stop();
    assert_eq!(
        overlay
            .present(view.choices(), Command::Undo, None)
            .await
            .unwrap_err(),
        Failure::NoPin
    );
    let page = overlay
        .present(view.choices(), Command::Show, None)
        .await
        .unwrap();
    assert!(page.pin.is_none());
    assert_eq!(page.size, 40);
}
