//! Choosing the theme: its form in the settings page, and the request that
//! saves it. This module maps to `/settings/theme`.

use serde::Deserialize;
use topcoat::{
    Result,
    context::Cx,
    router::{StatusCode, content::Form, href, route},
    view::{View, component, view},
};

use crate::{
    config::Theme,
    ui::{shown_theme, theme_cookie},
};

/// The themes, in the select's order, with their text.
const OPTIONS: [(Theme, &str); 3] = [
    (Theme::System, "Follow system"),
    (Theme::Light, "Light"),
    (Theme::Dark, "Dark"),
];

/// The select with the themes, which saves the chosen one right away. The
/// page's colors change once it's saved, without a reload, which would lose
/// a new spinner's token if one is on the page.
#[component]
pub async fn theme_form(cx: &Cx) -> Result<impl View> {
    let shown = shown_theme(cx);
    Ok(view! {
        // The attribute is the same one the layout sets.
        <form
            method="post"
            hx-post=(href!(save_theme))
            hx-trigger="change"
            hx-on:htmx:after-request="
                if (!event.detail.successful) {
                    return;
                }
                const theme = this.elements.theme.value;
                if (theme === 'system') {
                    delete document.documentElement.dataset.theme;
                } else {
                    document.documentElement.dataset.theme = theme;
                }
            "
        >
            // Without `autocomplete="off"`, Firefox keeps the option from before a
            // reload, even if another tab saved a different one.
            <select name="theme" aria-label="Theme" autocomplete="off">
                for (theme, text) in OPTIONS {
                    if theme == shown {
                        <option value=(theme.name()) selected="">(text)</option>
                    } else {
                        <option value=(theme.name())>(text)</option>
                    }
                }
            </select>
        </form>
    })
}

/// The form's only field.
#[derive(Deserialize)]
struct Choice {
    theme: Theme,
}

/// Saves the theme chosen in the form, for this browser only.
#[route(POST)]
pub(super) async fn save_theme(cx: &Cx, Form(choice): Form<Choice>) -> Result<StatusCode> {
    theme_cookie::write(cx, choice.theme)?;
    Ok(StatusCode::NO_CONTENT)
}
