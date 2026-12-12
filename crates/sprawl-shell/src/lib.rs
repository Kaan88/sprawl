pub mod format;
pub mod settings;
pub mod watch;
pub mod search_query;
pub mod cleaners_logic;
pub mod advisor_logic;
pub mod advisor_follow;
pub mod advisor_findings;
pub mod search_logic;
pub mod search_places;
pub mod search_reads;
pub mod history_logic;
pub mod history_disk;
pub mod wizard_logic;
pub mod prefs;
pub mod theme_options;
pub mod theme_colours;
pub mod commands_logic;
pub mod clipboard;
pub mod tables_logic;
pub mod tables_rows_logic;
pub mod coverage;
pub mod dialogs;
pub mod navigation;
pub mod drives;
pub mod welcome;
pub mod shellmenu;
pub mod admin_store;
pub mod explorer_menu;
pub mod elevate;
pub mod cleanup_logic;
pub mod manual_delete;
pub mod wiping_logic;
pub mod advisor_report;
pub mod cleaners_rows;
pub mod tree_edit;
pub mod help;
pub mod explorer;
pub mod later;
pub mod legacy_args;
pub mod jobs;
pub mod reg_backups;
pub mod update_logic;
pub mod update_apply;
pub mod crash_log;
pub mod remembered;

#[cfg(test)]
pub(crate) struct TestCleanup(sprawl_core::local::OwnedDir);

#[cfg(test)]
impl TestCleanup {
    pub(crate) fn isolate(path: &mut std::path::PathBuf) -> Self {
        let name = path.file_name().expect("fixture name").to_os_string();
        let owned = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-test").unwrap();
        *path = owned.path().join(name);
        Self(owned)
    }
}

#[cfg(test)]
impl Drop for TestCleanup {
    fn drop(&mut self) {
        let _ = self.0.path();
    }
}
