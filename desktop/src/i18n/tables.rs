//! Registry of every i18n table pair. Later writers add entries only inside
//! their own table module; this registry is registered once.

pub mod alerts;
pub mod api;
pub mod app;
pub mod archive_model;
pub mod archive_view;
pub mod auth;
pub mod auth_view;
pub mod backup;
pub mod certificates;
pub mod certificates_view;
pub mod channels_model;
pub mod channels_view;
pub mod evidence;
pub mod format;
pub mod handoff;
pub mod health_detail;
pub mod health_view;
pub mod incident_view;
pub mod instance_help;
pub mod integrity_view;
pub mod ldap;
pub mod ldap_view;
pub mod logging;
pub mod logs_view;
pub mod main;
pub mod maintenance;
pub mod notes_view;
pub mod noise;
pub mod noise_view;
pub mod palette;
pub mod platform_plan;
pub mod platform_setup;
pub mod reactive;
pub mod recommended_view;
pub mod relaunch;
pub mod report_schedules;
pub mod remote_view;
pub mod reports_view;
pub mod scripts;
pub mod scripts_view;
pub mod security;
pub mod setup;
pub mod sidebar;
pub mod smtp;
pub mod smtp_view;
pub mod statement_parts;
pub mod tables_view;
pub mod text_fields;
pub mod timeline_view;
pub mod titlebar;
pub mod tui;
pub mod zone_view;

/// One source module's Spanish and English dictionaries.
pub struct Table {
    pub name: &'static str,
    pub es: &'static [(&'static str, &'static str)],
    pub en: &'static [(&'static str, &'static str)],
}

pub static TABLES: &[Table] = &[
    Table {
        name: "app",
        es: app::ES,
        en: app::EN,
    },
    Table {
        name: "reactive",
        es: reactive::ES,
        en: reactive::EN,
    },
    Table {
        name: "palette",
        es: palette::ES,
        en: palette::EN,
    },
    Table {
        name: "maintenance",
        es: maintenance::ES,
        en: maintenance::EN,
    },
    Table {
        name: "evidence",
        es: evidence::ES,
        en: evidence::EN,
    },
    Table {
        name: "main",
        es: main::ES,
        en: main::EN,
    },
    Table {
        name: "titlebar",
        es: titlebar::ES,
        en: titlebar::EN,
    },
    Table {
        name: "alerts",
        es: alerts::ES,
        en: alerts::EN,
    },
    Table {
        name: "incident_view",
        es: incident_view::ES,
        en: incident_view::EN,
    },
    Table {
        name: "recommended_view",
        es: recommended_view::ES,
        en: recommended_view::EN,
    },
    Table {
        name: "noise_view",
        es: noise_view::ES,
        en: noise_view::EN,
    },
    Table {
        name: "noise",
        es: noise::ES,
        en: noise::EN,
    },
    Table {
        name: "timeline_view",
        es: timeline_view::ES,
        en: timeline_view::EN,
    },
    Table {
        name: "tables_view",
        es: tables_view::ES,
        en: tables_view::EN,
    },
    Table {
        name: "archive_view",
        es: archive_view::ES,
        en: archive_view::EN,
    },
    Table {
        name: "archive_model",
        es: archive_model::ES,
        en: archive_model::EN,
    },
    Table {
        name: "report_schedules",
        es: report_schedules::ES,
        en: report_schedules::EN,
    },
    Table {
        name: "statement_parts",
        es: statement_parts::ES,
        en: statement_parts::EN,
    },
    Table {
        name: "reports_view",
        es: reports_view::ES,
        en: reports_view::EN,
    },
    Table {
        name: "integrity_view",
        es: integrity_view::ES,
        en: integrity_view::EN,
    },
    Table {
        name: "health_view",
        es: health_view::ES,
        en: health_view::EN,
    },
    Table {
        name: "health_detail",
        es: health_detail::ES,
        en: health_detail::EN,
    },
    Table {
        name: "logs_view",
        es: logs_view::ES,
        en: logs_view::EN,
    },
    Table {
        name: "channels_view",
        es: channels_view::ES,
        en: channels_view::EN,
    },
    Table {
        name: "channels_model",
        es: channels_model::ES,
        en: channels_model::EN,
    },
    Table {
        name: "smtp_view",
        es: smtp_view::ES,
        en: smtp_view::EN,
    },
    Table {
        name: "smtp",
        es: smtp::ES,
        en: smtp::EN,
    },
    Table {
        name: "ldap_view",
        es: ldap_view::ES,
        en: ldap_view::EN,
    },
    Table {
        name: "ldap",
        es: ldap::ES,
        en: ldap::EN,
    },
    Table {
        name: "certificates_view",
        es: certificates_view::ES,
        en: certificates_view::EN,
    },
    Table {
        name: "certificates",
        es: certificates::ES,
        en: certificates::EN,
    },
    Table {
        name: "remote_view",
        es: remote_view::ES,
        en: remote_view::EN,
    },
    Table {
        name: "scripts_view",
        es: scripts_view::ES,
        en: scripts_view::EN,
    },
    Table {
        name: "scripts",
        es: scripts::ES,
        en: scripts::EN,
    },
    Table {
        name: "security",
        es: security::ES,
        en: security::EN,
    },
    Table {
        name: "zone_view",
        es: zone_view::ES,
        en: zone_view::EN,
    },
    Table {
        name: "notes_view",
        es: notes_view::ES,
        en: notes_view::EN,
    },
    Table {
        name: "auth_view",
        es: auth_view::ES,
        en: auth_view::EN,
    },
    Table {
        name: "instance_help",
        es: instance_help::ES,
        en: instance_help::EN,
    },
    Table {
        name: "sidebar",
        es: sidebar::ES,
        en: sidebar::EN,
    },
    Table {
        name: "text_fields",
        es: text_fields::ES,
        en: text_fields::EN,
    },
    Table {
        name: "format",
        es: format::ES,
        en: format::EN,
    },
    Table {
        name: "auth",
        es: auth::ES,
        en: auth::EN,
    },
    Table {
        name: "api",
        es: api::ES,
        en: api::EN,
    },
    Table {
        name: "backup",
        es: backup::ES,
        en: backup::EN,
    },
    Table {
        name: "logging",
        es: logging::ES,
        en: logging::EN,
    },
    Table {
        name: "relaunch",
        es: relaunch::ES,
        en: relaunch::EN,
    },
    Table {
        name: "handoff",
        es: handoff::ES,
        en: handoff::EN,
    },
    Table {
        name: "platform_plan",
        es: platform_plan::ES,
        en: platform_plan::EN,
    },
    Table {
        name: "tui",
        es: tui::ES,
        en: tui::EN,
    },
    Table {
        name: "setup",
        es: setup::ES,
        en: setup::EN,
    },
    Table {
        name: "platform_setup",
        es: platform_setup::ES,
        en: platform_setup::EN,
    },
];
