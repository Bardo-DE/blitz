//! Which AccessKit role an element has (<https://www.w3.org/TR/html-aam-1.0/>).

use accesskit::Role;

use crate::{ElementData, local_name};

/// The role of an element: the first known token of its `role` attribute, or else what the
/// element is in HTML.
pub(super) fn role_of(element: &ElementData) -> Role {
    // TODO: The roles of elements with strong native semantics cannot be overridden; see
    // https://www.w3.org/TR/wai-aria-1.2/#host_general_conflict.
    let role = element
        .attr(local_name!("role"))
        .and_then(|roles| roles.split_ascii_whitespace().find_map(role_from_name))
        .unwrap_or_else(|| role_from_element(element));
    // A generic container is left out of what a screen reader walks, so one which has
    // something to say for itself is a group.
    let says_something = element.attr(local_name!("aria-label")).is_some()
        || element.attr(local_name!("aria-labelledby")).is_some()
        || element.attr(local_name!("aria-live")).is_some();
    match role {
        Role::GenericContainer if says_something => Role::Group,
        role => role,
    }
}

/// Whether a role takes its name from its content
/// (<https://www.w3.org/TR/wai-aria-1.2/#namefromcontent>).
///
/// Rows and plain cells are left out: in a table used for layout, as in mail, their content is
/// the whole page, which is read where it stands.
pub(super) fn names_from_content(role: Role) -> bool {
    matches!(
        role,
        Role::Button
            | Role::DefaultButton
            | Role::CheckBox
            | Role::ColumnHeader
            | Role::DisclosureTriangle
            | Role::GridCell
            | Role::Heading
            | Role::Label
            | Role::Legend
            | Role::Link
            | Role::ListBoxOption
            | Role::MenuItem
            | Role::MenuItemCheckBox
            | Role::MenuItemRadio
            | Role::RadioButton
            | Role::RowHeader
            | Role::Switch
            | Role::Tab
            | Role::Tooltip
            | Role::TreeItem
    )
}

/// Whether a role is one of text being entered.
pub(super) fn is_text_box(role: Role) -> bool {
    matches!(
        role,
        Role::TextInput | Role::MultilineTextInput | Role::SearchInput
    )
}

fn role_from_name(name: &str) -> Option<Role> {
    let role = match name {
        "alert" => Role::Alert,
        "alertdialog" => Role::AlertDialog,
        "application" => Role::Application,
        "article" => Role::Article,
        "banner" => Role::Banner,
        "button" => Role::Button,
        "cell" => Role::Cell,
        "checkbox" => Role::CheckBox,
        "columnheader" => Role::ColumnHeader,
        "combobox" => Role::ComboBox,
        "complementary" => Role::Complementary,
        "contentinfo" => Role::ContentInfo,
        "definition" => Role::Definition,
        "dialog" => Role::Dialog,
        "document" => Role::Document,
        "feed" => Role::Feed,
        "figure" => Role::Figure,
        "form" => Role::Form,
        "generic" | "none" | "presentation" => Role::GenericContainer,
        "grid" => Role::Grid,
        "gridcell" => Role::GridCell,
        "group" => Role::Group,
        "heading" => Role::Heading,
        "img" => Role::Image,
        "link" => Role::Link,
        "list" => Role::List,
        "listbox" => Role::ListBox,
        "listitem" => Role::ListItem,
        "log" => Role::Log,
        "main" => Role::Main,
        "marquee" => Role::Marquee,
        "math" => Role::Math,
        "menu" => Role::Menu,
        "menubar" => Role::MenuBar,
        "menuitem" => Role::MenuItem,
        "menuitemcheckbox" => Role::MenuItemCheckBox,
        "menuitemradio" => Role::MenuItemRadio,
        "meter" => Role::Meter,
        "navigation" => Role::Navigation,
        "note" => Role::Note,
        "option" => Role::ListBoxOption,
        "paragraph" => Role::Paragraph,
        "progressbar" => Role::ProgressIndicator,
        "radio" => Role::RadioButton,
        "radiogroup" => Role::RadioGroup,
        "region" => Role::Region,
        "row" => Role::Row,
        "rowgroup" => Role::RowGroup,
        "rowheader" => Role::RowHeader,
        "scrollbar" => Role::ScrollBar,
        "search" => Role::Search,
        "searchbox" => Role::SearchInput,
        "separator" => Role::Splitter,
        "slider" => Role::Slider,
        "spinbutton" => Role::SpinButton,
        "status" => Role::Status,
        "switch" => Role::Switch,
        "tab" => Role::Tab,
        "table" => Role::Table,
        "tablist" => Role::TabList,
        "tabpanel" => Role::TabPanel,
        "term" => Role::Term,
        "textbox" => Role::TextInput,
        "timer" => Role::Timer,
        "toolbar" => Role::Toolbar,
        "tooltip" => Role::Tooltip,
        "tree" => Role::Tree,
        "treegrid" => Role::TreeGrid,
        "treeitem" => Role::TreeItem,
        _ => return None,
    };
    Some(role)
}

fn role_from_element(element: &ElementData) -> Role {
    match &*element.name.local {
        // Document structure
        "html" | "body" => Role::Unknown,
        "article" => Role::Article,
        "aside" => Role::Complementary,
        "footer" => Role::Footer,
        "header" => Role::Header,
        "main" => Role::Main,
        "nav" => Role::Navigation,
        "search" => Role::Search,
        "section" => Role::Section,
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => Role::Heading,
        "p" => Role::Paragraph,
        "blockquote" => Role::Blockquote,
        "figure" => Role::Figure,
        "figcaption" | "caption" => Role::Caption,
        "hr" => Role::Splitter,

        // Grouping
        "ul" | "ol" | "menu" => Role::List,
        "li" => Role::ListItem,
        "dl" => Role::DescriptionList,
        "dt" => Role::Term,
        "dd" => Role::Definition,
        "dialog" => Role::Dialog,
        "fieldset" | "address" => Role::Group,
        "form" => Role::Form,

        // Tables
        "table" => Role::Table,
        "thead" | "tbody" | "tfoot" => Role::RowGroup,
        "tr" => Role::Row,
        "td" => Role::Cell,
        "th" => match element.attr(local_name!("scope")) {
            Some("row") | Some("rowgroup") => Role::RowHeader,
            _ => Role::ColumnHeader,
        },

        // Interactive
        // An <a> is only a link when it has an href.
        "a" => match element.attr(local_name!("href")) {
            Some(_) => Role::Link,
            None => Role::GenericContainer,
        },
        "button" => Role::Button,
        "label" => Role::Label,
        "legend" => Role::Label,
        "select" => match element.attr(local_name!("multiple")) {
            Some(_) => Role::ListBox,
            None => Role::ComboBox,
        },
        "option" => Role::ListBoxOption,
        "textarea" => Role::MultilineTextInput,
        "progress" => Role::ProgressIndicator,
        "meter" => Role::Meter,
        "output" => Role::Status,
        "summary" => Role::DisclosureTriangle,

        // Inline semantics
        "code" => Role::Code,
        "em" => Role::Emphasis,
        "strong" => Role::Strong,
        "mark" => Role::Mark,
        "time" => Role::Time,
        // An empty `alt` marks an image as decorative: it's presentational,
        // as `role="none"` is (https://www.w3.org/TR/html-aam-1.0/#el-img-empty-alt).
        "img" => match element.attr(local_name!("alt")) {
            Some("") => Role::GenericContainer,
            _ => Role::Image,
        },
        "iframe" => Role::Iframe,

        "input" => match element.attr(local_name!("type")).unwrap_or("text") {
            "button" | "submit" | "reset" | "image" => Role::Button,
            "checkbox" => Role::CheckBox,
            "color" => Role::ColorWell,
            "date" => Role::DateInput,
            "datetime-local" => Role::DateTimeInput,
            "email" => Role::EmailInput,
            "number" => Role::NumberInput,
            "password" => Role::PasswordInput,
            "radio" => Role::RadioButton,
            "range" => Role::Slider,
            "search" => Role::SearchInput,
            "tel" => Role::PhoneNumberInput,
            "time" => Role::TimeInput,
            "url" => Role::UrlInput,
            _ => Role::TextInput,
        },
        _ => Role::GenericContainer,
    }
}
