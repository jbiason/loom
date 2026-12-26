//! The settings page. This module maps to `/settings`; each section's
//! requests are in a module of their own (`theme`, `ui::threads`, `spinners`).

mod spinners;
mod theme;

use topcoat::{
    Error, Result,
    context::Cx,
    router::{error::internal_server_error, href, page},
    view::{View, view},
};

use self::{spinners::spinner_row, theme::theme_form};
use super::{
    Title, database, load_threads,
    threads::{self, thread_list},
};
use crate::db;

/// The settings, in sections: the appearance, then the threads and the
/// spinners, each with its list and the form that adds one to it.
///
/// It doesn't listen for updates, unlike the timeline: changes made in
/// another tab show after a reload.
#[page(with(Title("Loom: Settings")))]
pub(super) async fn settings(cx: &Cx) -> Result<impl View> {
    let threads = load_threads(cx).await?;
    let spinners = match db::spinner::list(database(cx)).await {
        Ok(spinners) => spinners,
        Err(error) => {
            tracing::error!(?error, "Failed to load the spinners");
            return Err(internal_server_error(Error::msg("failed to load the spinners")).into());
        }
    };

    Ok(view! {
        <main class="settings">
            <h1>"Settings"</h1>
            <section>
                <h2>"Appearance"</h2>
                <p>"Loom's colors, in this browser only."</p>
                theme_form()
            </section>
            <section>
                <h2>"Threads"</h2>
                <p>"What your knots are grouped in. Each knot is on one thread."</p>
                thread_list(threads: &threads)
                // The list above is replaced with the updated one when the
                // thread is saved.
                <form
                    method="post"
                    hx-post=(href!(threads::add_thread))
                    hx-target="#thread-list"
                    hx-swap="outerHTML"
                    hx-on:htmx:after-request="if (event.detail.successful) this.reset()"
                >
                    <input
                        type="color"
                        name="color"
                        value=(db::thread::NEW_THREAD_COLOR)
                        aria-label="Color"
                    />
                    <input
                        name="name"
                        placeholder="New thread"
                        aria-label="Name"
                        autocomplete="off"
                        required=""
                    />
                    <button type="submit">"Add thread"</button>
                </form>
            </section>
            <section>
                <h2>"Spinners"</h2>
                <p>
                    "Programs that bring your content from other places into Loom. \
                     Each one logs in with its own token."
                </p>
                <ul id="spinner-list">
                    for spinner in &spinners {
                        spinner_row(spinner: spinner, token: None)
                    }
                </ul>
                // Hidden by CSS while the list has any.
                <p class="empty">"No spinners yet."</p>
                // The new row goes at the end of the list, instead of
                // replacing it, so another spinner's token still on the page
                // stays there.
                <form
                    method="post"
                    hx-post=(href!(spinners::add_spinner))
                    hx-target="#spinner-list"
                    hx-swap="beforeend"
                    hx-on:htmx:after-request="if (event.detail.successful) this.reset()"
                >
                    <input
                        name="name"
                        placeholder="New spinner, such as Mastodon"
                        aria-label="Name"
                        autocomplete="off"
                        required=""
                    />
                    <button type="submit">"Add spinner"</button>
                </form>
            </section>
        </main>
    })
}
