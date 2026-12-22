//! The Share submenu: built on every right-click from what can receive files.

use super::*;
use crate::integrations::{
    plugins::{run_command, spawn_detached},
    share::{self, Send},
};

impl Pane {
    /// The selected files, or nothing if a folder is among them (none of the
    /// targets takes folders).
    fn share_paths(&self) -> Vec<PathBuf> {
        let Some(dir) = self.cur_dir() else { return vec![] };
        let infos = self.list.selected_infos();
        if infos.is_empty() || infos.iter().any(filesystem::is_dir) {
            return vec![];
        }
        infos.iter().map(|i| dir.join(i.name())).collect()
    }

    /// "Share" submenu, grouped into phones, nearby devices and apps.
    pub(super) fn share_menu(&self) -> Option<gio::Menu> {
        if self.share_paths().is_empty() {
            return None;
        }
        let targets = share::targets();
        if targets.is_empty() {
            return None;
        }
        let menu = gio::Menu::new();
        for section in ["Phones", "Nearby", "Apps"] {
            let m = gio::Menu::new();
            for t in targets.iter().filter(|t| t.section == section) {
                let it = gio::MenuItem::new(Some(&t.label), None);
                if t.enabled {
                    it.set_action_and_target_value(Some("win.share"), Some(&t.key.to_variant()));
                }
                m.append_item(&it);
            }
            if m.n_items() > 0 {
                menu.append_section(Some(section), &m);
            }
        }
        Some(menu)
    }

    pub fn share(self: &Rc<Self>, key: &str) {
        let paths = self.share_paths();
        let Some(dir) = self.cur_dir() else { return };
        if paths.is_empty() {
            return;
        }
        match share::send(key, &paths) {
            None => self.env.ops.toast("That share target is no longer available"),
            Some(Send::Spawn(argv)) => {
                if let Err(e) = spawn_detached(&argv, &dir) {
                    self.env.ops.toast(&format!("Could not share: {e}"));
                }
            }
            Some(Send::Launch(app)) => {
                if let Err(e) = share::launch(&app, &paths) {
                    self.env.ops.toast(&format!("Could not share: {e}"));
                }
            }
            Some(Send::Phone { service, object, name }) => {
                let t = self.clone();
                self.env.ops.run_job(
                    "Sharing",
                    move |_| share::send_to_phone(service, &object, &paths),
                    move |r| match r {
                        Ok(()) => t.env.ops.toast(&format!("Sending to {name}")),
                        Err(e) => t.env.ops.toast(&format!("Could not share: {e}")),
                    },
                );
            }
            Some(Send::Wait { argv, done }) => {
                let t = self.clone();
                self.env.ops.run_job(
                    "Sharing",
                    move |cancel| run_command(&argv, &dir, &cancel),
                    move |r| match r {
                        Ok(_) => t.env.ops.toast(&done),
                        Err(e) if e == "Cancelled" => t.env.ops.toast("Cancelled"),
                        Err(e) => t.env.ops.toast(&format!("Could not share: {e}")),
                    },
                );
            }
        }
    }
}
