use mojave_core::tray::{TrayMenuItem, TrayToggle};
use zbus::{OwnedVariant, Variant};

use super::bus::{Props, prop};

pub type Layout = (i32, Props, Vec<OwnedVariant>);

pub fn strip_mnemonic(label: &str) -> String {
    let mut out = String::with_capacity(label.len());
    let mut chars = label.chars().peekable();
    let mut stripped = false;
    while let Some(c) = chars.next() {
        if c == '_' && chars.next_if_eq(&'_').is_none() && !stripped {
            stripped = true;
        } else {
            out.push(c);
        }
    }
    out
}

fn item((id, props, children): Layout) -> Option<TrayMenuItem> {
    if prop::<bool>(&props, "visible") == Some(false) {
        return None;
    }
    let on = prop::<i32>(&props, "toggle-state") == Some(1);
    let toggle = match prop::<String>(&props, "toggle-type").as_deref() {
        Some("checkmark") => Some(TrayToggle::Check(on)),
        Some("radio") => Some(TrayToggle::Radio(on)),
        _ => None,
    };
    Some(TrayMenuItem {
        id,
        label: strip_mnemonic(&prop::<String>(&props, "label").unwrap_or_default()),
        enabled: prop(&props, "enabled").unwrap_or(true),
        separator: prop::<String>(&props, "type").as_deref() == Some("separator"),
        toggle,
        children: items(children),
    })
}

fn items(children: Vec<OwnedVariant>) -> Vec<TrayMenuItem> {
    children.into_iter().filter_map(|c| Variant::from(c).downcast::<Layout>().ok().and_then(item)).collect()
}

pub fn root((_, _, children): Layout) -> Vec<TrayMenuItem> {
    items(children)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owned(v: impl Into<Variant<'static>>) -> OwnedVariant {
        v.into().try_into().unwrap()
    }

    fn layout(id: i32, props: &[(&str, OwnedVariant)], children: Vec<OwnedVariant>) -> Layout {
        (id, props.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(), children)
    }

    fn child(l: Layout) -> OwnedVariant {
        owned(Variant::new(l))
    }

    #[test]
    fn mnemonics() {
        assert_eq!(strip_mnemonic("_File"), "File");
        assert_eq!(strip_mnemonic("Save __As"), "Save _As");
        assert_eq!(strip_mnemonic("Open _Recent_"), "Open Recent_");
        assert_eq!(strip_mnemonic("Plain"), "Plain");
        assert_eq!(strip_mnemonic("trailing_"), "trailing");
    }

    #[test]
    fn converts_layout() {
        let sub =
            child(layout(4, &[("label", owned("S_ub"))], vec![child(layout(5, &[("label", owned("Leaf"))], vec![]))]));
        let root_layout = layout(
            0,
            &[],
            vec![
                child(layout(1, &[("label", owned("_Open")), ("enabled", owned(false))], vec![])),
                child(layout(2, &[("type", owned("separator"))], vec![])),
                child(layout(3, &[("label", owned("Hidden")), ("visible", owned(false))], vec![])),
                child(layout(
                    6,
                    &[("label", owned("Mute")), ("toggle-type", owned("checkmark")), ("toggle-state", owned(1i32))],
                    vec![],
                )),
                child(layout(7, &[("toggle-type", owned("radio")), ("toggle-state", owned(0i32))], vec![])),
                sub,
            ],
        );
        let items = root(root_layout);
        let ids: Vec<i32> = items.iter().map(|i| i.id).collect();
        assert_eq!(ids, [1, 2, 6, 7, 4]);
        assert_eq!(items[0].label, "Open");
        assert!(!items[0].enabled);
        assert!(items[1].separator && items[1].enabled);
        assert_eq!(items[2].toggle, Some(TrayToggle::Check(true)));
        assert_eq!(items[3].toggle, Some(TrayToggle::Radio(false)));
        assert_eq!(items[4].label, "Sub");
        assert_eq!(items[4].children.len(), 1);
        assert_eq!(items[4].children[0].label, "Leaf");
    }
}
