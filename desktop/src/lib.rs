//! Shared, GUI-independent modules of the SQL Audit desktop package: the
//! control-plane API client, formatting helpers, the login flow and the
//! modules those depend on. Binary targets (`sql-audit-desktop`,
//! `sqlaudit-tui`) build on this library instead of duplicating code.
//!
//! Modules that depend on GPUI stay in the binary targets.

pub mod alerts;
pub mod api;
pub mod auth;
pub mod backup;
pub mod event_stream;
pub mod format;
pub mod i18n;
pub mod inputs;
pub mod ldap;
pub mod logging;
pub mod reactive;
pub mod relaunch_after_update;
pub mod smtp;
pub mod text_edit;

// `MiniField::editor` is `#[cfg(test)]` in `inputs`, which is not set when this
// library is compiled as a dependency of another test target. The binary test
// modules (certificates, channels) still call it, so provide the same helper
// for those builds. Inside this crate's own tests the original one is used.
#[cfg(not(test))]
impl inputs::MiniField {
    #[doc(hidden)]
    pub fn editor(&mut self) -> text_edit::Editor<'_> {
        text_edit::Editor::new(&mut self.value, &mut self.edit, self.opts)
    }
}
