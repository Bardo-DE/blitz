//! ARIA's states and properties, and the native state of form controls
//! (<https://www.w3.org/TR/wai-aria-1.2/#state_prop_def>,
//! <https://www.w3.org/TR/html-aam-1.0/>), and the actions a node can be asked for.

use accesskit::{
    Action, AriaCurrent, HasPopup, Invalid, Live, Node as AccessKitNode, Orientation, Role, Toggled,
};
use markup5ever::LocalName;

use super::roles;
use crate::{ElementData, Node, local_name};

pub(super) fn set(built: &mut AccessKitNode, node: &Node, element: &ElementData, role: Role) {
    let attr = |name: LocalName| element.attr(name);
    let is_true = |name| attr(name) == Some("true");
    let tag = &*element.name.local;
    let form_control = matches!(
        tag,
        "button" | "input" | "select" | "textarea" | "option" | "optgroup" | "fieldset"
    );

    built.set_html_tag(tag.to_string());

    // https://www.w3.org/TR/wai-aria-1.2/#tree_exclusion
    if is_true(local_name!("aria-hidden")) || attr(local_name!("inert")).is_some() {
        built.set_hidden();
    }
    let disabled = is_true(local_name!("aria-disabled"))
        || (form_control && attr(local_name!("disabled")).is_some());
    if disabled {
        built.set_disabled();
    }
    if let Some(expanded) = attr(local_name!("aria-expanded")).and_then(|value| value.parse().ok())
    {
        built.set_expanded(expanded);
    } else if tag == "summary"
        && let Some(details) = node.parent.map(|parent| node.with(parent))
        && details
            .data
            .is_element_with_tag_name(&local_name!("details"))
    {
        built.set_expanded(details.attr(local_name!("open")).is_some());
    }
    if let Some(selected) = attr(local_name!("aria-selected")).and_then(|value| value.parse().ok())
    {
        built.set_selected(selected);
    }

    // Checked and pressed: native checkboxes and radio buttons first.
    let toggled = match element.checkbox_input_checked() {
        Some(true) => Some("true"),
        Some(false) => Some("false"),
        None if role == Role::Button => attr(local_name!("aria-pressed")),
        None => attr(local_name!("aria-checked")),
    };
    match toggled {
        Some("true") => built.set_toggled(Toggled::True),
        Some("false") => built.set_toggled(Toggled::False),
        Some("mixed") => built.set_toggled(Toggled::Mixed),
        _ => {}
    }

    match attr(local_name!("aria-current")) {
        Some("page") => built.set_aria_current(AriaCurrent::Page),
        Some("step") => built.set_aria_current(AriaCurrent::Step),
        Some("location") => built.set_aria_current(AriaCurrent::Location),
        Some("date") => built.set_aria_current(AriaCurrent::Date),
        Some("time") => built.set_aria_current(AriaCurrent::Time),
        Some("false") | Some("") | None => {}
        Some(_) => built.set_aria_current(AriaCurrent::True),
    }

    set_level(built, element, role);

    // Live regions: `aria-live`, or the implicit value of the live roles.
    let live = match attr(local_name!("aria-live")) {
        Some("assertive") => Some(Live::Assertive),
        Some("polite") => Some(Live::Polite),
        Some("off") => Some(Live::Off),
        _ => match role {
            Role::Alert => Some(Live::Assertive),
            Role::Status | Role::Log => Some(Live::Polite),
            _ => None,
        },
    };
    if let Some(live) = live {
        built.set_live(live);
    }
    match attr(local_name!("aria-atomic")) {
        Some("true") => built.set_live_atomic(),
        Some("false") => {}
        _ if matches!(role, Role::Alert | Role::Status) => built.set_live_atomic(),
        _ => {}
    }
    if is_true(local_name!("aria-busy")) {
        built.set_busy();
    }
    if is_true(local_name!("aria-modal")) {
        built.set_modal();
    }

    set_values(built, element);

    if let Some(placeholder) = attr(local_name!("aria-placeholder")).or_else(|| {
        matches!(tag, "input" | "textarea")
            .then(|| attr(local_name!("placeholder")))
            .flatten()
    }) {
        built.set_placeholder(placeholder);
    }
    match attr(local_name!("aria-invalid")) {
        Some("grammar") => built.set_invalid(Invalid::Grammar),
        Some("spelling") => built.set_invalid(Invalid::Spelling),
        Some("false") | Some("") | None => {}
        Some(_) => built.set_invalid(Invalid::True),
    }
    if is_true(local_name!("aria-required"))
        || (matches!(tag, "input" | "select" | "textarea")
            && attr(local_name!("required")).is_some())
    {
        built.set_required();
    }
    let read_only = is_true(local_name!("aria-readonly"))
        || (matches!(tag, "input" | "textarea") && attr(local_name!("readonly")).is_some());
    if read_only {
        built.set_read_only();
    }
    if is_true(local_name!("aria-multiselectable"))
        || (tag == "select" && attr(local_name!("multiple")).is_some())
    {
        built.set_multiselectable();
    }
    match attr(local_name!("aria-haspopup")) {
        Some("menu") | Some("true") => built.set_has_popup(HasPopup::Menu),
        Some("listbox") => built.set_has_popup(HasPopup::Listbox),
        Some("tree") => built.set_has_popup(HasPopup::Tree),
        Some("grid") => built.set_has_popup(HasPopup::Grid),
        Some("dialog") => built.set_has_popup(HasPopup::Dialog),
        _ => {}
    }
    match attr(local_name!("aria-orientation")) {
        Some("horizontal") => built.set_orientation(Orientation::Horizontal),
        Some("vertical") => built.set_orientation(Orientation::Vertical),
        _ => {}
    }

    let number = |name: LocalName| {
        attr(name).and_then(|value: &str| value.trim_ascii().parse::<usize>().ok())
    };
    // `aria-posinset` is one-based, AccessKit's position is zero-based.
    if let Some(position) = number(local_name!("aria-posinset")).and_then(|p| p.checked_sub(1)) {
        built.set_position_in_set(position);
    }
    if let Some(size) = number(local_name!("aria-setsize")) {
        built.set_size_of_set(size);
    }
    if role == Role::Link
        && let Some(href) = attr(local_name!("href"))
    {
        built.set_url(href);
    }

    // What can be asked of it.
    built.add_action(Action::ScrollIntoView);
    if element.is_focussable {
        built.add_action(Action::Focus);
        built.add_action(Action::Blur);
    }
    if disabled {
        return;
    }
    if matches!(
        role,
        Role::Button
            | Role::DefaultButton
            | Role::Link
            | Role::CheckBox
            | Role::RadioButton
            | Role::Switch
            | Role::MenuItem
            | Role::MenuItemCheckBox
            | Role::MenuItemRadio
            | Role::ListBoxOption
            | Role::Tab
            | Role::TreeItem
            | Role::DisclosureTriangle
            | Role::GridCell
            | Role::ComboBox
    ) {
        built.add_action(Action::Click);
    }
    match built.is_expanded() {
        Some(true) => built.add_action(Action::Collapse),
        Some(false) => built.add_action(Action::Expand),
        None => {}
    }
    if element.text_input_data().is_some() {
        built.add_action(Action::SetTextSelection);
        if !read_only {
            built.add_action(Action::SetValue);
        }
    } else if roles::is_text_box(role) {
        built.add_action(Action::Click);
    }
}

/// AccessKit levels are zero-based, ARIA's and HTML's are one-based.
fn set_level(built: &mut AccessKitNode, element: &ElementData, role: Role) {
    let level = element
        .attr(local_name!("aria-level"))
        .and_then(|level| level.parse::<usize>().ok()?.checked_sub(1))
        .or_else(|| match &*element.name.local {
            "h1" => Some(0),
            "h2" => Some(1),
            "h3" => Some(2),
            "h4" => Some(3),
            "h5" => Some(4),
            "h6" => Some(5),
            // ARIA's implicit level of a heading is 2.
            _ => (role == Role::Heading).then_some(1),
        });
    if let Some(level) = level {
        built.set_level(level);
    }
}

/// `aria-value*`, and the native values of range controls.
fn set_values(built: &mut AccessKitNode, element: &ElementData) {
    let number = |value: Option<&str>| {
        value
            .and_then(|value| value.trim_ascii().parse::<f64>().ok())
            .filter(|value| value.is_finite())
    };
    let attr = |name: LocalName| element.attr(name);
    let input_type = attr(local_name!("type"));
    let (now, min, max) = match &*element.name.local {
        "progress" => (
            number(attr(local_name!("value"))),
            Some(0.0),
            Some(
                number(attr(local_name!("max")))
                    .filter(|max| *max > 0.0)
                    .unwrap_or(1.0), // HTML's default maximum
            ),
        ),
        tag if tag == "meter" || matches!(input_type, Some("range" | "number")) => (
            element
                .text_input_data()
                .and_then(|input| number(Some(input.editor.raw_text())))
                .or_else(|| number(attr(local_name!("value")))),
            number(attr(local_name!("min"))),
            number(attr(local_name!("max"))),
        ),
        _ => (None, None, None),
    };
    if let Some(now) = number(attr(local_name!("aria-valuenow"))).or(now) {
        built.set_numeric_value(now);
    }
    if let Some(min) = number(attr(local_name!("aria-valuemin"))).or(min) {
        built.set_min_numeric_value(min);
    }
    if let Some(max) = number(attr(local_name!("aria-valuemax"))).or(max) {
        built.set_max_numeric_value(max);
    }
    if let Some(text) = attr(local_name!("aria-valuetext")) {
        built.set_value(text);
    }
}
