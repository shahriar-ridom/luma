//! Switching Luma on or off as the default file manager and file chooser,
//! shared by Settings and the first-run offer on the island. The work runs
//! off the main thread (`services::default_fm`); this adds what only the UI
//! knows: the previous default to give folders back to, and asking before
//! the one step that needs an administrator.

use gtk::gio;
use std::rc::Rc;

use crate::application::state::AppState;
use crate::services::default_fm::{self, ChooserError, Status};
use crate::settings::persistence;

/// Pref: the file manager that was the default before Luma.
const PREVIOUS: &str = "default_fm.previous";
/// Pref: the first-run offer was shown (and answered or dismissed).
pub const OFFERED: &str = "default_fm.offered";

pub async fn status() -> Status {
    gio::spawn_blocking(default_fm::status).await.unwrap_or_default()
}

/// Make Luma the default file manager, or hand folders back.
pub async fn set_file_manager(state: &Rc<AppState>, on: bool) -> Result<(), String> {
    let restore = persistence::flag(&state.db, PREVIOUS).filter(|s| !s.is_empty());
    let res = gio::spawn_blocking(move || {
        let before = default_fm::current_default();
        default_fm::set_file_manager(on, restore.as_deref()).map(|()| before)
    })
    .await
    .map_err(|_| "Something went wrong while changing the default.".to_string())?;
    let before = res?;
    if on && let Some(b) = before.filter(|b| b != crate::core::default_apps::DESKTOP_ID) {
        persistence::set_flag(&state.db, PREVIOUS, &b);
    }
    crate::application::app::reclaim_file_manager_name(on);
    Ok(())
}

/// What switching the dialogs did, for a one-line note.
pub enum ChooserResult {
    Done {
        relogin: bool,
    },
    /// The user declined the administrator step.
    Declined,
}

/// Make Open and Save dialogs Luma's, or give them back. The first time on a
/// system without `luma.portal` this asks, then runs the one administrator step.
pub async fn set_chooser(parent: &gtk::Window, on: bool) -> Result<ChooserResult, String> {
    let run = || async move {
        gio::spawn_blocking(move || default_fm::set_chooser(on))
            .await
            .unwrap_or(Err(ChooserError::Failed("Interrupted".into())))
    };
    match run().await {
        Ok(o) => Ok(ChooserResult::Done { relogin: o.needs_relogin }),
        Err(ChooserError::Failed(e)) => Err(e),
        Err(ChooserError::NeedsSetup) => {
            let go = crate::ui::dialogs::confirm(
                parent,
                "Set up Open and Save dialogs?",
                "Luma needs to add one small file to the system so other apps can find its dialogs. You’ll be asked for your password.",
                "Set Up",
                false,
            )
            .await;
            if !go {
                return Ok(ChooserResult::Declined);
            }
            gio::spawn_blocking(default_fm::install_portal_file)
                .await
                .map_err(|_| "Setup was interrupted.".to_string())??;
            match run().await {
                Ok(o) => Ok(ChooserResult::Done { relogin: o.needs_relogin }),
                Err(ChooserError::NeedsSetup) => Err("The system file is still missing.".into()),
                Err(ChooserError::Failed(e)) => Err(e),
            }
        }
    }
}

/// Both at once: what the island's switch does.
pub async fn set_everything(parent: &gtk::Window, state: &Rc<AppState>, on: bool) -> Result<String, String> {
    set_file_manager(state, on).await?;
    if !on {
        let _ = set_chooser(parent, false).await;
        return Ok("Folders open in your previous file manager".into());
    }
    Ok(match set_chooser(parent, true).await {
        Ok(ChooserResult::Done { relogin: true }) => "Luma is your file manager. Sign out to finish".into(),
        Ok(ChooserResult::Done { relogin: false }) => "Luma is now your file manager".into(),
        // Folders still open in Luma; only the dialogs were skipped.
        Ok(ChooserResult::Declined) | Err(_) => "Folders now open in Luma".into(),
    })
}
